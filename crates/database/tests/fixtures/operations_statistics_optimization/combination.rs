//! Cross-boundary interleavings use the same native writers and batch/read runtime.
use crate::{fixture, summary};
use cyder_database::{
    TestDatabase, query_v2::QueryV2Repository, statistics::*,
    terminal_v19::TerminalRequestInputV19, terminal_v20::TerminalStoreV20,
};
use cyder_domain::{
    request_evidence::{
        RequestRecordId,
        v17::{EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17},
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    },
    statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
    },
    usage::v2::RequestUsageFact,
};
use std::{sync::Arc, time::Duration};

fn paused(
    entered: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Semaphore>,
) -> StatisticsBatchTestOptions {
    StatisticsBatchTestOptions {
        pause_request_id: Some(10002),
        entered: Some(entered),
        resume: Some(resume),
        transaction_budget: Some(Duration::from_secs(20)),
        round_budget: Some(Duration::from_secs(60)),
        ..Default::default()
    }
}
async fn settle(db: &TestDatabase, ids: &[i64]) {
    fixture::driver::drain(db).await;
    StatisticsRepository::complete_rebuild_if_drained(db, fixture::NOW + 10)
        .await
        .unwrap();
    summary::audit(db);
    fixture::verify::oracle(db, ids).await;
    crate::accumulator::lifetime_oracle(db, ids).await;
}
fn cancelled(mut input: TerminalRequestInputV19, received_at: i64) -> TerminalRequestInputV19 {
    input.record_id = 20000;
    input.received_at = received_at;
    input.persisted_at = fixture::NOW + 3;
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
    input
}

async fn native_marker_statement(sqlite: bool) {
    let (db, _, template) = fixture::populate_with_template(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Sparse,
        16,
    )
    .await;
    // Independent source columns determine all four billed marker values.
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state i JOIN request_record r ON r.record_id=i.request_record_id LEFT JOIN cost_fact c ON c.request_record_id=r.record_id WHERE i.request_record_id=10000 AND i.schema_epoch=3 AND i.status='PENDING' AND i.ingested_at=r.persisted_at AND i.source_fingerprint=CASE WHEN i.amount_kind='VALUATION_SOURCE' THEN c.canonical_sha256 ELSE r.evidence_content_sha256 END AND ((i.family IN ('REQUEST','USAGE') AND i.amount_kind='NONE') OR (i.family='MONEY' AND i.amount_kind IN ('VALUATION_SOURCE','WALLET_SOURCE')))"
        ),
        4
    );
    let native = crate::source_fixture::native(cancelled(template, fixture::NOW), &db);
    let before_facts = fixture::observe::source_digest(&db);
    let before_projection = fixture::observe::projection_digest(&db);
    if sqlite {
        db.execute_batch("CREATE TRIGGER opt_terminal_marker_fault BEFORE INSERT ON statistics_ingest_state WHEN NEW.request_record_id=20000 AND NEW.family='USAGE' BEGIN SELECT RAISE(ABORT,'injected marker failure'); END;").await.unwrap();
    } else {
        db.execute_batch("CREATE FUNCTION opt_terminal_marker_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.request_record_id=20000 AND NEW.family='USAGE' THEN RAISE EXCEPTION 'injected marker failure'; END IF; RETURN NEW; END; $$; CREATE TRIGGER opt_terminal_marker_fault BEFORE INSERT ON statistics_ingest_state FOR EACH ROW EXECUTE FUNCTION opt_terminal_marker_fault_fn();").await.unwrap();
    }
    assert!(
        TerminalStoreV20::persist(&db, native.clone())
            .await
            .is_err()
    );
    assert_eq!(fixture::observe::source_digest(&db), before_facts);
    assert_eq!(fixture::observe::projection_digest(&db), before_projection);
    summary::audit(&db);
    db.execute_batch(if sqlite {
        "DROP TRIGGER opt_terminal_marker_fault;"
    } else {
        "DROP TRIGGER opt_terminal_marker_fault ON statistics_ingest_state; DROP FUNCTION opt_terminal_marker_fault_fn();"
    }).await.unwrap();
    assert_eq!(
        TerminalStoreV20::persist(&db, native.clone())
            .await
            .unwrap(),
        cyder_database::terminal_v20::TerminalPersistOutcomeV20::Inserted
    );
    // No CostFact means no valuation marker, while wallet coverage remains.
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM cost_fact WHERE request_record_id=20000"
        ),
        0
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT family||':'||amount_kind AS value FROM statistics_ingest_state WHERE request_record_id=20000 ORDER BY family,amount_kind"
        ),
        ["MONEY:WALLET_SOURCE", "REQUEST:NONE", "USAGE:NONE"]
    );
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state i JOIN request_record r ON r.record_id=i.request_record_id WHERE i.request_record_id=20000 AND i.source_fingerprint=r.evidence_content_sha256 AND i.ingested_at=r.persisted_at AND i.status='PENDING' AND i.schema_epoch=3"
        ),
        3
    );
    summary::audit(&db);
    let committed_facts = fixture::observe::source_digest(&db);
    let committed_projection = fixture::observe::projection_digest(&db);
    assert_eq!(
        TerminalStoreV20::persist(&db, native).await.unwrap(),
        cyder_database::terminal_v20::TerminalPersistOutcomeV20::Existing
    );
    assert_eq!(fixture::observe::source_digest(&db), committed_facts);
    assert_eq!(
        fixture::observe::projection_digest(&db),
        committed_projection
    );
    println!(
        "OPT_NATIVE_MARKERS {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"requests":17,"billed_marker_values":"four match independent source digests/time","no_cost_marker_values":"request/usage/wallet only","fault":"entire graph/markers/summary rollback","replay":"no source/projection change"})
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_native_marker_statement_preserves_receipts_and_rollback() {
    native_marker_statement(true).await;
}

#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 native marker atomicity"]
async fn postgres17_native_marker_statement_preserves_receipts_and_rollback() {
    native_marker_statement(false).await;
}

async fn snapshot_writers(sqlite: bool) {
    let (db, ids, template) = fixture::populate_with_template(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Sparse,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let received = fixture::scalar(
        &db,
        "SELECT received_at AS value FROM request_record WHERE record_id=10002",
    );
    let range = StatisticsRange {
        start_ms: received.div_euclid(60000) * 60000,
        end_ms: (received.div_euclid(60000) + 1) * 60000,
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            OperationsSelection {
                view: OperationsView::Request,
                grouping: OperationsGrouping::Physical,
                filters: OperationsFilters::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            },
        )
        .unwrap(),
        page: StatisticsOperationsPage::default(),
        order: StatisticsOperationsOrder::Requests,
    };
    let native = crate::source_fixture::native(cancelled(template, received + 1), &db);
    let old = StatisticsRepository::operations_snapshot(&db, query.clone())
        .await
        .unwrap();
    let barrier = StatisticsOperationsReadBarrier::default();
    let reader = tokio::spawn({
        let runtime = db.runtime().clone();
        let query = query.clone();
        let barrier = barrier.clone();
        async move {
            StatisticsRepository::operations_snapshot_with_test_barrier(&runtime, query, barrier)
                .await
                .unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(10), barrier.entered())
        .await
        .unwrap();
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let batch = tokio::spawn({
        let db = db.clone();
        let options = paused(entered.clone(), resume.clone());
        async move {
            StatisticsRepository::test_ingest_request_batch(
                &db,
                vec![10002, 10003],
                fixture::NOW + 2,
                options,
            )
            .await
            .unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    let mut usd = tokio::task::JoinSet::new();
    for kind in ["VALUATION", "WALLET_DEBIT"] {
        let db = db.clone();
        usd.spawn(async move {
            QueryV2Repository::test_ensure_usd_projection_kind(&db, 10002, kind, fixture::NOW + 3)
                .await
                .unwrap();
        });
    }
    let terminal = tokio::spawn({
        let db = db.clone();
        async move { TerminalStoreV20::persist(&db, native).await.unwrap() }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM cost_usd_fact WHERE request_record_id=10002"
        ),
        0
    );
    resume.add_permits(1);
    let report = tokio::time::timeout(Duration::from_secs(20), batch)
        .await
        .unwrap()
        .unwrap();
    assert!(report.failed.is_empty() && report.deferred.is_empty());
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(result) = usd.join_next().await {
            result.unwrap();
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(20), terminal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM cost_usd_fact WHERE request_record_id=10002"
        ),
        2
    );
    let final_batch = StatisticsRepository::ingest_request_batch(
        &db,
        vec![20000, 10003, 10002],
        fixture::NOW + 4,
    )
    .await
    .unwrap();
    assert!(final_batch.failed.is_empty() && final_batch.deferred.is_empty());
    barrier.release();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(10), reader)
            .await
            .unwrap()
            .unwrap(),
        old,
        "every summary, aggregate, page, label and coverage remains in the first read snapshot"
    );
    let fresh = StatisticsRepository::operations_snapshot(&db, query)
        .await
        .unwrap();
    assert_ne!(fresh.snapshot_revision, old.snapshot_revision);
    assert_eq!(
        fresh.current.totals.totals.requests.total().unwrap(),
        old.current.totals.totals.requests.total().unwrap() + 3
    );
    summary::audit(&db);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT usd_mask AS value FROM statistics_operations_money_state WHERE request_record_id=10002"
        ),
        3
    );
    let facts = fixture::observe::source_digest(&db); // Includes legitimate native/USD appends.
    let ids = fixture::ids(&db);
    assert_eq!(ids.len(), 17);
    settle(&db, &ids).await;
    let projection = fixture::observe::projection_digest(&db);
    let replay = StatisticsRepository::ingest_request_batch(
        &db,
        vec![20000, 10003, 10002],
        fixture::NOW + 11,
    )
    .await
    .unwrap();
    assert!(replay.failed.is_empty() && replay.deferred.is_empty());
    assert_eq!(fixture::observe::projection_digest(&db), projection);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_COMBINATION {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"snapshot_writers","source_requests":17,"paused_batch":2,"usd_kinds":2,"native_appends":1,"frozen_snapshot":"whole DTO equal","fresh_total_delta":3,"usd_mask":3,"replay":"no changes","source_lifetime_oracles":"equal","facts":"preserved after legitimate appends"})
    );
    db.runtime().close_and_drain().await;
}
async fn disconnect_rebuild(sqlite: bool) {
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
    let batch = tokio::spawn({
        let db = db.clone();
        let options = paused(entered.clone(), resume.clone());
        async move {
            StatisticsRepository::test_ingest_request_batch(
                &db,
                vec![10002, 10003],
                fixture::NOW + 2,
                options,
            )
            .await
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    batch.abort();
    assert!(batch.await.unwrap_err().is_cancelled());
    assert!(
        db.runtime().snapshot().active > 0,
        "accepted callback retains ownership after caller disconnect"
    );
    let rebuild = tokio::spawn({
        let db = db.clone();
        async move {
            StatisticsRepository::start_full_rebuild(&db, fixture::NOW + 3)
                .await
                .unwrap()
        }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !rebuild.is_finished(),
        "rebuild waits for the accepted batch callback's fence"
    );
    resume.add_permits(1);
    tokio::time::timeout(Duration::from_secs(20), rebuild)
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while db.runtime().snapshot().active > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    summary::audit(&db);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT SUM(pending_count+awaiting_usd_count+ingested_count+usd_mask_sum) AS value FROM statistics_projection_summary_shard"
        ),
        0
    );
    assert_eq!(fixture::observe::source_digest(&db), facts);
    StatisticsRepository::scan_rebuild_batch(&db, 500, fixture::NOW + 4)
        .await
        .unwrap();
    settle(&db, &ids).await;
    let settled = fixture::observe::projection_digest(&db);
    let replay =
        StatisticsRepository::ingest_request_batch(&db, vec![10003, 10002], fixture::NOW + 11)
            .await
            .unwrap();
    assert!(replay.failed.is_empty() && replay.deferred.is_empty());
    assert_eq!(fixture::observe::projection_digest(&db), settled);
    let restart = db.restart_statistics_schema_for_test().unwrap();
    assert_eq!(restart.source_scan_queries, 0);
    assert_eq!(fixture::observe::projection_digest(&db), settled);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_COMBINATION {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"disconnect_rebuild","source_requests":16,"disconnected_caller":"accepted callback owned until drained","rebuild":"waited then zeroed summary","source_lifetime_oracles":"equal after recovery","replay":"no changes","restart_scans":0,"facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_combined_snapshot_batch_two_usd_and_terminal() {
    snapshot_writers(true).await;
}
#[tokio::test]
async fn sqlite_combined_disconnect_rebuild_recovery_restart() {
    disconnect_rebuild(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 combined transaction fixture"]
async fn postgres17_combined_snapshot_batch_two_usd_and_terminal() {
    snapshot_writers(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 combined transaction fixture"]
async fn postgres17_combined_disconnect_rebuild_recovery_restart() {
    disconnect_rebuild(false).await;
}
