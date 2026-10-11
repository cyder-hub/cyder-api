//! Atomicity, finite isolation and runtime ownership against native bounded facts.
use crate::fixture;
use cyder_database::{
    runtime::DatabaseMeasurement,
    statistics::{StatisticsBatchTestOptions, StatisticsIngestOutcome, StatisticsRepository},
};
use std::{sync::Arc, time::Duration};

fn generous() -> StatisticsBatchTestOptions {
    StatisticsBatchTestOptions {
        transaction_budget: Some(Duration::from_secs(20)),
        round_budget: Some(Duration::from_secs(60)),
        ..Default::default()
    }
}

async fn mixed_replay_and_isolation(sqlite: bool) {
    for shape in [fixture::Shape::Dense, fixture::Shape::Sparse] {
        let (db, ids) = fixture::populate(fixture::fresh_database(sqlite).await, shape, 16).await;
        fixture::driver::prepare_pending(&db, &ids).await;
        let facts = fixture::observe::source_digest(&db);
        let measurement = DatabaseMeasurement::default();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        let selected = vec![10003, 10001, 10002];
        let result = StatisticsRepository::test_ingest_request_batch(
            &db,
            selected.clone(),
            fixture::NOW + 2,
            generous(),
        )
        .await
        .unwrap();
        assert_eq!(result.attempts, 1, "{result:?}");
        assert_eq!(result.committed_sub_batches, 1);
        assert!(result.failed.is_empty() && result.deferred.is_empty());
        assert_eq!(
            result
                .committed
                .iter()
                .map(|r| r.request_record_id)
                .collect::<Vec<_>>(),
            selected
        );
        let metrics = measurement.snapshot();
        assert_eq!(metrics.transaction_begins, 1);
        assert_eq!(metrics.transaction_commits, 1);
        assert_eq!(metrics.source_assemblies, 3);
        assert_eq!(metrics.prepared_expansions, 3);
        assert_eq!(
            fixture::scalar(
                &db,
                "SELECT usd_mask AS value FROM statistics_operations_money_state WHERE request_record_id=10001"
            ),
            3
        );
        let digest = fixture::observe::projection_digest(&db);
        let replay = StatisticsRepository::test_ingest_request_batch(
            &db,
            selected,
            fixture::NOW + 2,
            generous(),
        )
        .await
        .unwrap();
        assert!(
            replay
                .committed
                .iter()
                .flat_map(|r| &r.outcomes)
                .all(|(_, o)| *o == StatisticsIngestOutcome::Existing)
        );
        assert_eq!(fixture::observe::projection_digest(&db), digest);
        // Inject after an actual first-family write. Every original transaction
        // must roll back before splitting, so the bad request remains untouched.
        let chosen = vec![10004, 10005, 10006, 10007];
        let before_bad = fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id=10005 AND status='PENDING'",
        );
        measurement.reset();
        let result = StatisticsRepository::test_ingest_request_batch(
            &db,
            chosen.clone(),
            fixture::NOW + 2,
            StatisticsBatchTestOptions {
                fail_request_id: Some(10005),
                fail_after_family: Some(1),
                ..generous()
            },
        )
        .await
        .unwrap();
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].0, 10005);
        assert_eq!(
            result
                .committed
                .iter()
                .map(|r| r.request_record_id)
                .collect::<Vec<_>>(),
            vec![10004, 10006, 10007]
        );
        assert!(result.attempts <= 2 * chosen.len() - 1);
        assert_eq!(
            fixture::scalar(
                &db,
                "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id=10005 AND status='PENDING'"
            ),
            before_bad
        );
        assert_eq!(
            fixture::scalar(
                &db,
                "SELECT COUNT(*) AS value FROM statistics_operations_money_state WHERE request_record_id=10005"
            ),
            0
        );
        let isolated = measurement.snapshot();
        assert_eq!(
            isolated.transaction_commits,
            result.committed_sub_batches as u64
        );
        assert_eq!(isolated.transaction_begins, result.attempts as u64);
        assert_eq!(
            isolated.transaction_rollbacks,
            (result.attempts - result.committed_sub_batches) as u64
        );
        assert!(
            !StatisticsRepository::complete_rebuild_if_drained(&db, fixture::NOW + 3)
                .await
                .unwrap(),
            "discovery cursor cannot hide the isolated pending request"
        );
        let before_all = fixture::observe::projection_digest(&db);
        let all_failed = StatisticsRepository::test_ingest_request_batch(
            &db,
            vec![10008, 10009, 10010, 10011],
            fixture::NOW + 2,
            StatisticsBatchTestOptions {
                fail_all_requests: true,
                fail_after_family: Some(1),
                ..generous()
            },
        )
        .await
        .unwrap();
        assert_eq!(all_failed.attempts, 7);
        assert_eq!(all_failed.failed.len(), 4);
        assert_eq!(all_failed.committed_sub_batches, 0);
        assert_eq!(fixture::observe::projection_digest(&db), before_all);
        db.runtime().set_test_measurement(None);
        fixture::driver::drain(&db).await;
        fixture::verify::oracle(&db, &ids).await;
        assert_eq!(fixture::observe::source_digest(&db), facts);
        println!(
            "OPT_BATCH {}",
            serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"shape":shape,"source_requests":16,"atomic":metrics,"isolation":isolated,"maximum_attempts":all_failed.attempts,"oracle":"passed","facts":"preserved"})
        );
        db.runtime().close_and_drain().await;
    }
}

async fn budget_rollback_and_single_fallback(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let zero = StatisticsRepository::test_ingest_request_batch(
        &db,
        vec![10002, 10003],
        fixture::NOW + 2,
        StatisticsBatchTestOptions {
            round_budget: Some(Duration::ZERO),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(zero.attempts, 0);
    assert_eq!(zero.deferred, vec![10002, 10003]);
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let runtime = db.runtime().clone();
    let input = StatisticsBatchTestOptions {
        pause_request_id: Some(10002),
        entered: Some(entered.clone()),
        resume: Some(resume.clone()),
        transaction_budget: Some(Duration::from_secs(1)),
        ..generous()
    };
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let task = tokio::spawn(async move {
        StatisticsRepository::test_ingest_request_batch(
            &runtime,
            vec![10002, 10003],
            fixture::NOW + 2,
            input,
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    resume.add_permits(8);
    let result = task.await.unwrap();
    assert_eq!(result.attempts, 3);
    assert_eq!(result.committed_sub_batches, 2, "{result:?}");
    assert_eq!(result.committed.len(), 2);
    assert!(result.failed.is_empty() && result.deferred.is_empty());
    let metrics = measurement.snapshot();
    assert_eq!(metrics.transaction_rollbacks, 1);
    assert_eq!(metrics.transaction_commits, 2);
    db.runtime().set_test_measurement(None);
    fixture::driver::drain(&db).await;
    fixture::verify::oracle(&db, &ids).await;
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_BATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"budget_rollback":metrics,"single_fallback":"passed","zero_round":"deferred","oracle":"passed"})
    );
    db.runtime().close_and_drain().await;
}

async fn cancellation_preserves_owner(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let runtime = db.runtime().clone();
    let options = StatisticsBatchTestOptions {
        pause_request_id: Some(10002),
        entered: Some(entered.clone()),
        resume: Some(resume.clone()),
        ..generous()
    };
    let task = tokio::spawn(async move {
        StatisticsRepository::test_ingest_request_batch(
            &runtime,
            vec![10002, 10003],
            fixture::NOW + 2,
            options,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let runtime = db.runtime().clone();
    let mut drain = tokio::spawn(async move { runtime.close_and_drain().await });
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut drain)
            .await
            .is_err()
    );
    resume.add_permits(1);
    let report = drain.await.unwrap();
    assert!(report.completed && report.unfinished == 0 && report.aborted == 0);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id IN (10002,10003) AND status='PENDING'"
        ),
        0
    );
    println!(
        "OPT_BATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"caller_cancelled":true,"owner_drained":report.completed,"aborted":report.aborted})
    );
}

#[tokio::test]
async fn sqlite_batch_mixed_replay_and_isolation() {
    mixed_replay_and_isolation(true).await;
}
#[tokio::test]
async fn sqlite_batch_budget_rollback_and_single_fallback() {
    budget_rollback_and_single_fallback(true).await;
}
#[tokio::test]
async fn sqlite_batch_cancellation_preserves_owner() {
    cancellation_preserves_owner(true).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_batch_mixed_replay_and_isolation() {
    mixed_replay_and_isolation(false).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_batch_budget_rollback_and_single_fallback() {
    budget_rollback_and_single_fallback(false).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_batch_cancellation_preserves_owner() {
    cancellation_preserves_owner(false).await;
}

async fn locks_conflicts_and_request_bound(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        32,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    for invalid in [vec![], vec![10002, 10002], vec![0], (1..=33).collect()] {
        assert!(
            StatisticsRepository::ingest_request_batch(&db, invalid, fixture::NOW + 2)
                .await
                .is_err()
        );
    }
    // Corrupt only a disposable derived marker; immutable source facts stay intact.
    db.execute_batch("UPDATE statistics_ingest_state SET source_fingerprint=(SELECT evidence_content_sha256 FROM request_record WHERE record_id=10003) WHERE request_record_id=10002 AND family='REQUEST'").await.unwrap();
    let conflict = StatisticsRepository::test_ingest_request_batch(
        &db,
        vec![10002, 10004],
        fixture::NOW + 2,
        generous(),
    )
    .await
    .unwrap();
    assert_eq!(conflict.failed.len(), 1);
    assert_eq!(conflict.failed[0].0, 10002);
    assert_eq!(conflict.committed.len(), 1);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id=10002 AND family='REQUEST' AND status='PENDING'"
        ),
        1
    );
    db.execute_batch("UPDATE statistics_ingest_state SET source_fingerprint=(SELECT evidence_content_sha256 FROM request_record WHERE record_id=10002) WHERE request_record_id=10002 AND family='REQUEST'").await.unwrap();
    let a = db.runtime().clone();
    let b = a.clone();
    let (left, right) = tokio::join!(
        StatisticsRepository::test_ingest_request_batch(
            &a,
            vec![10003, 10002],
            fixture::NOW + 2,
            generous()
        ),
        StatisticsRepository::test_ingest_request_batch(
            &b,
            vec![10002, 10003],
            fixture::NOW + 2,
            generous()
        )
    );
    for result in [left.unwrap(), right.unwrap()] {
        assert_eq!(result.attempts, 1, "{result:?}");
        assert_eq!(result.committed_sub_batches, 1);
        assert!(result.failed.is_empty() && result.deferred.is_empty());
    }
    // Completed marker fingerprint mismatches must also reject, without re-add.
    let original = fixture::observe::existing_projection_digest(&db);
    let versions = fixture::observe::summary_revisions(&db).unwrap();
    db.execute_batch("UPDATE statistics_ingest_state SET source_fingerprint=(SELECT evidence_content_sha256 FROM request_record WHERE record_id=10003) WHERE request_record_id=10002 AND family='REQUEST'").await.unwrap();
    let corrupted = fixture::observe::projection_digest(&db);
    let rejected = StatisticsRepository::ingest_request_batch(&db, vec![10002], fixture::NOW + 2)
        .await
        .unwrap();
    assert_eq!(rejected.failed.len(), 1);
    assert_eq!(fixture::observe::projection_digest(&db), corrupted);
    db.execute_batch("UPDATE statistics_ingest_state SET source_fingerprint=(SELECT evidence_content_sha256 FROM request_record WHERE record_id=10002) WHERE request_record_id=10002 AND family='REQUEST'").await.unwrap();
    assert_eq!(fixture::observe::existing_projection_digest(&db), original);
    crate::summary::audit(&db);
    assert_eq!(
        fixture::observe::summary_revisions(&db).unwrap(),
        (versions.0 + 2, versions.1)
    );
    let mut remaining = ids.clone();
    let mut attempts = 0;
    let mut committed = 0;
    for _ in 0..12 {
        let result =
            StatisticsRepository::ingest_request_batch(&db, remaining.clone(), fixture::NOW + 2)
                .await
                .unwrap();
        assert!(result.attempts <= 2 * remaining.len() - 1);
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        assert!(result.stopped_with.is_none(), "{:?}", result.stopped_with);
        attempts += result.attempts;
        committed += result.committed.len();
        remaining = result.deferred;
        if remaining.is_empty() {
            break;
        }
    }
    assert!(remaining.is_empty());
    assert_eq!(committed, 32);
    assert!(
        StatisticsRepository::pending_items(&db, 1500)
            .await
            .unwrap()
            .is_empty()
    );
    fixture::verify::oracle(&db, &ids).await;
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_BATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"source_requests":32,"opposite_input_locks":"passed","pending_and_completed_conflicts":"rejected","normal_budget_attempts":attempts,"committed_requests":committed,"oracle":"passed","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_batch_locks_conflicts_and_request_bound() {
    locks_conflicts_and_request_bound(true).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_batch_locks_conflicts_and_request_bound() {
    locks_conflicts_and_request_bound(false).await;
}

async fn uncertain_commit_replays_from_durable_markers(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let selected = vec![10002, 10003];
    let unknown = StatisticsRepository::test_ingest_request_batch(
        &db,
        selected.clone(),
        fixture::NOW + 2,
        StatisticsBatchTestOptions {
            lose_commit_receipt: true,
            ..generous()
        },
    )
    .await
    .unwrap();
    assert_eq!(unknown.attempts, 1);
    assert!(unknown.committed.is_empty() && unknown.failed.is_empty());
    assert_eq!(unknown.deferred, selected);
    assert!(unknown.stopped_with.is_some());
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id IN (10002,10003) AND status='PENDING'"
        ),
        0
    );
    let digest = fixture::observe::projection_digest(&db);
    let replay = StatisticsRepository::ingest_request_batch(&db, selected, fixture::NOW + 2)
        .await
        .unwrap();
    assert_eq!(replay.attempts, 1);
    assert!(
        replay
            .committed
            .iter()
            .flat_map(|r| &r.outcomes)
            .all(|(_, outcome)| *outcome == StatisticsIngestOutcome::Existing)
    );
    assert_eq!(fixture::observe::projection_digest(&db), digest);
    fixture::driver::drain(&db).await;
    fixture::verify::oracle(&db, &ids).await;
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_BATCH {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"commit_receipt_uncertain":"deferred without split","durable_replay":"all Existing","oracle":"passed","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_batch_uncertain_commit_replays_from_durable_markers() {
    uncertain_commit_replays_from_durable_markers(true).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_batch_uncertain_commit_replays_from_durable_markers() {
    uncertain_commit_replays_from_durable_markers(false).await;
}
