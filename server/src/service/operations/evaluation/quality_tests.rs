use super::*;
#[path = "../../../../../crates/database/tests/fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    terminal_v22::{TerminalRequestInputV22, TerminalStoreV22},
    test_support::phase2_terminal as native,
};
use cyder_domain::cost::accounting::AccountingMode;
use cyder_domain::{
    enums::ActualResponseMode,
    statistics::quality::{QualityHistogram, QualityPercentile},
};
use fixture::baseline::accounting::snapshot::rows;

async fn persist_quality(db: &TestDatabase, id: i64, duration: i64) {
    let input = native::input(id, AccountingMode::CostOnly, None);
    let mut graph = input.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.total_duration_ms = duration;
    graph.record.persisted_at = 100 + duration;
    let value = native::rated_input(graph, input.usage().clone(), input.pricing().cloned());
    TerminalStoreV22::persist(
        db,
        TerminalRequestInputV22::new(
            value.terminal().clone(),
            value.usage().clone(),
            value.pricing().cloned().map(Box::new),
            None,
            None,
        ),
    )
    .await
    .unwrap();
}
fn native_finance(db: &TestDatabase) -> Vec<Vec<String>> {
    ["SELECT CAST(request_record_id AS TEXT)||':'||COALESCE(CAST(cost_amount_picos AS TEXT),'UNKNOWN')||':'||billing_json AS value FROM request_record_data ORDER BY request_record_id",
    "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id"].iter().map(|sql|rows(db,sql)).collect()
}
async fn raw_quality(db: &TestDatabase) {
    native::seed(db, AccountingMode::CostOnly, false).await;
    for id in 4800..4824 {
        persist_quality(db, id, 61_000 + (id - 4800) * 100).await;
    }
    // Current startup physically removes the derived state; only raw facts remain.
    let graph = fixture::login::source_graph(db);
    for table in [
        "statistics_rebuild_state",
        "statistics_operations_quality",
        "statistics_operations_histogram",
        "statistics_operations_key",
    ] {
        assert!(!graph.contains_key(table), "retired table remains: {table}");
    }
    let before = native_finance(db);
    let received = rows(
        db,
        "SELECT CAST(received_at AS TEXT) AS value FROM request_record WHERE record_id=4800",
    )[0]
    .parse::<i64>()
    .unwrap();
    let end = received + 1; // Exact partial minute; completion is outside it.
    let terminals = OperationsEvidenceRepository::received_terminals_with_budget(
        &db.runtime(),
        OperationsTerminalQuery {
            start_ms: end.saturating_sub(300_000).max(0),
            end_ms: end,
            after: None,
            limit: 500,
        },
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    let sample = terminals
        .facts
        .iter()
        .find(|f| f.cursor.record_id == 4800)
        .unwrap();
    assert!(sample.completed_at_ms > end);
    let scope = EventScope::Service {
        provider_id: sample.provider_id.unwrap(),
        channel_api: sample.channel_api.unwrap(),
        operation: sample.operation,
        response_mode: sample.response_mode.unwrap(),
    };
    let scoped = OperationsEvidenceRepository::received_terminals_for_scope_with_budget(
        &db.runtime(),
        OperationsTerminalQuery {
            start_ms: end.saturating_sub(300_000).max(0),
            end_ms: end,
            after: None,
            limit: 500,
        },
        scope,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert!(
        scoped
            .facts
            .iter()
            .all(|f| f.provider_id == sample.provider_id
                && f.channel_api == sample.channel_api
                && f.response_mode == sample.response_mode
                && f.operation == sample.operation)
    );
    assert_eq!(scoped.coverage.source_count, scoped.facts.len() as i64);
    let mut histogram = QualityHistogram::default();
    for fact in &scoped.facts {
        if fact.dispatched && fact.status == cyder_domain::enums::RequestRecordStatus::Success {
            histogram.add(fact.total_duration_ms).unwrap();
        }
    }
    assert!(histogram.snapshot().count >= 24);
    let quantile = histogram.quantile(QualityPercentile::P95).unwrap();
    let mut config = RuleConfig::default_for(RuleKind::SlowResponse, scope).unwrap();
    config.enabled = true;
    if let RuleParameters::Latency {
        p95_threshold_ms, ..
    } = &mut config.parameters
    {
        *p95_threshold_ms = Some(1000);
    }
    let mut job = FactQualityJob::new(config.clone(), end).unwrap();
    assert_eq!(
        job.finish(end).unwrap().evaluation.observation,
        ObservationState::Unavailable
    );
    assert!(
        !job.advance(&db.runtime(), OperationsReadBudget::default())
            .await
            .unwrap()
    );
    assert!(matches!(job.stage, Stage::Recheck));
    let saved_coverage = job.coverage;
    let cancelled = OperationsReadBudget::default();
    cancelled.cancel();
    assert!(job.advance(&db.runtime(), cancelled).await.is_err());
    assert!(matches!(job.stage, Stage::Recheck));
    assert_eq!(job.coverage, saved_coverage);
    assert_eq!(
        job.finish(end).unwrap().evaluation.verdict,
        RuleVerdict::Observe
    );
    assert!(
        job.advance(&db.runtime(), OperationsReadBudget::default())
            .await
            .unwrap()
    );
    let result = job.finish(end).unwrap();
    assert_eq!(result.evaluation.verdict, RuleVerdict::Fault);
    assert_eq!(result.evidence.affected_count, histogram.snapshot().count);
    assert!(result.evidence.sample_requests.len() <= 3);
    assert!(quantile.lower_ms > 1000);
    assert_eq!(native_finance(db), before);
    let mut changed = FactQualityJob::new(config, end).unwrap();
    assert!(
        !changed
            .advance(&db.runtime(), OperationsReadBudget::default())
            .await
            .unwrap()
    );
    persist_quality(db, 4824, 62_000).await;
    assert!(
        changed
            .advance(&db.runtime(), OperationsReadBudget::default())
            .await
            .is_err()
    );
    assert!(matches!(changed.stage, Stage::Invalid));
    assert_eq!(
        changed.finish(end).unwrap().evaluation,
        RuleEvaluation::unknown(ObservationState::Unavailable)
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_quality_from_native_facts_keeps_scope_receipt_histogram_cancel_and_generation() {
    raw_quality(&TestDatabase::new_sqlite_default("operations-fact-quality.sqlite").await).await;
}
#[tokio::test]
#[ignore = "named loopback PostgreSQL 17 cyder_facts_notification_quality_test"]
async fn postgres17_quality_from_native_facts_keeps_scope_receipt_histogram_cancel_and_generation()
{
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    raw_quality(&TestDatabase::new_postgres(&url).await).await;
}
