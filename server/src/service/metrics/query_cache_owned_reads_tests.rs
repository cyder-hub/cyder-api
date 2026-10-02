use super::*;
use cyder_database::{TestDatabase, runtime::DatabaseWorkload};
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn clearing_cache_completes_queued_coalesced_waiters_without_releasing_active_reads() {
    let cache = Arc::new(StatisticsQueryCache::<usize>::new());
    let gate = StatisticsQueryTestGate::new();
    cache.set_test_gate(Some(Arc::clone(&gate)));
    let mut active = Vec::new();
    for key in ["manager-active", "self-active"] {
        let cache = Arc::clone(&cache);
        active.push(tokio::spawn(async move {
            cache.query(key.into(), || async { Ok(7) }).await
        }));
    }
    tokio::time::timeout(Duration::from_secs(1), async {
        while gate.entered() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let mut queued = Vec::new();
    for _ in 0..2 {
        let cache = Arc::clone(&cache);
        let calls = Arc::clone(&calls);
        queued.push(tokio::spawn(async move {
            cache
                .query("queued".into(), || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(1)
                })
                .await
        }));
    }
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if cache
                .state
                .lock()
                .unwrap()
                .in_flight
                .get("queued")
                .is_some_and(|flight| flight.waiters == 2)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    cache.clear();
    for reader in queued {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), reader)
                .await
                .expect("cleared queued callers must be notified")
                .unwrap(),
            Err(StatisticsQueryCacheError::Busy)
        );
    }
    assert_eq!(cache.test_snapshot(), (0, 0, 2));
    assert_eq!(gate.entered(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let fresh_cache = Arc::clone(&cache);
    let fresh =
        tokio::spawn(async move { fresh_cache.query("queued".into(), || async { Ok(9) }).await });
    gate.release();
    for reader in active {
        assert_eq!(*reader.await.unwrap().unwrap(), 7);
    }
    tokio::time::timeout(Duration::from_secs(1), async {
        while gate.entered() != 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        cache.ready_len(),
        0,
        "cleared active results are not cached"
    );
    gate.release();
    assert_eq!(*fresh.await.unwrap().unwrap(), 9);
    assert_eq!(
        *cache
            .query("queued".into(), || async { Ok(0) })
            .await
            .unwrap(),
        9
    );
}

#[tokio::test]
async fn clearing_before_the_read_task_runs_notifies_its_caller_without_starting_backend_work() {
    let cache = StatisticsQueryCache::<usize>::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let query = cache.query("not-started".into(), || async move {
        observed.fetch_add(1, Ordering::SeqCst);
        Ok(1)
    });
    tokio::pin!(query);
    tokio::select! {
        biased;
        _ = &mut query => panic!("the read task has not run yet"),
        () = std::future::ready(()) => {}
    }
    cache.clear();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), query)
            .await
            .unwrap(),
        Err(StatisticsQueryCacheError::Busy)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(cache.test_snapshot(), (0, 0, 0));
}

#[tokio::test]
async fn timeout_and_cancellation_preserve_two_accepted_database_read_owners() {
    let database = TestDatabase::new_sqlite_default("statistics-query-owner.sqlite").await;
    let cache = Arc::new(StatisticsQueryCache::<usize>::new());
    let release = Arc::new(Semaphore::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let completed = Arc::new(AtomicUsize::new(0));
    let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut readers = Vec::new();
    for key in ["manager-usage:all", "self-usage:user-a:epoch-a"] {
        let cache = Arc::clone(&cache);
        let database = database.runtime();
        let release = Arc::clone(&release);
        let started = Arc::clone(&started);
        let completed = Arc::clone(&completed);
        let entered = entered_tx.clone();
        readers.push(tokio::spawn(async move {
            cache
                .query(key.into(), || async move {
                    database
                        .run_test_operation(DatabaseWorkload::Foreground, move || {
                            Box::pin(async move {
                                started.fetch_add(1, Ordering::SeqCst);
                                entered.send(()).unwrap();
                                release.acquire().await.unwrap().forget();
                                completed.fetch_add(1, Ordering::SeqCst);
                                Ok(7)
                            })
                        })
                        .await
                        .map_err(|error| error.to_string())
                })
                .await
        }));
    }
    entered_rx.recv().await.unwrap();
    entered_rx.recv().await.unwrap();
    assert_eq!(cache.test_snapshot(), (0, 2, 2));
    let cancelled = readers.remove(0);
    cancelled.abort();
    assert!(cancelled.await.is_err());
    assert_eq!(
        cache.test_snapshot(),
        (0, 1, 2),
        "the cancelled HTTP waiter relinquishes its key, not its running DB read"
    );
    assert_eq!(
        readers.pop().unwrap().await.unwrap(),
        Err(StatisticsQueryCacheError::Timeout)
    );
    assert_eq!(cache.test_snapshot(), (0, 0, 2));
    let would_start = Arc::clone(&started);
    assert_eq!(
        cache
            .query("self-context:user-b:epoch-b".into(), || async move {
                would_start.fetch_add(1, Ordering::SeqCst);
                Ok(9)
            })
            .await,
        Err(StatisticsQueryCacheError::Timeout)
    );
    assert_eq!(
        started.load(Ordering::SeqCst),
        2,
        "a timeout must not admit a third backend read while both owners remain active"
    );
    release.add_permits(2);
    tokio::time::timeout(Duration::from_secs(2), async {
        while cache.test_snapshot().2 != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.load(Ordering::SeqCst), 2);
    assert_eq!(
        cache.test_snapshot(),
        (0, 0, 0),
        "late/cancelled results never repopulate cache entries"
    );
    assert_eq!(
        *cache
            .query("self-context:user-b:epoch-b".into(), || async { Ok(9) })
            .await
            .unwrap(),
        9
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_initializer_does_not_restart_a_coalesced_read_with_a_live_waiter() {
    let cache = Arc::new(StatisticsQueryCache::<usize>::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = StatisticsQueryTestGate::new();
    cache.set_test_gate(Some(Arc::clone(&gate)));
    let mut readers = Vec::new();
    for _ in 0..2 {
        let cache = Arc::clone(&cache);
        let calls = Arc::clone(&calls);
        readers.push(tokio::spawn(async move {
            cache
                .query("same".into(), || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(5)
                })
                .await
                .unwrap()
        }));
    }
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let ready = cache
                .state
                .lock()
                .unwrap()
                .in_flight
                .get("same")
                .is_some_and(|flight| flight.waiters == 2);
            if ready && gate.entered() == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let first = readers.remove(0);
    first.abort();
    assert!(first.await.is_err());
    gate.release();
    assert_eq!(*readers.pop().unwrap().await.unwrap(), 5);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
