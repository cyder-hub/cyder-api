use super::*;
use cyder_database::{TestDatabase, fx_rate::FxRateRepository as Facts};
use cyder_domain::fx::{FxFactCandidate, FxRatio, FxSource};
use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};
const NOW: i64 = 1_900_000_000_000;
async fn fixture() -> (TestDatabase, Arc<FxRateService>, Arc<AtomicI64>) {
    let db = TestDatabase::new_sqlite_default("native-fx-coordination.sqlite").await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let service = Arc::new(
        FxRateService::new(db.runtime(), Arc::new(reqwest::Client::new())).with_clock({
            let clock = clock.clone();
            Arc::new(move || clock.load(Ordering::SeqCst))
        }),
    );
    service.state().await.unwrap();
    (db, service, clock)
}
fn candidate(value: i64) -> FxFactCandidate {
    FxFactCandidate::manual(FxRatio::try_new(value, 1).unwrap(), None).unwrap()
}
async fn close(db: TestDatabase, service: Arc<FxRateService>) {
    assert!(
        service
            .close_and_drain_until(tokio::time::Instant::now() + Duration::from_secs(5))
            .await
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn request_and_current_use_one_published_fact_and_status_recovers_after_a_real_read_failure()
{
    let (db, service, _) = fixture().await;
    assert_eq!(
        service.freeze().await.unwrap().1.candidate().source(),
        FxSource::Preset
    );
    let pair = service.state().await.unwrap().control.pair();
    let saved = service
        .manual(pair, candidate(7))
        .await
        .unwrap()
        .state
        .current()
        .unwrap()
        .clone();
    db.execute_batch("ALTER TABLE fx_rate_fact RENAME TO synthetic_fx_storage_unavailable;")
        .await
        .unwrap();
    assert_eq!(
        service.freeze().await.unwrap().1,
        saved,
        "freezing does not query a historical table"
    );
    assert_eq!(
        service.current_snapshot().await.unwrap().1,
        Some(saved.clone())
    );
    assert!(service.state().await.is_err());
    assert_eq!(service.freeze().await, Err(FxSnapshotError::Unavailable));
    db.execute_batch("ALTER TABLE synthetic_fx_storage_unavailable RENAME TO fx_rate_fact;")
        .await
        .unwrap();
    assert_eq!(
        service.state().await.unwrap().control.current(),
        Some(&saved)
    );
    assert_eq!(service.freeze().await.unwrap().1, saved);
    close(db, service).await;
}
#[tokio::test]
async fn rollback_clock_rejects_latest_fact_even_when_an_older_historical_fact_is_eligible() {
    let (db, service, clock) = fixture().await;
    let pair = service.state().await.unwrap().control.pair();
    let first = service.manual(pair, candidate(7)).await.unwrap();
    let frozen = service.freeze().await.unwrap().1;
    clock.store(NOW + 1000, Ordering::SeqCst);
    let latest = service
        .manual(first.state.pair(), candidate(8))
        .await
        .unwrap()
        .state
        .current()
        .unwrap()
        .clone();
    clock.store(NOW + 500, Ordering::SeqCst);
    assert_eq!(
        Facts::effective_at(&db, NOW + 500).await.unwrap(),
        Some(frozen.clone())
    );
    assert_eq!(service.freeze().await, Err(FxSnapshotError::ClockRollback));
    assert_eq!(
        service.current_snapshot().await,
        Err(FxSnapshotError::ClockRollback)
    );
    assert_eq!(
        service.state().await.unwrap().control.current(),
        Some(&latest)
    );
    clock.store(NOW + 1000, Ordering::SeqCst);
    assert_eq!(service.freeze().await.unwrap().1, latest);
    assert_eq!(frozen.candidate().ratio(), FxRatio::try_new(7, 1).unwrap());
    close(db, service).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_manual_waiter_keeps_its_sql_commit_and_publication_owned_until_shutdown_join() {
    let (db, service, _) = fixture().await;
    let pair = service.state().await.unwrap().control.pair();
    let mut held =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    held.batch_execute("BEGIN IMMEDIATE;").unwrap();
    let waiter = tokio::spawn({
        let service = service.clone();
        async move { service.manual(pair, candidate(7)).await }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while db.runtime().snapshot().active == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!waiter.is_finished());
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    service.stop_writes();
    let draining = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .close_and_drain_until(tokio::time::Instant::now() + Duration::from_secs(5))
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert!(
        !draining.is_finished(),
        "shutdown must wait for the started SQL operation and publication"
    );
    held.batch_execute("COMMIT;").unwrap();
    drop(held);
    let published = tokio::time::timeout(Duration::from_secs(5), service.freeze())
        .await
        .unwrap()
        .unwrap()
        .1;
    assert_eq!(
        Facts::control(&db).await.unwrap().current(),
        Some(&published)
    );
    assert_eq!(Facts::list(&db, None, 100).await.unwrap().items.len(), 2);
    assert!(draining.await.unwrap());
    assert_eq!(db.runtime().snapshot().active, 0);
    assert!(matches!(
        service.manual(pair, candidate(9)).await,
        Err(FxRateServiceError::Unavailable)
    ));
    close(db, service).await;
}
#[tokio::test]
async fn lost_committed_reply_is_recovered_but_the_error_response_and_one_fact_are_preserved() {
    let (db, service, _) = fixture().await;
    let pair = service.state().await.unwrap().control.pair();
    service.lose_next_committed_reply_for_test();
    assert!(matches!(
        service.manual(pair, candidate(7)).await,
        Err(FxRateServiceError::Repository(
            cyder_database::fx_rate::FxRateRepositoryError::Persistence(
                cyder_database::error::PersistenceError::ResultChannelClosed
            )
        ))
    ));
    let published = service.freeze().await.unwrap().1;
    assert_eq!(
        Facts::control(&db).await.unwrap().current(),
        Some(&published)
    );
    let retry = service.manual(pair, candidate(7)).await.unwrap();
    assert!(!retry.created);
    assert!(!retry.changed);
    assert_eq!(retry.state.current(), Some(&published));
    assert_eq!(Facts::list(&db, None, 100).await.unwrap().items.len(), 2);
    close(db, service).await;
}

#[tokio::test]
async fn uncertain_commit_with_failed_recovery_refuses_freeze_until_a_successful_control_read() {
    let (db, service, _) = fixture().await;
    let pair = service.state().await.unwrap().control.pair();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    service.lose_next_committed_reply_for_test();
    service.pause_next_recovery_for_test(entered.clone(), release.clone());
    let operation = tokio::spawn({
        let service = service.clone();
        async move { service.manual(pair, candidate(7)).await }
    });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    assert!(
        Facts::control(&db).await.unwrap().current().is_some(),
        "the real transaction has committed"
    );
    db.execute_batch("ALTER TABLE fx_rate_fact RENAME TO synthetic_uncertain_fx_storage;")
        .await
        .unwrap();
    release.notify_one();
    assert!(matches!(
        operation.await.unwrap(),
        Err(FxRateServiceError::Repository(
            cyder_database::fx_rate::FxRateRepositoryError::Persistence(
                cyder_database::error::PersistenceError::ResultChannelClosed
            )
        ))
    ));
    assert_eq!(service.freeze().await, Err(FxSnapshotError::Unavailable));
    assert_eq!(
        service.current_snapshot().await,
        Err(FxSnapshotError::Unavailable)
    );
    db.execute_batch("ALTER TABLE synthetic_uncertain_fx_storage RENAME TO fx_rate_fact;")
        .await
        .unwrap();
    let retry = service.manual(pair, candidate(7)).await.unwrap();
    assert!(!retry.created);
    assert!(!retry.changed);
    assert_eq!(
        service.freeze().await.unwrap().1,
        retry.state.current().unwrap().clone()
    );
    assert_eq!(Facts::list(&db, None, 100).await.unwrap().items.len(), 2);
    close(db, service).await;
}
