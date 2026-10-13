use super::*;
#[path = "../../../../../crates/database/tests/fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{TestDatabase, terminal_v20::TerminalStoreV20};
use cyder_domain::{
    enums::ActualResponseMode,
    statistics::quality::{QualityHistogram, QualityPercentile},
};
use fixture::baseline::accounting::snapshot::{finance, rows};

async fn raw_quality(db: &TestDatabase) {
    let (_, sources) = fixture::install_21(db).await;
    fixture::start(db).unwrap();
    db.refresh_statistics_schema_boundary();
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2);").await.unwrap();
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    for id in 4800..4824 {
        let mut graph = fixture::transition::v19::mixed_input(db, mixed, scheduled, id).await;
        graph.actual_response_mode = ActualResponseMode::NonStreaming.as_str().into();
        graph.total_duration_ms = 61_000 + (id - 4800) * 100;
        TerminalStoreV20::persist(db, fixture::native(graph, db))
            .await
            .unwrap();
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
    let before = finance(db);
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
            start_ms: end - 300_000,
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
            start_ms: end - 300_000,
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
    assert_eq!(finance(db), before);
    let mut changed = FactQualityJob::new(config, end).unwrap();
    assert!(
        !changed
            .advance(&db.runtime(), OperationsReadBudget::default())
            .await
            .unwrap()
    );
    let mut graph = fixture::transition::v19::mixed_input(db, mixed, scheduled, 4824).await;
    graph.actual_response_mode = ActualResponseMode::NonStreaming.as_str().into();
    graph.total_duration_ms = 62_000;
    TerminalStoreV20::persist(db, fixture::native(graph, db))
        .await
        .unwrap();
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
    const NAME: &str = "cyder_facts_notification_quality_test";
    let url = fixture::baseline::accounting::dedicated_postgres_url(NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, NAME, "postgres");
    raw_quality(&TestDatabase::new_postgres(&url).await).await;
}
