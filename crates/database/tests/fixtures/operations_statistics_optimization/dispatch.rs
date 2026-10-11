use crate::fixture;
use cyder_database::statistics::{
    StatisticsBatchControl, StatisticsBatchTestOptions, StatisticsRepository,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
fn options() -> StatisticsBatchTestOptions {
    StatisticsBatchTestOptions {
        transaction_budget: Some(Duration::from_secs(20)),
        round_budget: Some(Duration::from_secs(60)),
        ..Default::default()
    }
}
async fn candidates(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let expected = StatisticsRepository::pending_items(&db, 5000)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.request_record_id)
        .collect::<std::collections::BTreeSet<_>>();
    let rows = StatisticsRepository::pending_requests_page(&db, None, None, 833)
        .await
        .unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r.cursor.request_record_id)
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
    assert!(rows.windows(2).all(|p| p[0].cursor < p[1].cursor));
    assert!(rows.iter().all(|r| r.pending_count <= 6));
    let split = rows[rows.len() / 2].cursor;
    let prefix = StatisticsRepository::pending_requests_page(&db, None, Some(split), 833)
        .await
        .unwrap();
    let suffix = StatisticsRepository::pending_requests_page(&db, Some(split), None, 833)
        .await
        .unwrap();
    assert_eq!(prefix.len() + suffix.len(), rows.len());
    assert!(prefix.iter().all(|r| r.cursor <= split));
    assert!(suffix.iter().all(|r| r.cursor > split));
    let upper = StatisticsRepository::request_discovery_watermark(&db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(upper, rows.last().unwrap().cursor);
    assert!(
        StatisticsRepository::pending_requests_page(&db, None, None, 834)
            .await
            .is_err()
    );
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_DISPATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"}else{"postgres17"},"source_requests":16,"deduplicated_candidates":rows.len(),"split_cursor":"disjoint complete","watermark":"durable source","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
async fn continuation(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let control = StatisticsBatchControl::new(Instant::now() + Duration::from_secs(60));
    let cancel = control.clone();
    let run_db = db.clone();
    let first_options = StatisticsBatchTestOptions {
        fail_request_id: Some(10002),
        fail_after_family: Some(1),
        pause_request_id: Some(10003),
        entered: Some(entered.clone()),
        resume: Some(resume.clone()),
        ..options()
    };
    let task = tokio::spawn(async move {
        StatisticsRepository::test_ingest_request_batch_controlled(
            &run_db,
            vec![10002, 10003, 10004, 10005],
            fixture::NOW + 2,
            control,
            first_options,
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    cancel.cancel();
    resume.add_permits(1);
    let first = task.await.unwrap();
    assert_eq!(first.attempts, 4);
    assert_eq!(first.failed.len(), 1);
    assert_eq!(first.failed[0].0, 10002);
    assert_eq!(first.committed.len(), 1);
    assert_eq!(first.deferred, vec![10004, 10005]);
    let work = first.continuation.unwrap();
    assert_eq!(work.request_ids(), first.deferred);
    let second =
        StatisticsRepository::test_resume_request_batch(&db, work, fixture::NOW + 2, options())
            .await
            .unwrap();
    assert_eq!(second.attempts, 1);
    assert_eq!(second.committed.len(), 2);
    assert!(second.failed.is_empty() && second.deferred.is_empty());
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_DISPATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"}else{"postgres17"},"source_requests":16,"before_cancel_attempts":first.attempts,"after_resume_attempts":second.attempts,"bad_prefix_not_repeated":true,"accepted_owner_completed":true,"facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
async fn owner_guard(sqlite: bool) {
    struct Guard(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let guard = Arc::new(Guard(dropped.clone()));
    let control = StatisticsBatchControl::new(Instant::now() + Duration::from_secs(60))
        .with_owner_guard(guard);
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let run_db = db.clone();
    let task = tokio::spawn({
        let entered = entered.clone();
        let resume = resume.clone();
        async move {
            StatisticsRepository::test_ingest_request_batch_controlled(
                &run_db,
                vec![10002],
                fixture::NOW + 2,
                control,
                StatisticsBatchTestOptions {
                    pause_request_id: Some(10002),
                    entered: Some(entered),
                    resume: Some(resume),
                    ..options()
                },
            )
            .await
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(!dropped.load(std::sync::atomic::Ordering::Acquire));
    resume.add_permits(1);
    let report = db.runtime().close_and_drain().await;
    assert!(report.completed);
    assert!(dropped.load(std::sync::atomic::Ordering::Acquire));
    println!(
        "OPT_DISPATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"}else{"postgres17"},"source_requests":16,"cancelled_caller_owner_guard":"retained through drain"})
    );
}
#[tokio::test]
async fn sqlite_dispatch_deduplicated_durable_candidates() {
    candidates(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_dispatch_deduplicated_durable_candidates() {
    candidates(false).await;
}
#[tokio::test]
async fn sqlite_dispatch_resumes_disjoint_split_stack() {
    continuation(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_dispatch_resumes_disjoint_split_stack() {
    continuation(false).await;
}
#[tokio::test]
async fn sqlite_dispatch_owner_guard_survives_caller_abort() {
    owner_guard(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_dispatch_owner_guard_survives_caller_abort() {
    owner_guard(false).await;
}

async fn interrupted_owner(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let control = StatisticsBatchControl::new(Instant::now() + Duration::from_secs(1));
    let closed = control.clone();
    let task = tokio::spawn({
        let db = db.clone();
        let entered = entered.clone();
        let resume = resume.clone();
        async move {
            StatisticsRepository::test_ingest_request_batch_controlled(
                &db,
                vec![10002],
                fixture::NOW + 2,
                control,
                StatisticsBatchTestOptions {
                    pause_request_id: Some(10002),
                    entered: Some(entered),
                    resume: Some(resume),
                    ..options()
                },
            )
            .await
            .unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    resume.add_permits(1);
    let report = task.await.unwrap();
    assert!(
        report.failed.is_empty() && report.deferred.is_empty() && report.stopped_with.is_none()
    );
    assert_eq!(
        report.committed.len(),
        1,
        "already accepted single-request owner drains beyond the round dispatch deadline"
    );
    assert!(report.continuation.is_none());
    let next = StatisticsRepository::ingest_request_batch_controlled(
        &db,
        vec![10003],
        fixture::NOW + 2,
        closed,
    )
    .await
    .unwrap();
    assert_eq!(next.attempts, 0);
    assert!(next.committed.is_empty() && next.failed.is_empty());
    assert_eq!(next.deferred, vec![10003]);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_DISPATCH {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"source_requests":16,"accepted_owner":"drained after dispatch deadline","subsequent_dispatch":"closed","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_dispatch_deadline_accepted_owner_drains() {
    interrupted_owner(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_dispatch_deadline_accepted_owner_drains() {
    interrupted_owner(false).await;
}
