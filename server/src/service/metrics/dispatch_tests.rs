use super::*;
use crate::{config::MetricsConfig, service::metrics::MetricsService};
use cyder_database::{
    TestDatabase, terminal_v19::TerminalRequestInputV19, terminal_v20::TerminalStoreV20,
};
#[path = "../../../../crates/database/tests/fixtures/operations_statistics/mod.rs"]
mod source;
use cyder_domain::{
    request_evidence::{
        RequestRecordId,
        v17::{EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17},
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    },
    usage::v2::RequestUsageFact,
};

async fn append(db: &TestDatabase, template: &TerminalRequestInputV19, id: i64) {
    let mut graph = template.clone();
    graph.record_id = id;
    graph.received_at = 1_800_000_000_000 + id;
    graph.persisted_at = graph.received_at + 1;
    graph.channel = None;
    graph.diagnostic_context = None;
    graph.billing_profiles.clear();
    graph.upstream_outcome = "NOT_DISPATCHED".into();
    graph.actual_response_mode = "NOT_FORMED".into();
    let mut record = template.envelope.request_record().clone();
    record.request_id =
        RequestRecordId::parse(format!("30000000-0000-4000-8000-{id:012}")).unwrap();
    record.execution = None;
    record.terminal = EvidenceTerminalV17 {
        status: EvidenceTerminalStatusV17::Cancelled,
        stage: EvidenceTerminalStageV17::PreDispatch,
        downstream_formed: false,
    };
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    TerminalStoreV20::persist(db, source::native(graph, db))
        .await
        .unwrap();
}
async fn fixture(name: &str, sqlite: bool) -> (TestDatabase, TerminalRequestInputV19) {
    let db = if sqlite {
        TestDatabase::new_sqlite_default(name).await
    } else {
        let database = "cyder_pre1_operations_statistics_optimization_test";
        let url = source::baseline::accounting::dedicated_postgres_url(database);
        TestDatabase::reset_dedicated_postgres17_schema(&url, database, "postgres");
        TestDatabase::new_postgres(&url).await
    };
    let (template, _) = source::install_21(&db).await;
    source::start(&db).unwrap();
    db.refresh_statistics_schema_boundary();
    (db, template)
}
fn hooks(budget: Duration) -> Arc<TestHooks> {
    Arc::new(TestHooks {
        width: 1,
        budget,
        paused: Default::default(),
        hold: std::sync::atomic::AtomicBool::new(true),
        entered: Default::default(),
        resume: tokio::sync::Semaphore::new(0),
        observed: Default::default(),
    })
}
async fn fairness(sqlite: bool) {
    let (db, template) = fixture("metrics-dispatch-fairness.sqlite", sqlite).await;
    for id in 10000..10008 {
        append(&db, &template, id).await;
    }
    let metrics = Arc::new(MetricsService::new(db.runtime(), MetricsConfig::default()));
    let hooks = hooks(Duration::from_secs(1));
    metrics.statistics_dispatch.lock().unwrap().hooks = Some(hooks.clone());
    let worker = tokio::spawn({
        let metrics = metrics.clone();
        async move { metrics.tick_statistics_worker().await }
    });
    tokio::time::timeout(Duration::from_secs(5), hooks.entered.notified())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1050)).await;
    hooks
        .hold
        .store(false, std::sync::atomic::Ordering::Release);
    hooks.resume.add_permits(2);
    let first = worker.await.unwrap();
    assert_eq!(first.processed, 0);
    assert_eq!(first.failed, 0, "budget is deferral, not a source failure");
    assert!(metrics.statistics_dispatch.lock().unwrap().len() > 1);
    assert_eq!(
        hooks.observed.lock().unwrap().len(),
        if sqlite { 1 } else { 2 },
        "no dispatch after the absolute deadline"
    );
    for id in 20000..20003 {
        append(&db, &template, id).await;
        let before = hooks.observed.lock().unwrap().len();
        let facts = source::baseline::accounting::snapshot::finance(&db);
        let tick = metrics.tick_statistics_worker().await;
        assert_eq!(source::baseline::accounting::snapshot::finance(&db), facts);
        assert_eq!(tick.failed, 0);
        assert_eq!(
            hooks.observed.lock().unwrap()[before],
            vec![id],
            "new arrivals precede retained backlog"
        );
        assert!(
            StatisticsRepository::pending_items_for_request(&db, id)
                .await
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        StatisticsRepository::pending_items(&db, 5000)
            .await
            .unwrap()
            .len(),
        0
    );
    let observed = hooks.observed.lock().unwrap();
    let flattened: Vec<_> = observed
        .iter()
        .skip(if sqlite { 1 } else { 2 })
        .flatten()
        .copied()
        .collect();
    assert_eq!(
        flattened.len(),
        flattened.iter().copied().collect::<BTreeSet<_>>().len(),
        "request candidates are disjoint"
    );
    drop(observed);
    println!(
        "OPT_WORKER {}",
        serde_json::json!({"backend": if sqlite {"sqlite"} else {"postgres17"}, "deadline_deferral":true,"new_arrival_rounds":3,"backlog_drained":true,"source_requests_max":48})
    );
    db.runtime().close_and_drain().await;
}
async fn cancellation(sqlite: bool) {
    let (db, _) = fixture("metrics-dispatch-cancel.sqlite", sqlite).await;
    let metrics = Arc::new(MetricsService::new(db.runtime(), MetricsConfig::default()));
    let hooks = hooks(Duration::from_secs(5));
    metrics.statistics_dispatch.lock().unwrap().hooks = Some(hooks.clone());
    let worker = tokio::spawn({
        let metrics = metrics.clone();
        async move { metrics.tick_statistics_worker().await }
    });
    tokio::time::timeout(Duration::from_secs(5), hooks.entered.notified())
        .await
        .unwrap();
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert!(metrics.operation_gate.try_lock().is_err());
    hooks
        .hold
        .store(false, std::sync::atomic::Ordering::Release);
    hooks.resume.add_permits(2);
    let guard = tokio::time::timeout(Duration::from_secs(5), metrics.operation_gate.lock())
        .await
        .unwrap();
    assert!(
        !StatisticsRepository::pending_items(&db, 5000)
            .await
            .unwrap()
            .is_empty()
    );
    drop(guard);
    drop(metrics);
    let restarted = MetricsService::new(db.runtime(), MetricsConfig::default());
    super::super::drain_statistics_for_test(&db, &restarted).await;
    assert!(
        StatisticsRepository::pending_items(&db, 5000)
            .await
            .unwrap()
            .is_empty()
    );
    println!(
        "OPT_WORKER {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"}, "caller_cancel_gate_retained":true,"durable_restart_recovery":true,"source_requests_max":48})
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn deadline_carries_old_work_and_new_arrivals_get_first_batch() {
    fairness(true).await;
}
#[tokio::test]
async fn cancelled_tick_keeps_gate_until_envelope_drains_and_restart_recovers() {
    cancellation(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL 17 service fixture"]
async fn postgres17_dispatch_service_budget_fairness() {
    fairness(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL 17 service fixture"]
async fn postgres17_dispatch_service_cancel_restart() {
    cancellation(false).await;
}

fn candidate(id: i64) -> StatisticsPendingRequest {
    StatisticsPendingRequest {
        cursor: StatisticsRequestCursor {
            received_at: id,
            request_record_id: id,
        },
        pending_count: 6,
        request_pending: true,
    }
}
#[test]
fn candidate_queue_bound_reserves_a_fresh_batch_and_deduplicates() {
    // Synthetic queue identities only; no source graph or large dataset.
    let mut state = DispatchState::default();
    state.enqueue((1..=801).map(candidate).collect(), false);
    assert!(state.enqueue((802..=833).map(candidate).collect(), true));
    assert_eq!(state.len(), CAPACITY);
    assert_eq!(
        state.ready.front().unwrap().requests[0]
            .cursor
            .request_record_id,
        802
    );
    state.enqueue((802..=833).map(candidate).collect(), true);
    assert_eq!(state.len(), CAPACITY);
    assert!(state.enqueue((834..=865).map(candidate).collect(), true));
    assert!(state.len() <= CAPACITY);
    assert_eq!(state.ids().len(), state.len());
    assert_eq!(
        state.ready.front().unwrap().requests[0]
            .cursor
            .request_record_id,
        834
    );
    assert!(state.len() * 6 <= 5000);
}
#[test]
fn failed_single_is_quarantined_until_the_next_round() {
    let mut state = DispatchState::default();
    state.enqueue(vec![candidate(1)], false);
    let work = state.ready.pop_front().unwrap();
    let report = StatisticsBatchResult {
        failed: vec![(
            1,
            cyder_database::error::PersistenceError::DatabaseFatal(Some("bad source".into())),
        )],
        ..Default::default()
    };
    let mut result = MetricsWorkerTickResult::default();
    accept(&mut state, work, report, &mut result);
    state.enqueue(vec![candidate(1), candidate(2)], false);
    assert_eq!(result.failed, 1);
    assert_eq!(state.retry.len(), 1);
    assert!(
        state
            .ready
            .iter()
            .flat_map(|w| w.requests.iter())
            .all(|r| r.cursor.request_record_id != 1)
    );
    assert_eq!(state.ids(), BTreeSet::from([1, 2]));
}

#[test]
fn unready_source_receipt_stays_in_the_bounded_retry_queue() {
    use cyder_database::statistics::{StatisticsBatchRequestResult, StatisticsPendingItem};
    let work = Work {
        requests: vec![candidate(1)],
        continuation: None,
    };
    let report = StatisticsBatchResult {
        committed: vec![StatisticsBatchRequestResult {
            request_record_id: 1,
            outcomes: vec![(
                StatisticsPendingItem {
                    request_record_id: 1,
                    family: "USAGE".into(),
                    amount_kind: "NONE".into(),
                },
                StatisticsIngestOutcome::Pending,
            )],
        }],
        ..Default::default()
    };
    let mut state = DispatchState::default();
    let mut result = MetricsWorkerTickResult::default();
    accept(&mut state, work, report, &mut result);
    assert_eq!(result.failed, 1);
    assert_eq!(state.len(), 1);
    assert_eq!(
        state.retry.front().unwrap().requests[0]
            .cursor
            .request_record_id,
        1
    );
    assert!(state.ready.is_empty());
}
