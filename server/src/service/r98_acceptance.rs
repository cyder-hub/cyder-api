//! R9.8 bounded Evidence burst and post-commit projection competition acceptance.

use std::{sync::Arc, time::Duration};

use cyder_database::{
    TestDatabase, cost_analysis::CostAnalysisRepository, cost_fact::CostFactRepository,
    metrics::count_ingested_request_record_markers, request_record::RequestRecordRepository,
    runtime::DatabaseWorkload, usage_fact::UsageFactRepository,
};
use cyder_domain::cost::analysis::{CostAnalysisFilter, CostAnalysisTimeRange};
use futures::future::join_all;
use tokio::sync::Barrier;

use super::{
    cost_analysis::{
        CostAnalysisInterval, CostAnalysisProjectionMode, CostAnalysisQueryRequest,
        CostAnalysisReconciliationRequest, CostAnalysisScopeRequest, CostAnalysisService,
        CostAnalysisTimezone,
    },
    metrics::{MetricsService, types::MetricsRepairParams},
    request_evidence::{EvidenceWriter, RequestRecordPersistedSinkFanout},
};
use crate::config::{CostAnalysisConfig, EvidenceWriterConfig, MetricsConfig};

#[path = "../../../crates/database/tests/r99_capacity/workload.rs"]
mod workload;

const BURST_ROWS: u64 = 100;
const COMPETITION_ROWS: u64 = 128;
const CONCURRENT_PRODUCERS: u64 = 32;

enum SubmissionShape {
    OneBurst,
    FiveBarriers,
}

async fn services(
    database: &TestDatabase,
    analysis_batch_size: usize,
) -> (
    Arc<MetricsService>,
    Arc<CostAnalysisService>,
    Arc<EvidenceWriter>,
) {
    workload::prepare(database).await;
    let metrics = Arc::new(MetricsService::new(
        database.runtime(),
        MetricsConfig::default(),
    ));
    let analysis = Arc::new(CostAnalysisService::new(
        database.runtime(),
        CostAnalysisConfig {
            reconciliation_batch_size: analysis_batch_size,
            ..CostAnalysisConfig::default()
        },
    ));
    analysis
        .rebuild_to_completion_for_test()
        .await
        .expect("R9.8 fixture projection must start READY");
    let writer = Arc::new(EvidenceWriter::with_config_and_sink(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(RequestRecordPersistedSinkFanout::new(vec![
            metrics.clone(),
            analysis.clone(),
        ])),
    ));
    (metrics, analysis, writer)
}

async fn admit_range(writer: &Arc<EvidenceWriter>, start: u64, end: u64) {
    let results =
        join_all((start..=end).map(|ordinal| writer.admit_envelope(workload::envelope(ordinal))))
            .await;
    assert_eq!(results.len(), usize::try_from(end - start + 1).unwrap());
    assert!(
        results.into_iter().all(|result| result.accepted()),
        "healthy bounded burst must admit every Evidence envelope"
    );
}

async fn wait_for_writer(
    writer: &EvidenceWriter,
    predicate: impl Fn(&cyder_domain::request_evidence::EvidenceWriterSnapshot) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let snapshot = writer.snapshot();
            if predicate(&snapshot) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("R9.8 Writer state did not converge within 30 seconds");
}

fn request_id(ordinal: u64) -> String {
    format!("00990000-0000-4000-8000-{ordinal:012x}")
}

fn workload_case(ordinal: u64) -> u64 {
    (ordinal * 7 + workload::SEED) % 10
}

async fn assert_source_and_derived_facts(
    database: &TestDatabase,
    metrics: &MetricsService,
    analysis: &Arc<CostAnalysisService>,
    rows: u64,
) {
    let runtime = database.runtime();
    let mut record_ids = Vec::with_capacity(usize::try_from(rows).unwrap());
    for ordinal in 1..=rows {
        let expected_id = request_id(ordinal);
        let record = RequestRecordRepository::get_by_request_id(&runtime, &expected_id)
            .await
            .unwrap_or_else(|error| panic!("missing R9.8 RequestRecord {expected_id}: {error:?}"));
        assert_eq!(record.request_id, expected_id);
        assert_eq!(
            record.received_at,
            workload::BASE_TIME + i64::try_from(ordinal).unwrap() * 10
        );
        let has_billable_facts = workload_case(ordinal) != 0;
        assert_eq!(
            UsageFactRepository::load_for_request_record(&runtime, record.record_id())
                .await
                .expect("UsageFact lookup should succeed")
                .is_some(),
            has_billable_facts,
            "UsageFact presence drifted for ordinal {ordinal}"
        );
        assert_eq!(
            CostFactRepository::load(&runtime, record.record_id())
                .await
                .expect("CostFact lookup should succeed")
                .is_some(),
            has_billable_facts,
            "CostFact presence drifted for ordinal {ordinal}"
        );
        record_ids.push(record.record_id());
    }
    record_ids.sort_unstable();
    record_ids.dedup();
    assert_eq!(record_ids.len(), usize::try_from(rows).unwrap());

    let repair = metrics
        .repair_request_records(MetricsRepairParams {
            start_time: workload::BASE_TIME - 60_000,
            end_time: workload::BASE_TIME + i64::try_from(rows).unwrap() * 10 + 60_000,
            limit: usize::try_from(rows).unwrap(),
            dry_run: false,
        })
        .await
        .expect("final Metrics Repair should succeed");
    assert_eq!(repair.reconciliation.failed, 0, "{repair:?}");
    assert_eq!(
        repair.reconciliation.ingested,
        usize::try_from(rows).unwrap()
    );
    assert_eq!(
        count_ingested_request_record_markers(&runtime)
            .await
            .unwrap(),
        i64::try_from(rows).unwrap()
    );

    let active_epoch = analysis
        .rebuild_to_completion_for_test()
        .await
        .expect("final Cost Analysis rebuild should succeed");
    let validation = CostAnalysisRepository::validate_rebuild(
        &runtime,
        active_epoch,
        DatabaseWorkload::Foreground,
    )
    .await
    .expect("Cost Analysis rebuild validation should query");
    assert_eq!(validation.source_count, i64::try_from(rows).unwrap());
    assert_eq!(validation.projection_count, validation.source_count);
    assert_eq!(validation.measure_projection_count, validation.source_count);
    assert_eq!(validation.inconsistent_count, 0);
    assert_eq!(validation.orphan_measure_count, 0);

    let range = CostAnalysisTimeRange::try_new(
        workload::BASE_TIME - 1,
        workload::BASE_TIME + i64::try_from(rows).unwrap() * 10 + 100,
    )
    .unwrap();
    let preview = analysis
        .preview_reconciliation(CostAnalysisReconciliationRequest {
            range: range.clone(),
            limit: u16::try_from(rows).unwrap(),
        })
        .await
        .expect("final projection fingerprint preview should succeed");
    assert_eq!(preview.counts.pending, 0, "{preview:?}");
    assert_eq!(preview.counts.failed, 0, "{preview:?}");
    assert_eq!(preview.counts.fingerprint_conflict, 0, "{preview:?}");
    assert_eq!(preview.counts.corrupt_child, 0, "{preview:?}");
    assert_eq!(preview.counts.invalid_reference, 0, "{preview:?}");

    let query = analysis
        .query(
            CostAnalysisQueryRequest {
                scope: CostAnalysisScopeRequest {
                    range,
                    filters: CostAnalysisFilter::default(),
                    timezone: None,
                },
                interval: CostAnalysisInterval::Minute,
                top_n: 5,
            },
            CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await
        .expect("Cost Analysis final aggregate should query");
    assert_eq!(query.scan_count, rows);
}

async fn run_burst_shape(database: &TestDatabase, shape: SubmissionShape) {
    let (metrics, analysis, writer) = services(database, 500).await;
    match shape {
        SubmissionShape::OneBurst => admit_range(&writer, 1, BURST_ROWS).await,
        SubmissionShape::FiveBarriers => {
            for start in (1..=BURST_ROWS).step_by(20) {
                admit_range(&writer, start, start + 19).await;
                let report = writer
                    .flush()
                    .await
                    .expect("20-row barrier should complete");
                assert_eq!(report.gaps, 0, "{report:?}");
                assert_eq!(report.conflicts, 0, "{report:?}");
                assert_eq!(report.notification_failed, 0, "{report:?}");
                assert_eq!(report.notification_deferred, 0, "{report:?}");
            }
        }
    }
    let report = writer
        .flush()
        .await
        .expect("final burst barrier should complete");
    assert_eq!(report.inserted, BURST_ROWS, "{report:?}");
    assert_eq!(report.gaps, 0, "{report:?}");
    assert_eq!(report.conflicts, 0, "{report:?}");
    assert_eq!(report.notification_completed, BURST_ROWS, "{report:?}");
    assert_eq!(report.notification_failed, 0, "{report:?}");
    assert_eq!(report.notification_deferred, 0, "{report:?}");
    assert!(
        writer.snapshot().queue_high_water > 1,
        "burst did not overlap in the Writer queue"
    );
    assert_source_and_derived_facts(database, &metrics, &analysis, BURST_ROWS).await;
    let drain = writer.close_and_drain().await;
    assert!(drain.completed, "{drain:?}");
    let snapshot = writer.snapshot();
    assert_eq!(snapshot.queue_depth, 0);
    assert_eq!(snapshot.in_flight, 0);
    assert_eq!(snapshot.buffered_bytes, 0);
    assert_eq!(snapshot.notification_pending, 0);
}

async fn run_projection_competition(database: &TestDatabase) {
    let (metrics, analysis, writer) = services(database, 1).await;
    admit_range(&writer, 1, CONCURRENT_PRODUCERS).await;
    wait_for_writer(&writer, |snapshot| {
        snapshot.inserted == CONCURRENT_PRODUCERS
            && snapshot.notification_completed == CONCURRENT_PRODUCERS
    })
    .await;

    let producer_start = Arc::new(Barrier::new(
        usize::try_from(CONCURRENT_PRODUCERS + 1).unwrap(),
    ));
    let mut producers = Vec::new();
    for producer in 0..CONCURRENT_PRODUCERS {
        let writer = Arc::clone(&writer);
        let start = Arc::clone(&producer_start);
        producers.push(tokio::spawn(async move {
            start.wait().await;
            for wave in 0..3 {
                let ordinal = 33 + producer + wave * CONCURRENT_PRODUCERS;
                assert!(
                    writer
                        .admit_envelope(workload::envelope(ordinal))
                        .await
                        .accepted(),
                    "concurrent producer {producer} wave {wave} was rejected"
                );
            }
        }));
    }

    let rebuild_gate = Arc::new(Barrier::new(2));
    analysis.pause_next_rebuild_after_epoch_start(Arc::clone(&rebuild_gate));
    let rebuild = tokio::spawn({
        let analysis = Arc::clone(&analysis);
        async move { analysis.rebuild_to_completion_for_test().await }
    });
    rebuild_gate.wait().await;
    assert_eq!(
        analysis.status().await.unwrap().mode,
        CostAnalysisProjectionMode::Rebuilding
    );

    let repair_gate = Arc::new(Barrier::new(2));
    metrics.pause_next_repair_after_start(Arc::clone(&repair_gate));
    let competing_repair = tokio::spawn({
        let metrics = Arc::clone(&metrics);
        async move {
            metrics
                .repair_request_records(MetricsRepairParams {
                    start_time: workload::BASE_TIME - 60_000,
                    end_time: workload::BASE_TIME + 120_000,
                    limit: usize::try_from(COMPETITION_ROWS).unwrap(),
                    dry_run: false,
                })
                .await
        }
    });
    repair_gate.wait().await;
    assert!(metrics.ingest_status().await.unwrap().repair_in_progress);

    producer_start.wait().await;
    wait_for_writer(&writer, |snapshot| {
        snapshot.enqueued > snapshot.inserted && snapshot.queue_depth + snapshot.in_flight > 0
    })
    .await;
    assert_eq!(
        analysis.status().await.unwrap().mode,
        CostAnalysisProjectionMode::Rebuilding
    );
    assert!(metrics.ingest_status().await.unwrap().repair_in_progress);
    rebuild_gate.wait().await;
    repair_gate.wait().await;

    for producer in producers {
        producer.await.expect("concurrent producer should join");
    }
    let report = writer
        .flush()
        .await
        .expect("competition barrier should complete");
    let competing_repair = competing_repair
        .await
        .expect("competing Metrics Repair should join")
        .expect("competing Metrics Repair should complete");
    assert_eq!(
        competing_repair.reconciliation.failed, 0,
        "{competing_repair:?}"
    );
    rebuild
        .await
        .expect("competing Analysis rebuild should join")
        .expect("competing Analysis rebuild should complete");
    assert_eq!(report.inserted, COMPETITION_ROWS, "{report:?}");
    assert_eq!(report.gaps, 0, "{report:?}");
    assert_eq!(report.conflicts, 0, "{report:?}");
    assert_eq!(
        report.notification_completed, COMPETITION_ROWS,
        "{report:?}"
    );
    assert_eq!(report.notification_failed, 0, "{report:?}");
    assert_eq!(report.notification_deferred, 0, "{report:?}");
    let overlapped = writer.snapshot();
    assert!(overlapped.queue_high_water > 1);
    assert!(overlapped.in_flight_high_water > 0);
    assert_source_and_derived_facts(database, &metrics, &analysis, COMPETITION_ROWS).await;
    let drain = writer.close_and_drain().await;
    assert!(drain.completed, "{drain:?}");
    let snapshot = writer.snapshot();
    assert_eq!(snapshot.queue_depth, 0);
    assert_eq!(snapshot.in_flight, 0);
    assert_eq!(snapshot.buffered_bytes, 0);
    assert_eq!(snapshot.notification_pending, 0);
}

async fn run_sqlite_shapes() {
    let database = TestDatabase::new_sqlite_default("r98-burst.sqlite").await;
    run_burst_shape(&database, SubmissionShape::OneBurst).await;
    assert!(database.runtime().close_and_drain().await.completed);
    drop(database);

    let database = TestDatabase::new_sqlite_default("r98-barriers.sqlite").await;
    run_burst_shape(&database, SubmissionShape::FiveBarriers).await;
    assert!(database.runtime().close_and_drain().await.completed);
    drop(database);

    let database = TestDatabase::new_sqlite_default("r98-competition.sqlite").await;
    run_projection_competition(&database).await;
    assert!(database.runtime().close_and_drain().await.completed);
}

#[tokio::test]
async fn r98_sqlite_evidence_bursts_and_projection_competition_are_complete() {
    run_sqlite_shapes().await;
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn r98_postgres_evidence_bursts_and_projection_competition_are_complete() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target PostgreSQL 17 cyder_schema_test");
    for shape in [SubmissionShape::OneBurst, SubmissionShape::FiveBarriers] {
        TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        run_burst_shape(&database, shape).await;
        assert!(database.runtime().close_and_drain().await.completed);
        drop(database);
    }
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    run_projection_competition(&database).await;
    assert!(database.runtime().close_and_drain().await.completed);
}
