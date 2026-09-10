//! Service-side complement to the database capacity benchmark: the actual Writer,
//! post-commit Metrics/Analysis consumers, bounded scans and rebuilds.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use cyder_database::{TestDatabase, metrics::count_ingested_request_record_markers};
use cyder_domain::cost::analysis::{CostAnalysisFilter, CostAnalysisTimeRange};

use super::{
    cost_analysis::{
        CostAnalysisInterval, CostAnalysisQueryRequest, CostAnalysisScopeRequest,
        CostAnalysisService, CostAnalysisTimezone,
    },
    metrics::{MetricsService, types::MetricsRepairParams},
    request_evidence::{EvidenceWriter, RequestRecordPersistedSinkFanout},
};
use crate::config::{CostAnalysisConfig, EvidenceWriterConfig, MetricsConfig};

#[path = "../../../crates/database/tests/r99_capacity/workload.rs"]
mod workload;

const PIPELINE_BATCH_ROWS: u64 = 1;

#[tokio::test]
async fn r99_capacity_pipeline_fixture_contract() {
    let database = TestDatabase::new_sqlite_default("r99-pipeline-fixture.sqlite").await;
    pipeline(&database, "sqlite", 0, &[100]).await;
    assert!(database.runtime().close_and_drain().await.completed);
}

#[tokio::test]
#[ignore = "R9.9 controlled 20/50/100 three-repeat Writer/Analysis/Metrics capacity; dedicated PG17 URL required"]
async fn r99_capacity_pipeline() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target PostgreSQL 17 cyder_schema_test");
    // Single test owns the entire sequence; never measure the two engines concurrently.
    for repetition in 1..=3 {
        let database = TestDatabase::new_sqlite_default("r99-pipeline.sqlite").await;
        pipeline(&database, "sqlite", repetition, &workload::PIPELINE_SCALES).await;
        assert!(database.runtime().close_and_drain().await.completed);
        drop(database);
        TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        pipeline(
            &database,
            "postgres17",
            repetition,
            &workload::PIPELINE_SCALES,
        )
        .await;
        assert!(database.runtime().close_and_drain().await.completed);
    }
}

async fn pipeline(database: &TestDatabase, backend: &str, repetition: u32, scales: &[u64]) {
    println!(
        "R99_PIPELINE_EMPTY backend={backend} repetition={repetition} bytes={}",
        storage_bytes(database, backend)
    );
    workload::prepare(database).await;
    let metrics = Arc::new(MetricsService::new(
        database.runtime(),
        MetricsConfig::default(),
    ));
    let analysis = Arc::new(CostAnalysisService::new(
        database.runtime(),
        CostAnalysisConfig::default(),
    ));
    analysis.rebuild_to_completion_for_test().await.unwrap();
    let writer = EvidenceWriter::with_config_and_sink(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(RequestRecordPersistedSinkFanout::new(vec![
            metrics.clone(),
            analysis.clone(),
        ])),
    );
    let mut ingestion = Duration::ZERO;
    let mut batch_started = Instant::now();
    for ordinal in 1..=*scales.last().unwrap() {
        assert!(
            writer
                .admit_envelope(workload::envelope(ordinal))
                .await
                .accepted()
        );
        // Keep post-commit backlog bounded by an explicit batch barrier, independently
        // of scheduler speed; this also makes the measurement reproducible.
        if ordinal % PIPELINE_BATCH_ROWS == 0 || scales.contains(&ordinal) {
            let report = writer.flush().await.unwrap();
            assert_eq!(
                report.gaps,
                0,
                "unexpected evidence gaps: report={report:?} snapshot={:?}",
                writer.snapshot()
            );
            assert_eq!(report.conflicts, 0);
            assert_eq!(report.notification_failed, 0);
            assert_eq!(report.notification_deferred, 0);
            ingestion += batch_started.elapsed();
            batch_started = Instant::now();
        }
        if scales.contains(&ordinal) {
            let ingest_us = ingestion.as_micros();
            assert_eq!(
                count_ingested_request_record_markers(&database.runtime())
                    .await
                    .unwrap(),
                ordinal as i64
            );
            let scope = CostAnalysisScopeRequest {
                range: CostAnalysisTimeRange::try_new(
                    workload::BASE_TIME,
                    workload::BASE_TIME + ordinal as i64 * 10 + 100,
                )
                .unwrap(),
                filters: CostAnalysisFilter::default(),
                timezone: None,
            };
            let queries = database.query_counter().await;
            let before_query = queries.queries();
            let query_started = Instant::now();
            let result = analysis
                .query(
                    CostAnalysisQueryRequest {
                        scope,
                        interval: CostAnalysisInterval::Minute,
                        top_n: 5,
                    },
                    CostAnalysisTimezone::parse("UTC").unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(result.scan_count, ordinal);
            let query_us = query_started.elapsed().as_micros();
            let query_statements = queries.queries() - before_query;
            let before_rebuild = queries.queries();
            let rebuild_started = Instant::now();
            analysis.rebuild_to_completion_for_test().await.unwrap();
            let rebuild_us = rebuild_started.elapsed().as_micros();
            let rebuild_statements = queries.queries() - before_rebuild;
            let before_repair = queries.queries();
            let repair_started = Instant::now();
            let repair = metrics
                .repair_request_records(MetricsRepairParams {
                    start_time: workload::BASE_TIME,
                    end_time: workload::BASE_TIME + ordinal as i64 * 10 + 100,
                    limit: 100,
                    dry_run: false,
                })
                .await
                .unwrap();
            assert_eq!(repair.reconciliation.failed, 0);
            assert_eq!(repair.reconciliation.ingested, ordinal as usize);
            let repair_statements = queries.queries() - before_repair;
            assert_eq!(
                queries.covered_connections(),
                5,
                "recycled connection invalidated query measurement"
            );
            println!(
                "R99_SQL_COUNTS backend={backend} repetition={repetition} rows={ordinal} analysis_query={query_statements} analysis_rebuild={rebuild_statements} metrics_repair={repair_statements}"
            );
            let snapshot = writer.snapshot();
            println!(
                "R99_PIPELINE backend={backend} repetition={repetition} seed={} rows={ordinal} ingest_us={ingest_us} analysis_query_us={query_us} analysis_rebuild_us={rebuild_us} metrics_repair_us={} queue_peak={} buffered_bytes_peak={} in_flight_peak={} rss_kib={} storage_bytes={}",
                workload::SEED,
                repair_started.elapsed().as_micros(),
                snapshot.queue_high_water,
                snapshot.buffered_bytes_high_water,
                snapshot.in_flight_high_water,
                cyder_database::test_support::process_peak_resident_kib().unwrap(),
                storage_bytes(database, backend)
            );
            let query = format!(
                "SELECT p.request_record_id FROM cost_analysis_request_projection p INNER JOIN cost_analysis_measure_projection m ON m.request_record_id=p.request_record_id WHERE p.projection_epoch=(SELECT active_epoch FROM cost_analysis_projection_state WHERE id=1) AND p.cost_event_at >= {} AND p.cost_event_at < {} ORDER BY p.cost_event_at DESC, p.request_record_id DESC LIMIT 5001",
                workload::BASE_TIME,
                workload::BASE_TIME + ordinal as i64 * 10 + 100
            );
            let plan = if backend == "postgres17" {
                database.postgres_query_plan(&query)
            } else {
                database.sqlite_query_plan(&query)
            };
            println!(
                "R99_PLAN backend={backend} rows={ordinal} query=analysis_scan plan={}",
                plan.join(" | ")
            );
            batch_started = Instant::now();
        }
    }
    let drain = writer.close_and_drain().await;
    assert!(drain.completed);
    assert_eq!(drain.gaps, 0);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    println!(
        "R99_DRAIN backend={backend} repetition={repetition} rows={} elapsed_ms={} completed={} unfinished={}",
        scales.last().unwrap(),
        drain.elapsed_ms,
        drain.completed,
        drain.unfinished
    );
}

fn storage_bytes(database: &TestDatabase, backend: &str) -> u64 {
    if backend == "postgres17" {
        database.postgres_public_schema_size_bytes()
    } else {
        ["", "-wal", "-shm"]
            .into_iter()
            .map(|suffix| {
                std::fs::metadata(format!("{}{suffix}", database.database_url()))
                    .map_or(0, |metadata| metadata.len())
            })
            .sum()
    }
}
