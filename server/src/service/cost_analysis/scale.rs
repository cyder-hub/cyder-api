use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use {
    crate::config::CostAnalysisConfig,
    cyder_database::TestDatabase,
    cyder_domain::cost::{
        analysis::{CostAnalysisFilter, CostAnalysisTimeRange},
        rate_card::CurrencyCode,
    },
};

use super::{
    CostAnalysisError, CostAnalysisExportPreviewRequest, CostAnalysisExportRequest,
    CostAnalysisFacetsRequest, CostAnalysisInterval, CostAnalysisQueryRequest,
    CostAnalysisScopeRequest, CostAnalysisService, CostAnalysisTimezone, MAX_EXPORT_ROWS,
};

const SCALE_ROWS: u64 = 1_000_000;
const BASE_TIME_MS: i64 = 1_700_000_000_000;

#[derive(Clone, Copy, Debug)]
enum ScaleBackend {
    Sqlite,
    Postgres,
}

impl ScaleBackend {
    const fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres17",
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "R7.5 million-row SQLite performance boundary; run explicitly for release evidence"]
async fn sqlite_million_projection_query_and_export_contract() {
    let database = TestDatabase::new_sqlite_default("r75-scale.sqlite").await;
    scale_contract(database, ScaleBackend::Sqlite, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CYDER_TEST_POSTGRES_URL targeting postgres@cyder_r75_migration_test on PostgreSQL 17"]
async fn postgres17_million_projection_query_and_export_contract() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL 17 test database");
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r75_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    scale_contract(database, ScaleBackend::Postgres, Some(version)).await;
}

async fn scale_contract(
    database: TestDatabase,
    backend: ScaleBackend,
    database_version: Option<String>,
) {
    assert_eq!(
        database.runtime().operation_deadline(),
        Duration::from_secs(30),
        "the release boundary must use the fixed production database deadline",
    );

    let fixture_started = Instant::now();
    database
        .execute_unbounded_fixture_batch(fixture_sql(backend))
        .await;
    let fixture_elapsed = fixture_started.elapsed();
    let plan = query_plan(&database, backend);
    let joined_plan = plan.join(" | ");
    assert!(
        joined_plan.contains("idx_cost_analysis_projection_api_key_time"),
        "filtered detail plan must select the api-key/time index: {joined_plan}",
    );
    eprintln!(
        "R75_SCALE backend={} database_version={} rows={} deadline_ms={} fixture_ms={} plan={}",
        backend.label(),
        database_version.as_deref().unwrap_or("sqlite-runtime"),
        SCALE_ROWS,
        database.runtime().operation_deadline().as_millis(),
        fixture_elapsed.as_millis(),
        joined_plan,
    );

    let service = CostAnalysisService::new(database.runtime(), CostAnalysisConfig::default());
    let timezone = CostAnalysisTimezone::parse("UTC").unwrap();
    let all_scope = scope(None, i64::try_from(SCALE_ROWS).unwrap() + 1);

    let facets_started = Instant::now();
    let facets = service
        .facets(
            CostAnalysisFacetsRequest {
                scope: all_scope.clone(),
            },
            timezone,
        )
        .await
        .expect("million-row facets should complete");
    let facets_elapsed = facets_started.elapsed();
    assert_eq!(facets.scan_count, SCALE_ROWS);
    assert_eq!(facets.facets.api_keys.len(), 32);
    assert_eq!(facets.facets.providers.len(), 16);
    assert_eq!(facets.facets.models.len(), 64);
    assert_eq!(facets.facets.sources.len(), 32);
    assert_eq!(facets.facets.currencies.len(), 1);

    let query_started = Instant::now();
    let analysis = service
        .query(
            CostAnalysisQueryRequest {
                scope: all_scope.clone(),
                interval: CostAnalysisInterval::Minute,
                top_n: 5,
            },
            timezone,
        )
        .await
        .expect("million-row summary/trend/top query should complete");
    let query_elapsed = query_started.elapsed();
    assert_eq!(analysis.scan_count, SCALE_ROWS);
    assert_eq!(analysis.request_coverage.total_request_count, SCALE_ROWS);
    assert_eq!(analysis.rating_coverage.rated_request_count, SCALE_ROWS);
    assert!(!analysis.trend.is_empty());
    assert_eq!(analysis.top.len(), 20);
    let money = analysis
        .money
        .expect("single-currency query should expose money");
    assert_eq!(money.currency_code.as_str(), "USD");
    assert!(money.known_cost_micros > 0);
    let post_query_snapshot = database.runtime().snapshot();
    assert_eq!(post_query_snapshot.active, 0);
    assert_eq!(post_query_snapshot.operation_deadline_exceeded, 0);
    eprintln!(
        "R75_SCALE backend={} facets_ms={} query_ms={} trend_buckets={} top_rows={} vm_hwm_kib={}",
        backend.label(),
        facets_elapsed.as_millis(),
        query_elapsed.as_millis(),
        analysis.trend.len(),
        analysis.top.len(),
        process_peak_resident_kib().unwrap_or(0),
    );

    let exact_export_scope = scope(Some(1), i64::try_from(SCALE_ROWS).unwrap() + 1);
    let preview = service
        .export_preview(
            CostAnalysisExportPreviewRequest {
                scope: exact_export_scope.clone(),
            },
            timezone,
        )
        .await
        .expect("50k export preview should complete");
    assert_eq!(preview.exact_row_count, MAX_EXPORT_ROWS);
    let export_started = Instant::now();
    let export = service
        .export(
            CostAnalysisExportRequest {
                scope: exact_export_scope,
                filter_fingerprint: preview.filter_fingerprint,
            },
            timezone,
        )
        .await
        .expect("exact 50k export should complete");
    let export_elapsed = export_started.elapsed();
    let export_size = export.content_length();
    assert_eq!(
        fs::metadata(export.path()).unwrap().len(),
        export_size,
        "reported and on-disk CSV sizes must match",
    );
    assert!(export_size > 1_000_000);
    assert_eq!(database.runtime().snapshot().active, 0);
    eprintln!(
        "R75_SCALE backend={} export_rows={} export_ms={} csv_bytes={} vm_hwm_kib={} connection_active_after_export={}",
        backend.label(),
        preview.exact_row_count,
        export_elapsed.as_millis(),
        export_size,
        process_peak_resident_kib().unwrap_or(0),
        database.runtime().snapshot().active,
    );
    drop(export);

    let oversized_export_scope = scope(Some(2), i64::try_from(SCALE_ROWS).unwrap() + 1);
    let oversized_preview = service
        .export_preview(
            CostAnalysisExportPreviewRequest {
                scope: oversized_export_scope.clone(),
            },
            timezone,
        )
        .await
        .expect("51k export preview should return the exact count");
    assert_eq!(oversized_preview.exact_row_count, MAX_EXPORT_ROWS + 1_000);
    let oversized_started = Instant::now();
    assert!(matches!(
        service
            .export(
                CostAnalysisExportRequest {
                    scope: oversized_export_scope,
                    filter_fingerprint: oversized_preview.filter_fingerprint,
                },
                timezone,
            )
            .await,
        Err(CostAnalysisError::ExportTooLarge),
    ));
    assert_eq!(database.runtime().snapshot().active, 0);

    database
        .execute_unbounded_fixture_batch(extra_row_sql(backend))
        .await;
    let rejected_scope = scope(None, i64::try_from(SCALE_ROWS).unwrap() + 2);
    let rejection_started = Instant::now();
    assert!(matches!(
        service
            .query(
                CostAnalysisQueryRequest {
                    scope: rejected_scope,
                    interval: CostAnalysisInterval::Minute,
                    top_n: 5,
                },
                timezone,
            )
            .await,
        Err(CostAnalysisError::QueryScopeTooLarge),
    ));
    let rejection_elapsed = rejection_started.elapsed();
    let final_snapshot = database.runtime().snapshot();
    assert_eq!(final_snapshot.active, 0);
    assert_eq!(final_snapshot.operation_deadline_exceeded, 0);
    let storage_bytes = match backend {
        ScaleBackend::Sqlite => sqlite_storage_bytes(database.database_url()),
        ScaleBackend::Postgres => database.postgres_database_size_bytes(),
    };
    eprintln!(
        "R75_SCALE backend={} export_reject_51k_ms={} query_reject_1000001_ms={} storage_bytes={} vm_hwm_kib={} deadline_exceeded={}",
        backend.label(),
        oversized_started.elapsed().as_millis(),
        rejection_elapsed.as_millis(),
        storage_bytes,
        process_peak_resident_kib().unwrap_or(0),
        final_snapshot.operation_deadline_exceeded,
    );
}

fn scope(api_key_id: Option<i64>, end_offset: i64) -> CostAnalysisScopeRequest {
    CostAnalysisScopeRequest {
        range: CostAnalysisTimeRange::try_new(BASE_TIME_MS, BASE_TIME_MS + end_offset).unwrap(),
        timezone: Some("UTC".to_string()),
        filters: CostAnalysisFilter {
            api_key_id,
            currency_code: Some(CurrencyCode::parse("USD").unwrap()),
            ..CostAnalysisFilter::default()
        },
    }
}

fn query_plan(database: &TestDatabase, backend: ScaleBackend) -> Vec<String> {
    let query = format!(
        "SELECT request_record_id FROM cost_analysis_request_projection \
         WHERE projection_epoch = 1 AND api_key_id = 1 \
         AND cost_event_at >= {BASE_TIME_MS} AND cost_event_at < {} \
         ORDER BY cost_event_at DESC, request_record_id DESC LIMIT 5001",
        BASE_TIME_MS + i64::try_from(SCALE_ROWS).unwrap() + 1,
    );
    match backend {
        ScaleBackend::Sqlite => database.sqlite_query_plan(&query),
        ScaleBackend::Postgres => database.postgres_query_plan(&query),
    }
}

fn process_peak_resident_kib() -> Option<u64> {
    fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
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
    match backend {
        ScaleBackend::Sqlite => sqlite_fixture_sql(),
        ScaleBackend::Postgres => postgres_fixture_sql(),
    }
}

fn sqlite_fixture_sql() -> String {
    format!(
        "PRAGMA synchronous = OFF;
         PRAGMA temp_store = MEMORY;
         BEGIN IMMEDIATE;
         CREATE TEMP TABLE r75_scale_number (n INTEGER PRIMARY KEY);
         WITH digits(d) AS (VALUES (0),(1),(2),(3),(4),(5),(6),(7),(8),(9))
         INSERT INTO r75_scale_number(n)
         SELECT a.d + 10*b.d + 100*c.d + 1000*d.d + 10000*e.d + 100000*f.d + 1
         FROM digits a CROSS JOIN digits b CROSS JOIN digits c
         CROSS JOIN digits d CROSS JOIN digits e CROSS JOIN digits f;
         INSERT INTO request_record (
             record_id, request_id, api_key_id, api_key_name, api_key_prefix,
             api_key_last4, operation, downstream_protocol, stream_mode,
             downstream_method, upstream_outcome, status, terminal_stage,
             visibility, error_code, error_http_status, error_summary,
             error_summary_truncated, error_summary_original_bytes,
             received_at, completed_at, total_duration_ms, actual_response_mode
         )
         SELECT n, printf('75d50000-0000-4000-8000-%012x', n),
             CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                  ELSE 3 + ((n - 101001) % 30) END,
             'scale-key-' || CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                                  ELSE 3 + ((n - 101001) % 30) END,
             'cyde', printf('%04d', n % 10000), 'GENERATION', 'OPENAI', 'UNKNOWN',
             'POST', 'NOT_DISPATCHED', 'ERROR', 'parse', 'not_visible',
             'invalid_request_error', 400, 'invalid', FALSE, 7,
             {BASE_TIME_MS} + n, {BASE_TIME_MS} + n + 1, 1, 'NOT_FORMED'
         FROM r75_scale_number;
         INSERT INTO cost_analysis_request_projection (
             request_record_id, projection_epoch, source_fingerprint,
             source_changed_at, projected_at, request_id,
             api_key_id, api_key_name, api_key_prefix, api_key_last4,
             provider_id, provider_name, model_id, model_name, source_id, source_label,
             downstream_protocol, upstream_protocol, model_kind, request_status,
             upstream_dispatched, received_at, completed_at, cost_event_at,
             requested_model_namespace, requested_model_variant,
             requested_model_name, base_requested_model_name,
             resolved_patch_suffix, logical_model_id,
             logical_model_name_snapshot, logical_model_revision,
             rating_status, context_state, rate_card_id, rate_card_version_id,
             rate_card_version_number, version_currency_code, calculated_currency_code,
             calculated_amount_picos, local_currency_code,
             reported_profile, reported_state, reported_currency_code, reported_amount_picos
         )
         SELECT n, 1, lower(hex(zeroblob(32))), {BASE_TIME_MS} + n + 1,
             {BASE_TIME_MS} + n + 2, printf('75d50000-0000-4000-8000-%012x', n),
             CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                  ELSE 3 + ((n - 101001) % 30) END,
             'scale-key-' || CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                                  ELSE 3 + ((n - 101001) % 30) END,
             'cyde', printf('%04d', n % 10000),
             1 + ((n - 1) % 16), 'provider-' || (1 + ((n - 1) % 16)),
             1 + ((n - 1) % 64), 'model-' || (1 + ((n - 1) % 64)),
             1 + ((n - 1) % 32), 'source-' || (1 + ((n - 1) % 32)),
             'OPENAI', 'OPENAI', 'CHAT', 'SUCCESS', TRUE,
             {BASE_TIME_MS} + n, {BASE_TIME_MS} + n + 1, {BASE_TIME_MS} + n,
             'UNKNOWN', 'UNKNOWN', NULL, NULL, NULL, NULL, NULL, NULL,
             'RATED', 'RESOLVED', 1, 1, 1, 'USD', 'USD',
             1000000 + (n % 100), 'USD',
             'OPENROUTER_USAGE_COST_USD', 'REPORTED', 'USD', 1000000 + (n % 100)
         FROM r75_scale_number;
         INSERT INTO cost_analysis_usage_projection (
             request_record_id, projection_epoch,
             usage_billability, usage_completeness, usage_finality,
             token_uncached_input_quantity, token_uncached_input_source,
             token_output_quantity, token_output_source,
             request_count_quantity, request_count_source
         )
         SELECT n, 1, 1, 1, 1, 100 + (n % 100), 2,
             20 + (n % 20), 2, 1, 2
         FROM r75_scale_number;
         UPDATE cost_analysis_projection_state
         SET mode = 'READY', health = 'HEALTHY', consecutive_failures = 0,
             last_safe_error_code = NULL,
             source_watermark_at = {BASE_TIME_MS} + {SCALE_ROWS} + 1,
             projected_watermark_at = {BASE_TIME_MS} + {SCALE_ROWS} + 2,
             last_success_at = {BASE_TIME_MS} + {SCALE_ROWS} + 2,
             updated_at = {BASE_TIME_MS} + {SCALE_ROWS} + 2
         WHERE id = 1;
         COMMIT;
         ANALYZE cost_analysis_request_projection;"
    )
}

fn postgres_fixture_sql() -> String {
    format!(
        "BEGIN;
         SET LOCAL synchronous_commit = off;
         CREATE TEMP TABLE r75_scale_number ON COMMIT DROP AS
             SELECT generate_series(1, {SCALE_ROWS}::bigint) AS n;
         INSERT INTO request_record (
             record_id, request_id, api_key_id, api_key_name, api_key_prefix,
             api_key_last4, operation, downstream_protocol, stream_mode,
             downstream_method, upstream_outcome, status, terminal_stage,
             visibility, error_code, error_http_status, error_summary,
             error_summary_truncated, error_summary_original_bytes,
             received_at, completed_at, total_duration_ms, actual_response_mode
         )
         SELECT n, '75d50000-0000-4000-8000-' || lpad(to_hex(n), 12, '0'),
             CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                  ELSE 3 + ((n - 101001) % 30) END,
             'scale-key-' || CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                                  ELSE 3 + ((n - 101001) % 30) END,
             'cyde', lpad((n % 10000)::text, 4, '0'), 'GENERATION', 'OPENAI', 'UNKNOWN',
             'POST', 'NOT_DISPATCHED', 'ERROR', 'parse', 'not_visible',
             'invalid_request_error', 400, 'invalid', FALSE, 7,
             {BASE_TIME_MS} + n, {BASE_TIME_MS} + n + 1, 1, 'NOT_FORMED'
         FROM r75_scale_number;
         INSERT INTO cost_analysis_request_projection (
             request_record_id, projection_epoch, source_fingerprint,
             source_changed_at, projected_at, request_id,
             api_key_id, api_key_name, api_key_prefix, api_key_last4,
             provider_id, provider_name, model_id, model_name, source_id, source_label,
             downstream_protocol, upstream_protocol, model_kind, request_status,
             upstream_dispatched, received_at, completed_at, cost_event_at,
             requested_model_namespace, requested_model_variant,
             requested_model_name, base_requested_model_name,
             resolved_patch_suffix, logical_model_id,
             logical_model_name_snapshot, logical_model_revision,
             rating_status, context_state, rate_card_id, rate_card_version_id,
             rate_card_version_number, version_currency_code, calculated_currency_code,
             calculated_amount_picos, local_currency_code,
             reported_profile, reported_state, reported_currency_code, reported_amount_picos
         )
         SELECT n, 1, repeat('0', 64), {BASE_TIME_MS} + n + 1,
             {BASE_TIME_MS} + n + 2, '75d50000-0000-4000-8000-' || lpad(to_hex(n), 12, '0'),
             CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                  ELSE 3 + ((n - 101001) % 30) END,
             'scale-key-' || CASE WHEN n <= 50000 THEN 1 WHEN n <= 101000 THEN 2
                                  ELSE 3 + ((n - 101001) % 30) END,
             'cyde', lpad((n % 10000)::text, 4, '0'),
             1 + ((n - 1) % 16), 'provider-' || (1 + ((n - 1) % 16)),
             1 + ((n - 1) % 64), 'model-' || (1 + ((n - 1) % 64)),
             1 + ((n - 1) % 32), 'source-' || (1 + ((n - 1) % 32)),
             'OPENAI', 'OPENAI', 'CHAT', 'SUCCESS', TRUE,
             {BASE_TIME_MS} + n, {BASE_TIME_MS} + n + 1, {BASE_TIME_MS} + n,
             'UNKNOWN', 'UNKNOWN', NULL, NULL, NULL, NULL, NULL, NULL,
             'RATED', 'RESOLVED', 1, 1, 1, 'USD', 'USD',
             1000000 + (n % 100), 'USD',
             'OPENROUTER_USAGE_COST_USD', 'REPORTED', 'USD', 1000000 + (n % 100)
         FROM r75_scale_number;
         INSERT INTO cost_analysis_usage_projection (
             request_record_id, projection_epoch,
             usage_billability, usage_completeness, usage_finality,
             token_uncached_input_quantity, token_uncached_input_source,
             token_output_quantity, token_output_source,
             request_count_quantity, request_count_source
         )
         SELECT n, 1, 1, 1, 1, 100 + (n % 100), 2,
             20 + (n % 20), 2, 1, 2
         FROM r75_scale_number;
         UPDATE cost_analysis_projection_state
         SET mode = 'READY', health = 'HEALTHY', consecutive_failures = 0,
             last_safe_error_code = NULL,
             source_watermark_at = {BASE_TIME_MS} + {SCALE_ROWS} + 1,
             projected_watermark_at = {BASE_TIME_MS} + {SCALE_ROWS} + 2,
             last_success_at = {BASE_TIME_MS} + {SCALE_ROWS} + 2,
             updated_at = {BASE_TIME_MS} + {SCALE_ROWS} + 2
         WHERE id = 1;
         COMMIT;
         ANALYZE cost_analysis_request_projection;"
    )
}

fn extra_row_sql(backend: ScaleBackend) -> String {
    let n = SCALE_ROWS + 1;
    let request_id = format!("75d50000-0000-4000-8000-{n:012x}");
    let boolean = match backend {
        ScaleBackend::Sqlite => "TRUE",
        ScaleBackend::Postgres => "TRUE",
    };
    format!(
        "BEGIN;
         INSERT INTO request_record (
             record_id, request_id, api_key_id, api_key_name, api_key_prefix,
             api_key_last4, operation, downstream_protocol, stream_mode,
             downstream_method, upstream_outcome, status, terminal_stage,
             visibility, error_code, error_http_status, error_summary,
             error_summary_truncated, error_summary_original_bytes,
             received_at, completed_at, total_duration_ms, actual_response_mode
         ) VALUES (
             {n}, '{request_id}', 3, 'scale-key-3', 'cyde', '0001',
             'GENERATION', 'OPENAI', 'UNKNOWN', 'POST', 'NOT_DISPATCHED',
             'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
             'invalid', FALSE, 7, {BASE_TIME_MS} + {n}, {BASE_TIME_MS} + {n} + 1,
             1, 'NOT_FORMED'
         );
         INSERT INTO cost_analysis_request_projection (
             request_record_id, projection_epoch, source_fingerprint,
             source_changed_at, projected_at, request_id,
             api_key_id, api_key_name, api_key_prefix, api_key_last4,
             provider_id, provider_name, model_id, model_name, source_id, source_label,
             downstream_protocol, upstream_protocol, model_kind, request_status,
             upstream_dispatched, received_at, completed_at, cost_event_at,
             requested_model_namespace, requested_model_variant,
             requested_model_name, base_requested_model_name,
             resolved_patch_suffix, logical_model_id,
             logical_model_name_snapshot, logical_model_revision,
             rating_status, context_state, rate_card_id, rate_card_version_id,
             rate_card_version_number, version_currency_code, calculated_currency_code,
             calculated_amount_picos, local_currency_code,
             reported_profile, reported_state, reported_currency_code, reported_amount_picos
         ) VALUES (
             {n}, 1, '{fingerprint}', {BASE_TIME_MS} + {n} + 1,
             {BASE_TIME_MS} + {n} + 2, '{request_id}', 3, 'scale-key-3', 'cyde', '0001',
             1, 'provider-1', 1, 'model-1', 1, 'source-1',
             'OPENAI', 'OPENAI', 'CHAT', 'SUCCESS', {boolean},
             {BASE_TIME_MS} + {n}, {BASE_TIME_MS} + {n} + 1, {BASE_TIME_MS} + {n},
             'UNKNOWN', 'UNKNOWN', NULL, NULL, NULL, NULL, NULL, NULL,
             'RATED', 'RESOLVED',
             1, 1, 1, 'USD', 'USD', 1000000, 'USD',
             'OPENROUTER_USAGE_COST_USD', 'REPORTED', 'USD', 1000000
         );
         INSERT INTO cost_analysis_usage_projection (
             request_record_id, projection_epoch,
             usage_billability, usage_completeness, usage_finality,
             token_uncached_input_quantity, token_uncached_input_source,
             token_output_quantity, token_output_source,
             request_count_quantity, request_count_source
         ) VALUES ({n}, 1, 1, 1, 1, 100, 2, 20, 2, 1, 2);
         COMMIT;",
        fingerprint = "0".repeat(64),
    )
}
