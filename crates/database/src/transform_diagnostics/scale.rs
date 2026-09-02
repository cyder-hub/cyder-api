use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::{Duration, Instant},
};

use cyder_domain::{
    enums::{DownstreamProtocol, UpstreamProtocol},
    request_evidence::{TransformAction, TransformReasonCode},
    transform_diagnostics::{TransformDiagnosticOutcome, TransformIssueOutcome},
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

use crate::{
    TestDatabase,
    request_record::{
        RequestRecordListFilters, RequestRecordListPage, RequestRecordListQuery,
        RequestRecordRepository,
    },
    runtime::DatabaseBackendKind,
    test_support::process_peak_resident_kib,
};

use super::{
    TRANSFORM_DIAGNOSTICS_GLOBAL_DATA_QUERY_COUNT, TRANSFORM_DIAGNOSTICS_SOURCE_DATA_QUERY_COUNT,
    TransformDiagnosticsRepository,
    classification::{TransformDiagnosticFilters, request_record_filter_predicate},
    global_summary_sql, source_signals_sql, top_issues_sql,
};

const SCALE_ROWS: i64 = 1_000_000;
const SCALE_SOURCES: i64 = 100;
const WINDOW_START: i64 = 1_788_206_400_000;
const WINDOW_END: i64 = WINDOW_START + 86_400_000;
const GLOBAL_THRESHOLD: Duration = Duration::from_secs(5);
const SOURCE_THRESHOLD: Duration = Duration::from_secs(5);
const RECORD_THRESHOLD: Duration = Duration::from_secs(1);
const RECORD_PAGE_SIZE: i64 = 20;
const SCALE_RECORD_LIST_DATA_QUERY_COUNT: usize = 2;
const POSTGRES_DATABASE: &str = "cyder_r84_transform_diagnostics_test";

const REASON_CODES: [&str; 52] = [
    "SAME_WIRE_PASSTHROUGH",
    "POLICY_OVERRIDE",
    "LOSSLESS_CONVERSION",
    "UNSUPPORTED_TOP_K",
    "UNSUPPORTED_TOOL_DEFINITIONS",
    "UNSUPPORTED_TOOL_ROLE_MESSAGE",
    "UNSUPPORTED_TOOL_CALL_DELTA",
    "UNSUPPORTED_REASONING",
    "UNSUPPORTED_BLOB_DELTA",
    "UNSUPPORTED_STRUCTURED_ERROR",
    "UNSUPPORTED_REFUSAL",
    "UNSUPPORTED_CONTENT",
    "UNSUPPORTED_IMAGE_DETAIL",
    "MEDIA_DETAIL_NOT_PORTABLE",
    "MEDIA_FILENAME_NOT_PORTABLE",
    "MEDIA_DATA_URL_PARAMETERS_NOT_PORTABLE",
    "TEXT_DOCUMENT_MIME_NORMALIZED",
    "STRUCTURED_OUTPUT_METADATA_DROPPED",
    "STRUCTURED_OUTPUT_OUTER_METADATA_NOT_PORTABLE",
    "STRUCTURED_OUTPUT_ENVELOPE_NOT_PORTABLE",
    "GEMINI_PROPERTY_ORDERING_DROPPED",
    "UNSUPPORTED_IMAGE_DELTA",
    "UNKNOWN_SEMANTIC_UNIT",
    "DETERMINISTIC_TEXT_DOWNGRADE",
    "OBSERVATION_PARSE_FAILED",
    "SOURCE_DECODE_FAILED",
    "TARGET_ENCODE_FAILED",
    "TARGET_SERIALIZE_FAILED",
    "INVALID_PROTOCOL_SHAPE",
    "DIAGNOSTIC_OVERFLOW",
    "SYNTHETIC_ENVELOPE",
    "SYNTHETIC_ANTHROPIC_MAX_TOKENS",
    "SYNTHETIC_CORRELATION_ID",
    "SYNTHETIC_INDEX",
    "SYSTEM_INSTRUCTION_MERGED",
    "CONSECUTIVE_ROLE_MERGED",
    "TOOL_STRICTNESS_NOT_PORTABLE",
    "PARALLEL_TOOL_POLICY_NOT_PORTABLE",
    "THOUGHT_SIGNATURE_NOT_PORTABLE",
    "THOUGHT_SIGNATURE_REQUIRED",
    "TOOL_CORRELATION_SEED_REQUIRED",
    "REASONING_EFFORT_CLAMPED_TO_HIGH",
    "NO_SEMANTIC_OUTPUT",
    "UPSTREAM_USAGE_MISSING",
    "UPSTREAM_APPLICATION_FAILED",
    "ILLEGAL_UPSTREAM_TERMINAL",
    "UNKNOWN_INCOMPLETE_REASON",
    "UNKNOWN_STOP_REASON",
    "USAGE_COMPONENT_CONFLICT",
    "USAGE_SNAPSHOT_REGRESSED",
    "USAGE_OVERFLOW",
    "STREAM_EVENT_TYPE_MISMATCH",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScaleBackend {
    Sqlite,
    Postgres,
}

impl ScaleBackend {
    const fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres17.10",
        }
    }
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct SqliteIndexRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    statement: String,
}

#[derive(QueryableByName)]
struct PostgresIndexRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    statement: String,
}

#[derive(QueryableByName)]
struct PostgresConstraintRow {
    #[diesel(sql_type = Text)]
    table_name: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = Text)]
    definition: String,
}

#[derive(QueryableByName)]
struct PostgresTriggerRow {
    #[diesel(sql_type = Text)]
    table_name: String,
    #[diesel(sql_type = Text)]
    name: String,
}

#[derive(QueryableByName)]
struct PostgresPlanRow {
    #[diesel(sql_type = Text)]
    #[diesel(column_name = "QUERY PLAN")]
    detail: String,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "R8.4 million-row SQLite query-plan and performance boundary; run explicitly in release mode"]
async fn r8_4_scale_sqlite() {
    let database = TestDatabase::new_sqlite_default("r84-transform-scale.sqlite").await;
    scale_contract(&database, ScaleBackend::Sqlite).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires destructive CYDER_R84_POSTGRES_URL targeting PostgreSQL 17.10 database cyder_r84_transform_diagnostics_test"]
async fn r8_4_scale_postgres() {
    let database_url = std::env::var("CYDER_R84_POSTGRES_URL")
        .expect("CYDER_R84_POSTGRES_URL must target the dedicated PostgreSQL 17.10 database");
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        "postgres",
    );
    assert_eq!(version, "170010");
    let database = TestDatabase::new_postgres(&database_url).await;
    scale_contract(&database, ScaleBackend::Postgres).await;
    drop(database);
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, POSTGRES_DATABASE, "postgres");
}

async fn scale_contract(database: &TestDatabase, backend: ScaleBackend) {
    assert_eq!(
        database.runtime().operation_deadline(),
        Duration::from_secs(30),
        "scale evidence must retain the production database operation deadline",
    );
    assert_eq!(
        database.runtime().backend(),
        match backend {
            ScaleBackend::Sqlite => DatabaseBackendKind::Sqlite,
            ScaleBackend::Postgres => DatabaseBackendKind::Postgres,
        },
    );

    let fixture_started = Instant::now();
    let suspended_indexes = match backend {
        ScaleBackend::Sqlite => suspend_sqlite_fixture_indexes(database),
        ScaleBackend::Postgres => suspend_postgres_fixture_schema(database),
    };
    database
        .execute_unbounded_fixture_batch(fixture_sql(backend))
        .await;
    if !suspended_indexes.is_empty() {
        let analyze = match backend {
            ScaleBackend::Sqlite => "ANALYZE;",
            ScaleBackend::Postgres => {
                "ANALYZE request_record;
                 ANALYZE request_diagnostic_event;
                 ANALYZE request_diagnostic_transform_segment;
                 ANALYZE request_diagnostic_transform_issue;"
            }
        };
        database
            .execute_unbounded_fixture_batch(format!(
                "{};\n{analyze}",
                suspended_indexes.join(";\n")
            ))
            .await;
    }
    let fixture_elapsed = fixture_started.elapsed();
    verify_fixture(database, backend);

    let version = database_version(database, backend);
    eprintln!(
        "R84_SCALE fixture backend={} database_version={:?} host_arch={} logical_cpus={} total_memory_kib={} rows={} sources={} protocol_pairs=16 segment_rows=790000 issue_rows=140140 fixture_ms={:.3} vm_hwm_kib={}",
        backend.label(),
        version,
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, |value| value.get()),
        total_memory_kib().unwrap_or(0),
        SCALE_ROWS,
        SCALE_SOURCES,
        fixture_elapsed.as_secs_f64() * 1_000.0,
        process_peak_resident_kib().unwrap_or(0),
    );

    let record_filters = scale_record_filters();
    let first_warm = load_record_page(database, record_filters.clone(), None).await;
    assert_record_page(&first_warm, "first warm-up");
    let first_plan_sql = record_plan_sql(&record_filters, None);
    let first_plan = query_plan(database, backend, &first_plan_sql);
    assert_plan_contract(backend, "record_first", &first_plan, true);

    let global_plan = query_plan(
        database,
        backend,
        &global_summary_sql(WINDOW_START, WINDOW_END),
    );
    assert_plan_contract(backend, "global", &global_plan, false);
    let issues_plan = query_plan(database, backend, &top_issues_sql(WINDOW_START, WINDOW_END));
    assert_issue_plan_contract(backend, &issues_plan);
    let source_plan = query_plan(
        database,
        backend,
        &source_signals_sql(WINDOW_START, WINDOW_END),
    );
    assert_plan_contract(backend, "source", &source_plan, false);

    TransformDiagnosticsRepository::global_summary(
        database.runtime().as_ref(),
        WINDOW_START,
        WINDOW_END,
    )
    .await
    .expect("global warm-up should complete");
    let mut global_timings = Vec::with_capacity(5);
    let mut measured_global = None;
    for _ in 0..5 {
        let started = Instant::now();
        let summary = TransformDiagnosticsRepository::global_summary(
            database.runtime().as_ref(),
            WINDOW_START,
            WINDOW_END,
        )
        .await
        .expect("million-row global Transform summary should complete");
        global_timings.push(started.elapsed());
        measured_global = Some(summary);
    }
    let global = measured_global.expect("five global measurements should produce a result");
    assert_global_contract(&global);
    assert_timings("global", &global_timings, GLOBAL_THRESHOLD);

    TransformDiagnosticsRepository::source_signals(
        database.runtime().as_ref(),
        WINDOW_START,
        WINDOW_END,
    )
    .await
    .expect("Source warm-up should complete");
    let mut source_timings = Vec::with_capacity(5);
    let mut measured_sources = None;
    for _ in 0..5 {
        let started = Instant::now();
        let signals = TransformDiagnosticsRepository::source_signals(
            database.runtime().as_ref(),
            WINDOW_START,
            WINDOW_END,
        )
        .await
        .expect("million-row Source Transform signals should complete");
        source_timings.push(started.elapsed());
        measured_sources = Some(signals);
    }
    let sources = measured_sources.expect("five Source measurements should produce a result");
    assert_source_contract(&sources);
    assert_timings("source", &source_timings, SOURCE_THRESHOLD);

    let mut first_timings = Vec::with_capacity(5);
    let mut measured_first = None;
    for _ in 0..5 {
        let started = Instant::now();
        let page = load_record_page(database, record_filters.clone(), None).await;
        first_timings.push(started.elapsed());
        assert_record_page(&page, "first measured page");
        measured_first = Some(page);
    }
    let first = measured_first.expect("five first-page measurements should produce a result");
    assert_timings("record_first", &first_timings, RECORD_THRESHOLD);
    let cursor = first
        .next_cursor
        .clone()
        .expect("selective first page must have a continuation cursor");
    let last_first = first.items.last().expect("first page must not be empty");

    let next_plan_sql = record_plan_sql(
        &record_filters,
        Some((last_first.received_at, last_first.record_id())),
    );
    let next_plan = query_plan(database, backend, &next_plan_sql);
    assert_plan_contract(backend, "record_next", &next_plan, true);

    let next_warm = load_record_page(database, record_filters.clone(), Some(cursor.clone())).await;
    assert_record_page(&next_warm, "next warm-up");
    let mut next_timings = Vec::with_capacity(5);
    let mut measured_next = None;
    for _ in 0..5 {
        let started = Instant::now();
        let page = load_record_page(database, record_filters.clone(), Some(cursor.clone())).await;
        next_timings.push(started.elapsed());
        assert_record_page(&page, "next measured page");
        measured_next = Some(page);
    }
    let next = measured_next.expect("five next-page measurements should produce a result");
    assert_timings("record_next", &next_timings, RECORD_THRESHOLD);
    let first_ids = first
        .items
        .iter()
        .map(|item| item.record_id())
        .collect::<BTreeSet<_>>();
    assert!(
        next.items
            .iter()
            .all(|item| !first_ids.contains(&item.record_id())),
        "keyset pages must not overlap",
    );

    let snapshot = database.runtime().snapshot();
    assert_eq!(snapshot.active, 0);
    assert_eq!(snapshot.operation_deadline_exceeded, 0);
    let storage_bytes = match backend {
        ScaleBackend::Sqlite => sqlite_storage_bytes(database.database_url()),
        ScaleBackend::Postgres => database.postgres_database_size_bytes(),
    };
    eprintln!(
        "R84_SCALE measurements backend={} warmups_per_query=1 samples_per_query=5 global_ms={} global_max_ms={:.3} global_rows=19 global_data_queries={} source_ms={} source_max_ms={:.3} source_rows={} source_data_queries={} record_first_ms={} record_first_max_ms={:.3} record_first_rows={} record_next_ms={} record_next_max_ms={:.3} record_next_rows={} record_data_queries={} storage_bytes={} vm_hwm_kib={} deadline_exceeded={}",
        backend.label(),
        format_timings(&global_timings),
        max_timing(&global_timings).as_secs_f64() * 1_000.0,
        TRANSFORM_DIAGNOSTICS_GLOBAL_DATA_QUERY_COUNT,
        format_timings(&source_timings),
        max_timing(&source_timings).as_secs_f64() * 1_000.0,
        sources.len(),
        TRANSFORM_DIAGNOSTICS_SOURCE_DATA_QUERY_COUNT,
        format_timings(&first_timings),
        max_timing(&first_timings).as_secs_f64() * 1_000.0,
        first.items.len(),
        format_timings(&next_timings),
        max_timing(&next_timings).as_secs_f64() * 1_000.0,
        next.items.len(),
        SCALE_RECORD_LIST_DATA_QUERY_COUNT,
        storage_bytes,
        process_peak_resident_kib().unwrap_or(0),
        snapshot.operation_deadline_exceeded,
    );
}

fn assert_global_contract(summary: &super::TransformDiagnosticsGlobalSummary) {
    assert_eq!(summary.scope_request_count, SCALE_ROWS);
    assert_eq!(summary.classified_request_count, SCALE_ROWS);
    assert_eq!(summary.not_reached_request_count, 0);
    assert_eq!(summary.attention_request_count, 150_000);
    let expected = [
        15_000, 15_000, 40_000, 10_000, 10_000, 60_000, 250_000, 0, 600_000,
    ];
    assert_eq!(summary.outcomes.len(), expected.len());
    for (bucket, (outcome, expected_count)) in summary
        .outcomes
        .iter()
        .zip(TransformDiagnosticOutcome::ALL.into_iter().zip(expected))
    {
        assert_eq!(bucket.outcome, outcome);
        assert_eq!(bucket.request_count, expected_count);
    }
    assert_eq!(summary.top_issues.len(), 10);
    assert!(summary.top_issues[0].affected_request_count > 0);
}

fn assert_source_contract(signals: &[super::TransformSourceDiagnosticsSignal]) {
    assert_eq!(signals.len(), SCALE_SOURCES as usize);
    for (index, signal) in signals.iter().enumerate() {
        assert_eq!(signal.source_id, index as i64 + 1);
        assert_eq!(signal.scope_request_count, 10_000);
        assert_eq!(signal.classified_request_count, 10_000);
        assert_eq!(signal.not_reached_request_count, 0);
        assert_eq!(signal.attention_request_count, 1_500);
        assert_eq!(signal.evidence_incomplete_request_count, 100);
        assert_eq!(
            signal.highest_attention_outcome,
            Some(TransformDiagnosticOutcome::FatalError),
        );
        assert_eq!(signal.highest_attention_request_count, 150);
    }
}

fn assert_record_page(page: &RequestRecordListPage, label: &str) {
    assert_eq!(page.items.len(), RECORD_PAGE_SIZE as usize, "{label}");
    assert!(page.next_cursor.is_some(), "{label} must have another page");
    assert!(
        page.usage_facts.is_empty(),
        "{label} has no UsageFact fixture"
    );
    assert!(
        page.existing_logical_model_ids.is_empty(),
        "{label} has no Logical Model fixture",
    );
    assert!(page.items.windows(2).all(|pair| {
        (pair[0].received_at, pair[0].record_id()) > (pair[1].received_at, pair[1].record_id())
    }));
}

async fn load_record_page(
    database: &TestDatabase,
    filters: RequestRecordListFilters,
    cursor: Option<String>,
) -> RequestRecordListPage {
    RequestRecordRepository::list(
        database.runtime().as_ref(),
        RequestRecordListQuery {
            filters,
            cursor,
            limit: Some(RECORD_PAGE_SIZE),
        },
    )
    .await
    .expect("selective Transform Record page should query")
}

fn scale_record_filters() -> RequestRecordListFilters {
    RequestRecordListFilters {
        source_id: Some(1),
        downstream_protocol: Some(DownstreamProtocol::Responses),
        upstream_protocol: Some(UpstreamProtocol::Gemini),
        received_at_from: Some(WINDOW_START),
        received_at_to: Some(WINDOW_END),
        transform_outcome: Some(TransformDiagnosticOutcome::ControlledLossMinor),
        transform_issue_outcome: Some(TransformIssueOutcome::ControlledLossMinor),
        transform_action: Some(TransformAction::Drop),
        transform_reason_code: Some(TransformReasonCode::UnsupportedContent),
        ..RequestRecordListFilters::default()
    }
}

fn record_plan_sql(filters: &RequestRecordListFilters, cursor: Option<(i64, i64)>) -> String {
    let predicate = request_record_filter_predicate(
        "request_record",
        TransformDiagnosticFilters {
            outcome: filters.transform_outcome,
            segment: filters.transform_segment,
            issue_outcome: filters.transform_issue_outcome,
            action: filters.transform_action,
            reason_code: filters.transform_reason_code,
            failure_origin: filters.transform_failure_origin,
            failure_origin_is_null: filters.transform_failure_origin_is_null,
        },
    )
    .expect("scale Record filters include Transform predicates");
    let cursor = cursor.map_or_else(String::new, |(received_at, record_id)| {
        format!(
            " AND (request_record.received_at < {received_at} OR (request_record.received_at = {received_at} AND request_record.record_id < {record_id}))"
        )
    });
    format!(
        "SELECT request_record.record_id
           FROM request_record
          WHERE request_record.source_id = 1
            AND request_record.downstream_protocol = 'RESPONSES'
            AND request_record.upstream_protocol = 'GEMINI'
            AND request_record.received_at >= {WINDOW_START}
            AND request_record.received_at < {WINDOW_END}
            AND {predicate}{cursor}
          ORDER BY request_record.received_at DESC, request_record.record_id DESC
          LIMIT {}",
        RECORD_PAGE_SIZE + 1,
    )
}

fn verify_fixture(database: &TestDatabase, backend: ScaleBackend) {
    let same_wire_predicate = match backend {
        ScaleBackend::Sqlite => "downstream_protocol = upstream_protocol",
        ScaleBackend::Postgres => "downstream_protocol::text = upstream_protocol::text",
    };
    let cross_wire_predicate = match backend {
        ScaleBackend::Sqlite => "downstream_protocol <> upstream_protocol",
        ScaleBackend::Postgres => "downstream_protocol::text <> upstream_protocol::text",
    };
    if backend == ScaleBackend::Postgres {
        assert_eq!(
            count(
                database,
                backend,
                "SELECT COUNT(*) AS value
                   FROM pg_constraint AS r84_constraint
                   JOIN pg_class AS r84_relation
                     ON r84_relation.oid = r84_constraint.conrelid
                   JOIN pg_namespace AS r84_namespace
                     ON r84_namespace.oid = r84_relation.relnamespace
                  WHERE r84_namespace.nspname = 'public'
                    AND r84_constraint.contype = 'f'
                    AND r84_constraint.convalidated
                    AND r84_relation.relname IN (
                        'request_diagnostic_event',
                        'request_diagnostic_transform_segment',
                        'request_diagnostic_transform_issue'
                    )",
            ),
            3,
            "all suspended PostgreSQL foreign keys must be restored and validated",
        );
        assert_eq!(
            count(
                database,
                backend,
                "SELECT COUNT(*) AS value
                   FROM pg_constraint AS r84_constraint
                   JOIN pg_class AS r84_relation
                     ON r84_relation.oid = r84_constraint.conrelid
                   LEFT JOIN pg_class AS r84_referenced_relation
                     ON r84_referenced_relation.oid = r84_constraint.confrelid
                   JOIN pg_namespace AS r84_namespace
                     ON r84_namespace.oid = r84_relation.relnamespace
                  WHERE r84_namespace.nspname = 'public'
                    AND r84_constraint.contype IN ('f', 'c')
                    AND NOT r84_constraint.convalidated
                    AND (
                        r84_relation.relname IN (
                            'request_record',
                            'request_diagnostic_event',
                            'request_diagnostic_transform_segment',
                            'request_diagnostic_transform_issue'
                        )
                        OR r84_referenced_relation.relname IN (
                            'request_record',
                            'request_diagnostic_event',
                            'request_diagnostic_transform_segment',
                            'request_diagnostic_transform_issue'
                        )
                    )",
            ),
            0,
            "all suspended PostgreSQL foreign-key and check constraints must be validated",
        );
        assert!(
            count(
                database,
                backend,
                "SELECT COUNT(*) AS value
                   FROM pg_constraint AS r84_constraint
                   JOIN pg_class AS r84_relation
                     ON r84_relation.oid = r84_constraint.conrelid
                   JOIN pg_namespace AS r84_namespace
                     ON r84_namespace.oid = r84_relation.relnamespace
                  WHERE r84_namespace.nspname = 'public'
                    AND r84_constraint.contype = 'c'
                    AND r84_constraint.convalidated
                    AND r84_relation.relname IN (
                        'request_record',
                        'request_diagnostic_event',
                        'request_diagnostic_transform_segment',
                        'request_diagnostic_transform_issue'
                    )",
            ) > 0,
            "the scale tables must retain validated PostgreSQL check constraints",
        );
        assert_eq!(
            count(
                database,
                backend,
                "SELECT COUNT(*) AS value
                   FROM pg_constraint AS r84_constraint
                   JOIN pg_class AS r84_relation
                     ON r84_relation.oid = r84_constraint.conrelid
                   JOIN pg_namespace AS r84_namespace
                     ON r84_namespace.oid = r84_relation.relnamespace
                  WHERE r84_namespace.nspname = 'public'
                    AND r84_constraint.contype = 'p'
                    AND r84_relation.relname IN (
                        'request_record',
                        'request_diagnostic_event',
                        'request_diagnostic_transform_segment',
                        'request_diagnostic_transform_issue'
                    )",
            ),
            4,
            "all suspended PostgreSQL primary keys must be restored",
        );
        assert_eq!(
            count(
                database,
                backend,
                "SELECT COUNT(*) AS value
                   FROM pg_indexes
                  WHERE schemaname = 'public'
                    AND indexname IN (
                        'uq_request_record_request_id_record_id',
                        'idx_req_diag_event_record_kind'
                    )",
            ),
            2,
            "the identity and R8.4 query indexes must be restored",
        );
        assert_eq!(
            count(
                database,
                backend,
                "SELECT COUNT(*) AS value
                   FROM pg_trigger AS r84_trigger
                   JOIN pg_class AS r84_relation
                     ON r84_relation.oid = r84_trigger.tgrelid
                   JOIN pg_namespace AS r84_namespace
                     ON r84_namespace.oid = r84_relation.relnamespace
                  WHERE r84_namespace.nspname = 'public'
                    AND NOT r84_trigger.tgisinternal
                    AND r84_trigger.tgenabled <> 'O'
                    AND r84_relation.relname IN (
                        'request_record',
                        'request_diagnostic_event',
                        'request_diagnostic_transform_segment',
                        'request_diagnostic_transform_issue'
                    )",
            ),
            0,
            "all suspended PostgreSQL user triggers must be enabled",
        );
    }
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM request_record"
        ),
        SCALE_ROWS
    );
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(DISTINCT source_id) AS value FROM request_record",
        ),
        SCALE_SOURCES,
    );
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM (SELECT downstream_protocol, upstream_protocol FROM request_record GROUP BY downstream_protocol, upstream_protocol) AS pairs",
        ),
        16,
    );
    assert_eq!(
        count(
            database,
            backend,
            &format!("SELECT COUNT(*) AS value FROM request_record WHERE {same_wire_predicate}"),
        ),
        600_000,
    );
    assert_eq!(
        count(
            database,
            backend,
            &format!("SELECT COUNT(*) AS value FROM request_record WHERE {cross_wire_predicate}"),
        ),
        400_000,
    );
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM request_diagnostic_transform_segment",
        ),
        790_000,
    );
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM request_diagnostic_transform_issue",
        ),
        140_140,
    );
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(DISTINCT reason_code) AS value FROM request_diagnostic_transform_issue",
        ),
        REASON_CODES.len() as i64,
    );
    assert!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM request_diagnostic_transform_issue WHERE reason_code = 'UNSUPPORTED_CONTENT'",
        ) > 100_000,
        "the deterministic fixture must retain a high-frequency reason hotspot",
    );
    assert!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM request_diagnostic_transform_issue WHERE failure_origin IS NULL",
        ) > 0,
        "nullable failure-origin groups must be present",
    );
    assert_eq!(
        count(
            database,
            backend,
            "SELECT COUNT(*) AS value FROM (SELECT request_record_id FROM request_diagnostic_event WHERE kind = 'TRANSFORM_ISSUE_GROUPED' GROUP BY request_record_id HAVING COUNT(*) > 1) AS multi_issue",
        ),
        140,
    );
    assert_eq!(
        count(
            database,
            backend,
            &format!(
                "SELECT COUNT(*) AS value FROM request_record WHERE received_at >= {WINDOW_START} AND received_at < {WINDOW_END}"
            ),
        ),
        SCALE_ROWS,
    );
}

fn count(database: &TestDatabase, backend: ScaleBackend, sql: &str) -> i64 {
    match backend {
        ScaleBackend::Sqlite => {
            let mut connection = SqliteConnection::establish(database.database_url())
                .expect("SQLite fixture assertion connection should establish");
            diesel::sql_query(sql)
                .get_result::<CountRow>(&mut connection)
                .expect("SQLite fixture assertion should query")
                .value
        }
        ScaleBackend::Postgres => {
            let mut connection = PgConnection::establish(database.database_url())
                .expect("PostgreSQL fixture assertion connection should establish");
            diesel::sql_query(sql)
                .get_result::<CountRow>(&mut connection)
                .expect("PostgreSQL fixture assertion should query")
                .value
        }
    }
}

fn database_version(database: &TestDatabase, backend: ScaleBackend) -> String {
    let sql = match backend {
        ScaleBackend::Sqlite => "SELECT sqlite_version() AS value",
        ScaleBackend::Postgres => "SELECT version() AS value",
    };
    match backend {
        ScaleBackend::Sqlite => {
            let mut connection = SqliteConnection::establish(database.database_url())
                .expect("SQLite version connection should establish");
            diesel::sql_query(sql)
                .get_result::<TextRow>(&mut connection)
                .expect("SQLite version should query")
                .value
        }
        ScaleBackend::Postgres => {
            let mut connection = PgConnection::establish(database.database_url())
                .expect("PostgreSQL version connection should establish");
            diesel::sql_query(sql)
                .get_result::<TextRow>(&mut connection)
                .expect("PostgreSQL version should query")
                .value
        }
    }
}

fn query_plan(database: &TestDatabase, backend: ScaleBackend, query: &str) -> Vec<String> {
    let plan = match backend {
        ScaleBackend::Sqlite => database.sqlite_query_plan(query),
        ScaleBackend::Postgres => {
            let mut connection = PgConnection::establish(database.database_url())
                .expect("PostgreSQL EXPLAIN ANALYZE connection should establish");
            diesel::sql_query(format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT TEXT) {query}"))
                .load::<PostgresPlanRow>(&mut connection)
                .expect("PostgreSQL EXPLAIN ANALYZE should query")
                .into_iter()
                .map(|row| row.detail)
                .collect()
        }
    };
    eprintln!(
        "R84_SCALE plan backend={} lines={} plan={}",
        backend.label(),
        plan.len(),
        plan.join(" | "),
    );
    plan
}

fn assert_plan_contract(
    backend: ScaleBackend,
    label: &str,
    plan: &[String],
    selective_record: bool,
) {
    let joined = plan.join(" ");
    assert!(joined.contains("request_record"), "{label} plan: {joined}");
    assert!(
        joined.contains("idx_req_diag_event_record_kind"),
        "{label} must use the bounded record/kind diagnostic index: {joined}",
    );
    if selective_record {
        assert!(
            joined.contains("idx_request_record_source_time")
                || joined.contains("idx_req_record_protocol_pair_time"),
            "{label} must use a selective Source/protocol time index: {joined}",
        );
    }
    if backend == ScaleBackend::Postgres {
        assert!(
            joined.contains("Buffers:"),
            "{label} must record buffers: {joined}"
        );
        assert!(
            !joined.contains("Seq Scan on request_diagnostic_event"),
            "{label} must not repeatedly full-scan diagnostic events: {joined}",
        );
    }
}

fn assert_issue_plan_contract(backend: ScaleBackend, plan: &[String]) {
    let joined = plan.join(" ");
    assert!(joined.contains("request_record") || joined.contains("r84_record"));
    assert!(joined.contains("request_diagnostic_transform_issue") || joined.contains("r84_issue"));
    if backend == ScaleBackend::Postgres {
        assert!(joined.contains("Buffers:"));
    }
}

fn assert_timings(label: &str, timings: &[Duration], threshold: Duration) {
    assert_eq!(timings.len(), 5);
    let maximum = max_timing(timings);
    assert!(
        maximum <= threshold,
        "{label} maximum {:.3} ms exceeds {:.3} ms; raw={}",
        maximum.as_secs_f64() * 1_000.0,
        threshold.as_secs_f64() * 1_000.0,
        format_timings(timings),
    );
}

fn max_timing(timings: &[Duration]) -> Duration {
    timings.iter().copied().max().unwrap_or_default()
}

fn format_timings(timings: &[Duration]) -> String {
    format!(
        "[{}]",
        timings
            .iter()
            .map(|elapsed| format!("{:.3}", elapsed.as_secs_f64() * 1_000.0))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn total_memory_kib() -> Option<u64> {
    fs::read_to_string("/proc/meminfo")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn sqlite_storage_bytes(database_path: &str) -> u64 {
    [
        database_path.to_string(),
        format!("{database_path}-wal"),
        format!("{database_path}-shm"),
    ]
    .into_iter()
    .map(|path| fs::metadata(Path::new(&path)).map_or(0, |metadata| metadata.len()))
    .sum()
}

fn fixture_sql(backend: ScaleBackend) -> String {
    let reason_case = reason_code_case();
    let common = fixture_common_sql(backend, &reason_case);
    match backend {
        ScaleBackend::Sqlite => format!(
            "PRAGMA synchronous = OFF;
             PRAGMA temp_store = MEMORY;
             BEGIN IMMEDIATE;
             CREATE TEMP TABLE r84_scale_number (n INTEGER PRIMARY KEY);
             WITH digits(d) AS (VALUES (0),(1),(2),(3),(4),(5),(6),(7),(8),(9))
             INSERT INTO r84_scale_number(n)
             SELECT a.d + 10*b.d + 100*c.d + 1000*d.d + 10000*e.d + 100000*f.d + 1
               FROM digits a CROSS JOIN digits b CROSS JOIN digits c
               CROSS JOIN digits d CROSS JOIN digits e CROSS JOIN digits f;
             {common}
             COMMIT;"
        ),
        ScaleBackend::Postgres => format!(
            "BEGIN;
             SET LOCAL synchronous_commit = off;
             CREATE TEMP TABLE r84_scale_number ON COMMIT DROP AS
             SELECT generate_series(1, {SCALE_ROWS}::bigint) AS n;
             {common}
             COMMIT;"
        ),
    }
}

fn suspend_sqlite_fixture_indexes(database: &TestDatabase) -> Vec<String> {
    let mut connection = SqliteConnection::establish(database.database_url())
        .expect("SQLite scale index connection should establish");
    let indexes = diesel::sql_query(
        "SELECT name, sql AS statement
           FROM sqlite_master
          WHERE type = 'index'
            AND sql IS NOT NULL
            AND upper(trim(sql)) NOT LIKE 'CREATE UNIQUE INDEX%'
            AND tbl_name IN (
                'request_record',
                'request_diagnostic_event',
                'request_diagnostic_transform_segment',
                'request_diagnostic_transform_issue'
            )
          ORDER BY name ASC",
    )
    .load::<SqliteIndexRow>(&mut connection)
    .expect("SQLite production index definitions should load");
    assert!(
        indexes
            .iter()
            .any(|index| index.name == "idx_req_diag_event_record_kind"),
        "R8.4 diagnostic index must be present before fixture loading",
    );
    assert!(
        indexes.iter().all(|index| index
            .name
            .bytes()
            .all(|byte| { byte.is_ascii_alphanumeric() || byte == b'_' })),
        "SQLite scale index names must be safe identifiers",
    );
    let drop_sql = indexes
        .iter()
        .map(|index| format!("DROP INDEX {}", index.name))
        .collect::<Vec<_>>()
        .join(";\n");
    connection
        .batch_execute(&drop_sql)
        .expect("SQLite scale indexes should suspend for bulk fixture loading");
    indexes.into_iter().map(|index| index.statement).collect()
}

fn suspend_postgres_fixture_schema(database: &TestDatabase) -> Vec<String> {
    let mut connection = PgConnection::establish(database.database_url())
        .expect("PostgreSQL scale index connection should establish");
    let triggers = diesel::sql_query(
        "SELECT r84_relation.relname::text AS table_name,
                r84_trigger.tgname::text AS name
           FROM pg_trigger AS r84_trigger
           JOIN pg_class AS r84_relation
             ON r84_relation.oid = r84_trigger.tgrelid
           JOIN pg_namespace AS r84_namespace
             ON r84_namespace.oid = r84_relation.relnamespace
          WHERE r84_namespace.nspname = 'public'
            AND NOT r84_trigger.tgisinternal
            AND r84_relation.relname IN (
                'request_record',
                'request_diagnostic_event',
                'request_diagnostic_transform_segment',
                'request_diagnostic_transform_issue'
            )
          ORDER BY r84_relation.relname ASC, r84_trigger.tgname ASC",
    )
    .load::<PostgresTriggerRow>(&mut connection)
    .expect("PostgreSQL production trigger definitions should load");
    for expected in [
        "validate_request_diagnostic_transform_segment_kind",
        "validate_request_diagnostic_transform_issue_kind",
        "validate_request_diagnostic_transform_issue_unique",
    ] {
        assert!(
            triggers.iter().any(|trigger| trigger.name == expected),
            "the deterministic fixture must retain trigger {expected}",
        );
    }
    assert!(
        triggers.iter().all(|trigger| {
            safe_postgres_identifier(&trigger.table_name) && safe_postgres_identifier(&trigger.name)
        }),
        "PostgreSQL scale trigger names must be safe identifiers",
    );
    let foreign_keys = diesel::sql_query(
        "SELECT r84_relation.relname::text AS table_name,
                r84_constraint.conname::text AS name,
                r84_constraint.contype::text AS kind,
                pg_get_constraintdef(r84_constraint.oid, true)::text AS definition
           FROM pg_constraint AS r84_constraint
           JOIN pg_class AS r84_relation
             ON r84_relation.oid = r84_constraint.conrelid
           JOIN pg_class AS r84_referenced_relation
             ON r84_referenced_relation.oid = r84_constraint.confrelid
           JOIN pg_namespace AS r84_namespace
             ON r84_namespace.oid = r84_relation.relnamespace
          WHERE r84_namespace.nspname = 'public'
            AND r84_constraint.contype = 'f'
            AND (
                r84_relation.relname IN (
                    'request_record',
                    'request_diagnostic_event',
                    'request_diagnostic_transform_segment',
                    'request_diagnostic_transform_issue'
                )
                OR r84_referenced_relation.relname IN (
                    'request_record',
                    'request_diagnostic_event',
                    'request_diagnostic_transform_segment',
                    'request_diagnostic_transform_issue'
                )
            )
          ORDER BY r84_relation.relname ASC, r84_constraint.conname ASC",
    )
    .load::<PostgresConstraintRow>(&mut connection)
    .expect("PostgreSQL dependent foreign-key definitions should load");
    assert_eq!(
        foreign_keys
            .iter()
            .filter(|constraint| {
                matches!(
                    constraint.table_name.as_str(),
                    "request_diagnostic_event"
                        | "request_diagnostic_transform_segment"
                        | "request_diagnostic_transform_issue"
                )
            })
            .count(),
        3,
        "the R8.4 scale tables must retain their three parent foreign keys",
    );
    assert!(
        foreign_keys.iter().all(|constraint| {
            safe_postgres_identifier(&constraint.table_name)
                && safe_postgres_identifier(&constraint.name)
                && constraint.kind == "f"
                && constraint.definition.starts_with("FOREIGN KEY")
        }),
        "PostgreSQL dependent foreign-key definitions must be safe and complete",
    );
    let table_constraints = diesel::sql_query(
        "SELECT r84_relation.relname::text AS table_name,
                r84_constraint.conname::text AS name,
                r84_constraint.contype::text AS kind,
                pg_get_constraintdef(r84_constraint.oid, true)::text AS definition
           FROM pg_constraint AS r84_constraint
           JOIN pg_class AS r84_relation
             ON r84_relation.oid = r84_constraint.conrelid
           JOIN pg_namespace AS r84_namespace
             ON r84_namespace.oid = r84_relation.relnamespace
          WHERE r84_namespace.nspname = 'public'
            AND r84_constraint.contype IN ('p', 'u', 'c')
            AND r84_relation.relname IN (
                'request_record',
                'request_diagnostic_event',
                'request_diagnostic_transform_segment',
                'request_diagnostic_transform_issue'
            )
          ORDER BY r84_relation.relname ASC, r84_constraint.conname ASC",
    )
    .load::<PostgresConstraintRow>(&mut connection)
    .expect("PostgreSQL production key and check definitions should load");
    assert_eq!(
        table_constraints
            .iter()
            .filter(|constraint| constraint.kind == "p")
            .count(),
        4,
        "the four scale tables must retain their primary keys",
    );
    assert!(
        table_constraints
            .iter()
            .any(|constraint| constraint.kind == "u"),
        "the scale tables must retain their unique constraints",
    );
    assert!(
        table_constraints
            .iter()
            .any(|constraint| constraint.kind == "c"),
        "the scale tables must retain their PostgreSQL check constraints",
    );
    assert!(
        table_constraints.iter().all(|constraint| {
            safe_postgres_identifier(&constraint.table_name)
                && safe_postgres_identifier(&constraint.name)
                && match constraint.kind.as_str() {
                    "p" => constraint.definition.starts_with("PRIMARY KEY"),
                    "u" => constraint.definition.starts_with("UNIQUE"),
                    "c" => constraint.definition.starts_with("CHECK"),
                    _ => false,
                }
        }),
        "PostgreSQL scale key and check definitions must be safe and complete",
    );
    let indexes = diesel::sql_query(
        "SELECT r84_index.relname::text AS name,
                pg_get_indexdef(r84_index.oid)::text AS statement
           FROM pg_class AS r84_relation
           JOIN pg_namespace AS r84_namespace
             ON r84_namespace.oid = r84_relation.relnamespace
           JOIN pg_index AS r84_index_metadata
             ON r84_index_metadata.indrelid = r84_relation.oid
           JOIN pg_class AS r84_index
             ON r84_index.oid = r84_index_metadata.indexrelid
          WHERE r84_namespace.nspname = 'public'
            AND r84_relation.relname IN (
                'request_record',
                'request_diagnostic_event',
                'request_diagnostic_transform_segment',
                'request_diagnostic_transform_issue'
            )
            AND NOT EXISTS (
                SELECT 1
                  FROM pg_constraint AS r84_index_constraint
                 WHERE r84_index_constraint.conindid = r84_index.oid
                   AND r84_index_constraint.contype IN ('p', 'u', 'x')
            )
          ORDER BY r84_index.relname ASC",
    )
    .load::<PostgresIndexRow>(&mut connection)
    .expect("PostgreSQL independent production index definitions should load");
    assert!(
        indexes
            .iter()
            .any(|index| index.name == "idx_req_diag_event_record_kind"),
        "R8.4 diagnostic index must be present before fixture loading",
    );
    assert!(
        indexes
            .iter()
            .any(|index| index.name == "uq_request_record_request_id_record_id"),
        "the independent request identity index must be present before fixture loading",
    );
    assert!(
        indexes
            .iter()
            .all(|index| safe_postgres_identifier(&index.name)),
        "PostgreSQL scale index names must be safe identifiers",
    );
    let foreign_keys_by_table = group_postgres_constraints(foreign_keys);
    let table_constraints_by_table = group_postgres_constraints(table_constraints);
    let disable_triggers = triggers.iter().map(|trigger| {
        format!(
            "ALTER TABLE public.{} DISABLE TRIGGER {}",
            trigger.table_name, trigger.name
        )
    });
    let drop_foreign_keys = drop_postgres_constraints(&foreign_keys_by_table);
    let drop_table_constraints = drop_postgres_constraints(&table_constraints_by_table);
    let drop_indexes = indexes
        .iter()
        .map(|index| format!("DROP INDEX public.{}", index.name))
        .collect::<Vec<_>>();
    let drop_sql = disable_triggers
        .chain(drop_foreign_keys)
        .into_iter()
        .chain(drop_table_constraints)
        .chain(drop_indexes)
        .collect::<Vec<_>>()
        .join(";\n");
    connection
        .batch_execute(&drop_sql)
        .expect("PostgreSQL scale indexes and constraints should suspend for bulk loading");
    let mut restore = restore_postgres_constraints(table_constraints_by_table);
    restore.extend(indexes.into_iter().map(|index| index.statement));
    restore.extend(restore_postgres_constraints(foreign_keys_by_table));
    restore.extend(triggers.into_iter().map(|trigger| {
        format!(
            "ALTER TABLE public.{} ENABLE TRIGGER {}",
            trigger.table_name, trigger.name
        )
    }));
    restore
}

fn safe_postgres_identifier(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn group_postgres_constraints(
    constraints: Vec<PostgresConstraintRow>,
) -> BTreeMap<String, Vec<PostgresConstraintRow>> {
    constraints.into_iter().fold(
        BTreeMap::<String, Vec<PostgresConstraintRow>>::new(),
        |mut grouped, constraint| {
            grouped
                .entry(constraint.table_name.clone())
                .or_default()
                .push(constraint);
            grouped
        },
    )
}

fn drop_postgres_constraints(
    constraints_by_table: &BTreeMap<String, Vec<PostgresConstraintRow>>,
) -> Vec<String> {
    constraints_by_table
        .iter()
        .map(|(table_name, constraints)| {
            format!(
                "ALTER TABLE public.{table_name} {}",
                constraints
                    .iter()
                    .map(|constraint| format!("DROP CONSTRAINT {}", constraint.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect()
}

fn restore_postgres_constraints(
    constraints_by_table: BTreeMap<String, Vec<PostgresConstraintRow>>,
) -> Vec<String> {
    constraints_by_table
        .into_iter()
        .map(|(table_name, constraints)| {
            format!(
                "ALTER TABLE public.{table_name} {}",
                constraints
                    .into_iter()
                    .map(|constraint| format!(
                        "ADD CONSTRAINT {} {}",
                        constraint.name, constraint.definition
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect()
}

fn fixture_common_sql(backend: ScaleBackend, reason_case: &str) -> String {
    let request_id = match backend {
        ScaleBackend::Sqlite => "printf('84d40000-0000-4000-8000-%012x', n)",
        ScaleBackend::Postgres => "'84d40000-0000-4000-8000-' || lpad(to_hex(n), 12, '0')",
    };
    let last4 = match backend {
        ScaleBackend::Sqlite => "printf('%04d', n % 10000)",
        ScaleBackend::Postgres => "lpad((n % 10000)::text, 4, '0')",
    };
    let downstream = fixture_enum_expression(
        backend,
        downstream_protocol_case(),
        "downstream_protocol_enum",
    );
    let upstream =
        fixture_enum_expression(backend, upstream_protocol_case(), "upstream_protocol_enum");
    let stream_mode = fixture_enum_expression(
        backend,
        "CASE WHEN n % 2 = 0 THEN 'NON_STREAMING' ELSE 'STREAMING' END",
        "request_stream_mode_enum",
    );
    let visibility = fixture_enum_expression(
        backend,
        "CASE WHEN n % 2 = 0 THEN 'headers_committed' ELSE 'body_started' END",
        "response_visibility_enum",
    );
    let actual_response_mode = fixture_enum_expression(
        backend,
        "CASE WHEN n % 2 = 0 THEN 'NON_STREAMING' ELSE 'STREAMING' END",
        "actual_response_mode_enum",
    );
    let outcome = outcome_case();
    let action = action_case();
    let failure_origin = failure_origin_case();
    format!(
        "INSERT INTO request_record (
             record_id, request_id, api_key_id, api_key_name, api_key_prefix,
             api_key_last4, operation, downstream_protocol, stream_mode,
             downstream_method, provider_id, provider_key, provider_name,
             model_id, model_name, real_model_name, model_kind,
             source_id, source_profile_type, upstream_protocol, source_selection_reason,
             upstream_method, upstream_http_status, upstream_outcome,
             status, terminal_stage, visibility, received_at, completed_at,
             total_duration_ms, upstream_request_sent_after_ms,
             downstream_http_status, actual_response_mode
         )
         SELECT n, {request_id}, 1, 'scale-key', 'cyde', {last4},
             'GENERATION', {downstream}, {stream_mode},
             'POST', 1, 'scale-provider', 'Scale Provider',
             1, 'scale-model', 'scale-real-model', 'CHAT',
             1 + ((n - 1) % {SCALE_SOURCES}), 'OPENAI_COMPATIBLE', {upstream},
             'protocol_match', 'POST', 200, 'SUCCEEDED', 'SUCCESS',
             'downstream_send',
             {visibility},
             {WINDOW_START} + (((n - 1) * 86400000) / {SCALE_ROWS}),
             {WINDOW_START} + (((n - 1) * 86400000) / {SCALE_ROWS}) + 10,
             10, 1, 200,
             {actual_response_mode}
           FROM r84_scale_number;

         CREATE TEMP TABLE r84_scale_segment_fact AS
         SELECT n, n * 4 AS event_id, 1 AS sequence, 'REQUEST' AS segment,
                {outcome} AS outcome
           FROM r84_scale_number
          WHERE n > 600000
         UNION ALL
         SELECT n, n * 4 + 1 AS event_id, 2 AS sequence,
                CASE WHEN n % 2 = 0 THEN 'NON_STREAM_RESPONSE' ELSE 'STREAM_RESPONSE' END,
                {outcome}
           FROM r84_scale_number
          WHERE n > 600000 AND n <= 990000;

         INSERT INTO request_diagnostic_event (
             event_id, request_id, request_record_id, sequence, scope, stage,
             kind, event_schema_version, occurred_after_ms, summary,
             summary_truncated, summary_original_bytes
         )
         SELECT event_id, {request_id}, n, sequence, 'TRANSFORM', 'transform',
                'TRANSFORM_SEGMENT_SUMMARIZED', 3, sequence, 'segment', FALSE, 7
           FROM r84_scale_segment_fact;

         INSERT INTO request_diagnostic_transform_segment (
             event_id, segment, total_fact_count, internal_retained_count,
             internal_dropped_count, issue_group_retained_count,
             omitted_fatal_issue_fact_count, omitted_reject_issue_fact_count,
             omitted_major_loss_issue_fact_count,
             omitted_observation_degraded_issue_fact_count,
             omitted_minor_loss_issue_fact_count, passthrough_count, lossless_count,
             controlled_loss_minor_count, controlled_loss_major_count,
             explicit_reject_count, fatal_error_count, observation_degraded_count,
             highest_outcome
         )
         SELECT event_id, segment, 1, 1, 0,
                CASE WHEN outcome = 'LOSSLESS' THEN 0 ELSE 1 END,
                0, 0, 0, 0, 0,
                0,
                CASE WHEN outcome = 'LOSSLESS' THEN 1 ELSE 0 END,
                CASE WHEN outcome = 'CONTROLLED_LOSS_MINOR' THEN 1 ELSE 0 END,
                CASE WHEN outcome = 'CONTROLLED_LOSS_MAJOR' THEN 1 ELSE 0 END,
                CASE WHEN outcome = 'EXPLICIT_REJECT' THEN 1 ELSE 0 END,
                CASE WHEN outcome = 'FATAL_ERROR' THEN 1 ELSE 0 END,
                CASE WHEN outcome = 'OBSERVATION_DEGRADED' THEN 1 ELSE 0 END,
                outcome
           FROM r84_scale_segment_fact;

         CREATE TEMP TABLE r84_scale_issue_fact AS
         SELECT n, n * 4 + 2 AS event_id, 3 AS sequence,
                CASE WHEN n % 2 = 0 THEN 'NON_STREAM_RESPONSE' ELSE 'STREAM_RESPONSE' END AS segment,
                {outcome} AS outcome, {action} AS action,
                {reason_case} AS reason_code,
                1 + (n % 3) AS occurrence_count,
                {failure_origin} AS failure_origin
           FROM r84_scale_number
          WHERE n > 850000 AND n <= 990000
         UNION ALL
         SELECT n, n * 4 + 3, 4, 'REQUEST', {outcome}, {action},
                'POLICY_OVERRIDE', 2, NULL
           FROM r84_scale_number
          WHERE n > 850000 AND n <= 990000 AND (n - 850001) % 1000 = 0;

         INSERT INTO request_diagnostic_event (
             event_id, request_id, request_record_id, sequence, scope, stage,
             kind, event_schema_version, occurred_after_ms, summary,
             summary_truncated, summary_original_bytes
         )
         SELECT event_id, {request_id}, n, sequence, 'TRANSFORM', 'transform',
                'TRANSFORM_ISSUE_GROUPED', 3, sequence, 'issue', FALSE, 5
           FROM r84_scale_issue_fact;

         INSERT INTO request_diagnostic_transform_issue (
             event_id, segment, phase, semantic_unit, outcome, action,
             reason_code, occurrence_count, first_internal_sequence, failure_origin
         )
         SELECT event_id, segment,
                CASE WHEN segment = 'REQUEST' THEN 'REQUEST_ENCODE'
                     WHEN segment = 'STREAM_RESPONSE' THEN 'STREAM_ENCODE'
                     ELSE 'RESPONSE_ENCODE' END,
                CASE WHEN segment = 'REQUEST' THEN 'REQUEST_ENVELOPE' ELSE 'TEXT' END,
                outcome, action, reason_code, occurrence_count, 0, failure_origin
           FROM r84_scale_issue_fact;"
    )
}

fn fixture_enum_expression(backend: ScaleBackend, expression: &str, postgres_type: &str) -> String {
    match backend {
        ScaleBackend::Sqlite => expression.to_string(),
        ScaleBackend::Postgres => format!("({expression})::{postgres_type}"),
    }
}

fn downstream_protocol_case() -> &'static str {
    "CASE
       WHEN n <= 600000 THEN CASE (n - 1) % 4
         WHEN 0 THEN 'OPENAI' WHEN 1 THEN 'RESPONSES'
         WHEN 2 THEN 'ANTHROPIC' ELSE 'GEMINI' END
       ELSE CASE (((n - 1) / 100) % 12)
         WHEN 0 THEN 'OPENAI' WHEN 1 THEN 'OPENAI' WHEN 2 THEN 'OPENAI'
         WHEN 3 THEN 'RESPONSES' WHEN 4 THEN 'RESPONSES' WHEN 5 THEN 'RESPONSES'
         WHEN 6 THEN 'ANTHROPIC' WHEN 7 THEN 'ANTHROPIC' WHEN 8 THEN 'ANTHROPIC'
         ELSE 'GEMINI' END
     END"
}

fn upstream_protocol_case() -> &'static str {
    "CASE
       WHEN n <= 600000 THEN CASE (n - 1) % 4
         WHEN 0 THEN 'OPENAI' WHEN 1 THEN 'RESPONSES'
         WHEN 2 THEN 'ANTHROPIC' ELSE 'GEMINI' END
       ELSE CASE (((n - 1) / 100) % 12)
         WHEN 0 THEN 'RESPONSES' WHEN 1 THEN 'ANTHROPIC' WHEN 2 THEN 'GEMINI'
         WHEN 3 THEN 'ANTHROPIC' WHEN 4 THEN 'GEMINI' WHEN 5 THEN 'OPENAI'
         WHEN 6 THEN 'GEMINI' WHEN 7 THEN 'OPENAI' WHEN 8 THEN 'RESPONSES'
         WHEN 9 THEN 'OPENAI' WHEN 10 THEN 'RESPONSES' ELSE 'ANTHROPIC' END
     END"
}

fn outcome_case() -> &'static str {
    "CASE
       WHEN n <= 850000 THEN 'LOSSLESS'
       WHEN n <= 910000 THEN 'CONTROLLED_LOSS_MINOR'
       WHEN n <= 950000 THEN 'CONTROLLED_LOSS_MAJOR'
       WHEN n <= 965000 THEN 'EXPLICIT_REJECT'
       WHEN n <= 980000 THEN 'FATAL_ERROR'
       WHEN n <= 990000 THEN 'OBSERVATION_DEGRADED'
       ELSE 'LOSSLESS'
     END"
}

fn action_case() -> &'static str {
    "CASE
       WHEN n <= 910000 THEN 'DROP'
       WHEN n <= 950000 THEN 'SYNTHESIZE'
       WHEN n <= 965000 THEN 'REJECT'
       WHEN n <= 980000 THEN 'TERMINATE'
       ELSE 'SEND'
     END"
}

fn failure_origin_case() -> &'static str {
    "CASE
       WHEN n > 950000 AND n <= 965000 THEN CASE n % 3
         WHEN 0 THEN 'DOWNSTREAM_INPUT' WHEN 1 THEN 'TARGET_CAPABILITY' ELSE NULL END
       WHEN n > 965000 AND n <= 980000 THEN CASE n % 4
         WHEN 0 THEN 'UPSTREAM_PAYLOAD' WHEN 1 THEN 'TARGET_ENCODING'
         WHEN 2 THEN 'INTERNAL_INVARIANT' ELSE NULL END
       ELSE NULL
     END"
}

fn reason_code_case() -> String {
    let long_tail = REASON_CODES
        .iter()
        .enumerate()
        .map(|(index, reason)| format!("WHEN {index} THEN '{reason}'"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "CASE WHEN n % 5 <> 0 THEN 'UNSUPPORTED_CONTENT' ELSE CASE ((n / 5) % {}) {long_tail} END END",
        REASON_CODES.len(),
    )
}
