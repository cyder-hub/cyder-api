use super::*;
use cyder_database::{DatabaseIoConfig, runtime::DatabaseWorkload};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn executor(timeout: Duration) -> Arc<QueryReadExecutor> {
    let database = DatabaseRuntime::connect(
        ":memory:",
        2,
        DatabaseIoConfig::default(),
        Arc::new(cyder_domain::id::IdGenerator::new(0)),
    )
    .await
    .unwrap();
    Arc::new(QueryReadExecutor::new(Arc::new(database), timeout))
}
#[tokio::test]
async fn every_call_owns_a_fresh_computation_and_backend_failures_are_not_reused() {
    let executor = executor(Duration::from_secs(300)).await;
    let starts = Arc::new(AtomicUsize::new(0));
    for expected in 1..=3 {
        let counter = starts.clone();
        let value = executor
            .query(move || async move { Ok(counter.fetch_add(1, Ordering::SeqCst) + 1) })
            .await
            .unwrap();
        assert_eq!(*value, expected);
    }
    assert_eq!(
        executor
            .query::<usize, _, _>(|| async { Err("bounded failure".into()) })
            .await,
        Err(QueryReadError::Backend("bounded failure".into()))
    );
    assert_eq!(*executor.query(|| async { Ok(9) }).await.unwrap(), 9);
    assert!(
        executor
            .drain_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await
    );
    executor.database.close_and_drain().await;
}

#[tokio::test]
async fn admission_is_bounded_and_cancelling_queued_callers_never_starts_their_read() {
    let executor = executor(Duration::from_secs(300)).await;
    let gate = QueryReadTestGate::new();
    executor.set_test_gate(Some(gate.clone()));
    let body_starts = Arc::new(AtomicUsize::new(0));
    let mut callers = Vec::new();
    for _ in 0..MAX_READS {
        let owner = executor.clone();
        let starts = body_starts.clone();
        callers.push(tokio::spawn(async move {
            owner
                .query(move || async move {
                    starts.fetch_add(1, Ordering::SeqCst);
                    Ok(1)
                })
                .await
        }));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while executor.test_snapshot() != (MAX_READS, READ_SLOTS) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(gate.entered(), 2);
    assert_eq!(
        executor.query(|| async { Ok(2) }).await,
        Err(QueryReadError::Busy)
    );
    let queued = callers.pop().unwrap();
    queued.abort();
    let _ = queued.await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while executor.test_snapshot().0 != MAX_READS - 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(body_starts.load(Ordering::SeqCst), 0);
    assert!(
        executor
            .drain_until(tokio::time::Instant::now() + Duration::from_secs(5))
            .await
    );
    for caller in callers {
        assert_eq!(caller.await.unwrap(), Err(QueryReadError::Busy));
    }
    assert_eq!(body_starts.load(Ordering::SeqCst), 0);
    assert_eq!(executor.test_snapshot(), (0, 0));
    executor.database.close_and_drain().await;
}

#[tokio::test]
async fn timeout_and_forced_service_stop_keep_slots_in_actual_database_owners() {
    let executor = executor(Duration::from_secs(10)).await;
    let started = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(Semaphore::new(0));
    let mut readers = Vec::new();
    for _ in 0..2 {
        let owner = executor.clone();
        let database = executor.database.clone();
        let entered = started.clone();
        let exit = release.clone();
        readers.push(tokio::spawn(async move {
            owner
                .query(move || async move {
                    database
                        .run_test_operation(DatabaseWorkload::Foreground, move || {
                            Box::pin(async move {
                                entered.fetch_add(1, Ordering::SeqCst);
                                exit.acquire().await.unwrap().forget();
                                Ok(1)
                            })
                        })
                        .await
                        .map_err(|e| e.to_string())
                })
                .await
        }));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while started.load(Ordering::SeqCst) != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(started.load(Ordering::SeqCst), 2);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(10)).await;
    for reader in readers {
        assert_eq!(reader.await.unwrap(), Err(QueryReadError::Timeout));
    }
    assert_eq!(executor.concurrent.available_permits(), 0);
    assert_eq!(executor.database.snapshot().active, 2);
    assert!(
        executor
            .drain_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await
    );
    let forced = executor
        .database
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert!(!forced.completed);
    assert_eq!(
        executor.concurrent.available_permits(),
        0,
        "closing service readers and an expired DB drain cannot release accepted backend permits"
    );
    assert_eq!(
        executor.query(|| async { Ok(2) }).await,
        Err(QueryReadError::Busy)
    );
    release.add_permits(2);
    tokio::time::resume();
    tokio::time::timeout(Duration::from_secs(5), executor.database.close_and_drain())
        .await
        .unwrap();
    assert_eq!(executor.database.snapshot().active, 0);
    assert_eq!(executor.concurrent.available_permits(), 2);
}
