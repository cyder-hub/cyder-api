//! Current26 and pinned25 paths share one bootstrap and ingest implementation.
use crate::{fixture, summary};
use cyder_database::{
    query_v2::QueryV2Repository,
    statistics::{StatisticsBatchTestOptions, StatisticsRepository},
};
use std::{sync::Arc, time::Duration};
async fn populated(sqlite: bool, pinned25: bool) -> cyder_database::TestDatabase {
    let db = fixture::fresh_database(sqlite).await;
    let (db, ids) = if pinned25 {
        fixture::populate_pinned25(db, fixture::Shape::Dense, 16).await
    } else {
        fixture::populate(db, fixture::Shape::Dense, 16).await
    };
    if pinned25 {
        fixture::driver::prepare_pending(&db, &ids).await;
        fixture::driver::drain(&db).await;
    }
    db
}
async fn upgrade(sqlite: bool) {
    let db = populated(sqlite, true).await;
    let facts = fixture::observe::source_digest(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
        ),
        25
    );
    let first = db.restart_statistics_schema_for_test().unwrap();
    assert!(first.source_scan_queries >= 2);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
        ),
        26
    );
    summary::audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    let before = fixture::observe::projection_digest(&db);
    let restart = db.restart_statistics_schema_for_test().unwrap();
    assert_eq!(restart.source_scan_queries, 0);
    assert!(restart.control_reads >= 1 && restart.shard_reads >= 1);
    assert_eq!(restart.query_errors, 0);
    assert_eq!(fixture::observe::projection_digest(&db), before);
    println!(
        "OPT_ACTIVATION {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"upgrade_restart","source_requests":16,"first":first,"restart":restart,"facts":"preserved","existing_projection":"preserved","normal_registration":26,"schema_epoch":3})
    );
    db.runtime().close_and_drain().await;
}
async fn atomic_markers(sqlite: bool) {
    let db = populated(sqlite, false).await;
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
        ),
        26
    );
    let pending = fixture::scalar(
        &db,
        "SELECT SUM(pending_count) AS value FROM statistics_projection_summary_shard",
    );
    assert!(
        pending > 0,
        "native terminal markers update summary without a Metrics tick"
    );
    summary::audit(&db);
    QueryV2Repository::ensure_usd_projection(&db, 10000, fixture::NOW + 1)
        .await
        .unwrap();
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT SUM(pending_count) AS value FROM statistics_projection_summary_shard"
        ),
        pending + 2
    );
    summary::audit(&db);
    let facts = fixture::observe::source_digest(&db);
    let report = StatisticsRepository::ingest_request_batch(&db, vec![10000], fixture::NOW + 2)
        .await
        .unwrap();
    assert!(report.failed.is_empty() && report.deferred.is_empty());
    summary::audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_ACTIVATION {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"native_usd_atomic","source_requests":16,"terminal":"summary committed before Metrics","usd":"two markers counted before Metrics","ingest":"equal source oracle","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
async fn interleave(sqlite: bool) {
    let db = populated(sqlite, false).await;
    let ids = fixture::ids(&db);
    fixture::driver::prepare_pending(&db, &ids).await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let worker = tokio::spawn({
        let db = db.clone();
        let entered = entered.clone();
        let resume = resume.clone();
        async move {
            StatisticsRepository::test_ingest_request_batch(
                &db,
                vec![10003, 10002],
                fixture::NOW + 2,
                StatisticsBatchTestOptions {
                    pause_request_id: Some(10002),
                    entered: Some(entered),
                    resume: Some(resume),
                    transaction_budget: Some(Duration::from_secs(20)),
                    round_budget: Some(Duration::from_secs(30)),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    let usd = tokio::spawn({
        let db = db.clone();
        async move {
            QueryV2Repository::ensure_usd_projection(&db, 10003, fixture::NOW + 3)
                .await
                .unwrap()
        }
    });
    tokio::task::yield_now().await;
    resume.add_permits(1);
    let first = tokio::time::timeout(Duration::from_secs(10), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(first.failed.is_empty() && first.deferred.is_empty());
    tokio::time::timeout(Duration::from_secs(10), usd)
        .await
        .unwrap()
        .unwrap();
    summary::audit(&db);
    let facts = fixture::observe::source_digest(&db);
    let final_batch =
        StatisticsRepository::ingest_request_batch(&db, vec![10002, 10003], fixture::NOW + 4)
            .await
            .unwrap();
    assert!(final_batch.failed.is_empty() && final_batch.deferred.is_empty());
    summary::audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    let before = fixture::scalar(
        &db,
        "SELECT rebuild_revision AS value FROM statistics_projection_summary_control",
    );
    StatisticsRepository::start_full_rebuild(&db, fixture::NOW + 5)
        .await
        .unwrap();
    assert!(
        fixture::scalar(
            &db,
            "SELECT rebuild_revision AS value FROM statistics_projection_summary_control"
        ) > before
    );
    summary::audit(&db);
    println!(
        "OPT_ACTIVATION {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"batch_usd_rebuild","source_requests":16,"opposite_input":"ordered request and shard locks","usd_append":"serialized without deadlock","rebuild":"version advanced without reset","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_activation_preserves25_and_restart_skips_scans() {
    upgrade(true).await;
}
#[tokio::test]
async fn sqlite_activation_native_usd_atomic_before_metrics() {
    atomic_markers(true).await;
}
#[tokio::test]
async fn sqlite_activation_batch_usd_rebuild_lock_order() {
    interleave(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 current26 fixture"]
async fn postgres17_activation_preserves25_and_restart_skips_scans() {
    upgrade(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 current26 fixture"]
async fn postgres17_activation_native_usd_atomic_before_metrics() {
    atomic_markers(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 current26 fixture"]
async fn postgres17_activation_batch_usd_rebuild_lock_order() {
    interleave(false).await;
}

async fn terminal_fence(sqlite: bool) {
    use cyder_database::{terminal_v19::TerminalRequestInputV19, terminal_v20::TerminalStoreV20};
    use cyder_domain::{
        request_evidence::{
            RequestRecordId,
            v17::{EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17},
            v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        },
        usage::v2::RequestUsageFact,
    };
    use diesel::{Connection, connection::SimpleConnection};
    let (db, mut input): (cyder_database::TestDatabase, TerminalRequestInputV19) =
        fixture::source_with_template(fixture::fresh_database(sqlite).await).await;
    input.record_id = 20000;
    input.received_at = fixture::NOW + 1;
    input.persisted_at = fixture::NOW + 2;
    input.channel = None;
    input.diagnostic_context = None;
    input.billing_profiles.clear();
    input.upstream_outcome = "NOT_DISPATCHED".into();
    input.actual_response_mode = "NOT_FORMED".into();
    let mut record = input.envelope.request_record().clone();
    record.request_id = RequestRecordId::parse("40000000-0000-4000-8000-000000020000").unwrap();
    record.execution = None;
    record.terminal = EvidenceTerminalV17 {
        status: EvidenceTerminalStatusV17::Cancelled,
        stage: EvidenceTerminalStageV17::PreDispatch,
        downstream_formed: false,
    };
    input.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    let native = crate::source_fixture::native(input, &db);
    let url = db.database_url().to_owned();
    let entered = Arc::new(tokio::sync::Notify::new());
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let held = tokio::task::spawn_blocking({
        let entered = entered.clone();
        move || {
            let mut conn: Box<dyn SimpleConnection + Send> = if sqlite {
                Box::new(diesel::SqliteConnection::establish(&url).unwrap())
            } else {
                Box::new(diesel::PgConnection::establish(&url).unwrap())
            };
            conn.batch_execute(if sqlite {"BEGIN IMMEDIATE;UPDATE statistics_rebuild_state SET updated_at=updated_at WHERE id=1;"}else{"BEGIN;SELECT id FROM statistics_rebuild_state WHERE id=1 FOR UPDATE;"}).unwrap();
            entered.notify_one();
            release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            conn.batch_execute("COMMIT;").unwrap();
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    let writer = tokio::spawn({
        let db = db.clone();
        async move { TerminalStoreV20::persist(&db, native).await.unwrap() }
    });
    tokio::time::timeout(Duration::from_secs(4), async {
        while db.runtime().snapshot().active == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !writer.is_finished(),
        "terminal waits behind the existing rebuild fence"
    );
    release_tx.send(()).unwrap();
    held.await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), writer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record WHERE record_id=20000"
        ),
        1
    );
    summary::audit(&db);
    println!(
        "OPT_ACTIVATION {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"terminal_rebuild_fence","source_requests":9,"held_fence":"writer waited","after_release":"native commit and summary equal"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_activation_terminal_obeys_rebuild_fence() {
    terminal_fence(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 current26 fixture"]
async fn postgres17_activation_terminal_obeys_rebuild_fence() {
    terminal_fence(false).await;
}
