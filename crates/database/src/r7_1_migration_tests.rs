use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    pg::Pg,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::MigrationHarness;
use std::{
    env,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

use super::{
    POSTGRES_ARCHIVED_UPGRADE_VERSIONS, POSTGRES_CLEAN_BASELINE_MIGRATIONS,
    POSTGRES_UPGRADE_MIGRATIONS, SQLITE_ARCHIVED_UPGRADE_VERSIONS,
    SQLITE_CLEAN_BASELINE_MIGRATIONS, SQLITE_UPGRADE_MIGRATIONS, open_test_sqlite_connection,
    record_postgres_migration_versions, record_sqlite_migration_versions, run_postgres_migrations,
    run_sqlite_migrations,
};

const R71_VERSION: &str = "20260822090000";
const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r71_migration_test";
const COST_REQUEST_ID: &str = "71a10000-0000-4000-8000-000000000071";
const PLAIN_REQUEST_ID: &str = "71a10000-0000-4000-8000-000000000072";
const BUDGET_REQUEST_ID: &str = "71a10000-0000-4000-8000-000000000073";
const V8_REQUEST_ID: &str = "71a10000-0000-4000-8000-000000000074";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OBJECT_DIGEST: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct RollupRow {
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    total_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    total_output_tokens: i64,
    #[diesel(sql_type = BigInt)]
    total_reasoning_tokens: i64,
    #[diesel(sql_type = BigInt)]
    total_tokens: i64,
    #[diesel(sql_type = BigInt)]
    last_request_at: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct UsageRow {
    #[diesel(sql_type = BigInt)]
    total_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    total_output_tokens: i64,
    #[diesel(sql_type = BigInt)]
    total_tokens: i64,
}

fn migrate_sqlite_to_before_r71(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived migration versions should record");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite upgrade migrations should load");
    super::retain_pending_migrations_through(&mut pending, "20260830120000");
    let r52 = pending.pop().expect("R5.2 migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 migration should exist");
    assert_eq!(r76.name().version().to_string(), "20260825180000");
    let r75 = pending.pop().expect("R7.5 SQLite migration should exist");
    assert_eq!(r75.name().version().to_string(), "20260825090000");
    let r74 = pending.pop().expect("R7.4 SQLite migration should exist");
    assert_eq!(r74.name().version().to_string(), "20260824090000");
    let r73 = pending.pop().expect("R7.3 SQLite migration should exist");
    assert_eq!(r73.name().version().to_string(), "20260823180000");
    let r72 = pending.pop().expect("R7.2 SQLite migration should exist");
    assert_eq!(r72.name().version().to_string(), "20260823090000");
    let r71 = pending.pop().expect("R7.1 SQLite migration should exist");
    assert_eq!(r71.name().version().to_string(), R71_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R7.1 should run");
    r71
}

fn migrate_postgres_to_before_r71(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_migration_versions(connection, POSTGRES_ARCHIVED_UPGRADE_VERSIONS)
        .expect("PostgreSQL archived migration versions should record");
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL upgrade migrations should load");
    super::retain_pending_migrations_through(&mut pending, "20260830120000");
    let r52 = pending.pop().expect("R5.2 migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 migration should exist");
    assert_eq!(r76.name().version().to_string(), "20260825180000");
    let r75 = pending
        .pop()
        .expect("R7.5 PostgreSQL migration should exist");
    assert_eq!(r75.name().version().to_string(), "20260825090000");
    let r74 = pending
        .pop()
        .expect("R7.4 PostgreSQL migration should exist");
    assert_eq!(r74.name().version().to_string(), "20260824090000");
    let r73 = pending
        .pop()
        .expect("R7.3 PostgreSQL migration should exist");
    assert_eq!(r73.name().version().to_string(), "20260823180000");
    let r72 = pending
        .pop()
        .expect("R7.2 PostgreSQL migration should exist");
    assert_eq!(r72.name().version().to_string(), "20260823090000");
    let r71 = pending
        .pop()
        .expect("R7.1 PostgreSQL migration should exist");
    assert_eq!(r71.name().version().to_string(), R71_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R7.1 should run");
    r71
}

fn populated_pre_r71_state_sql() -> String {
    format!(
        r#"
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, rate_limit_rpm, max_concurrent_requests,
            quota_daily_requests, quota_daily_tokens, quota_monthly_tokens,
            budget_daily_nanos, budget_daily_currency,
            budget_monthly_nanos, budget_monthly_currency,
            created_at, updated_at
        ) VALUES (
            1, 'r71-hash', 'cyde', 'last', 'R7.1 key', 'ALLOW', TRUE,
            60, 3, 100, 1000, 5000, 900, 'USD', 1800, 'USD', 1, 2
        );

        INSERT INTO api_key_rollup_daily VALUES
            (1, 0, 'USD', 2, 3, 5, 7, 15, 100, 10, 5, 8),
            (1, 0, 'CNY', 11, 13, 17, 19, 49, 200, 20, 3, 9);
        INSERT INTO api_key_rollup_monthly VALUES
            (1, 0, 'USD', 23, 29, 31, 37, 97, 300, 30, 4, 10),
            (1, 0, 'CNY', 41, 43, 47, 53, 143, 400, 40, 2, 11);

        INSERT INTO cost_catalogs (id, name, created_at, updated_at)
            VALUES (10, 'R7.1 retired catalog', 1, 1);
        INSERT INTO cost_catalog_versions (
            id, catalog_id, version, currency, effective_from, first_used_at,
            is_archived, is_enabled, created_at, updated_at
        ) VALUES (11, 10, 'v1', 'USD', 1, 100, FALSE, TRUE, 1, 1);
        INSERT INTO cost_components (
            id, catalog_version_id, meter_key, charge_kind, unit_price_nanos,
            priority, created_at, updated_at
        ) VALUES (12, 11, 'input_tokens', 'per_unit', 10, 0, 1, 1);

        INSERT INTO provider (
            id, provider_key, name, is_enabled, created_at, updated_at,
            provider_api_key_mode
        ) VALUES (20, 'r71-provider', 'R7.1 Provider', TRUE, 1, 1, 'QUEUE');
        INSERT INTO upstream_source (
            id, provider_id, profile_type, base_url, use_proxy,
            chat_completions_enabled, embeddings_enabled, rerank_enabled,
            is_enabled, is_default, created_at, updated_at
        ) VALUES (
            22, 20, 'OPENAI_COMPATIBLE', 'https://r71.example/v1', FALSE,
            TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1
        );
        INSERT INTO model (
            id, provider_id, cost_catalog_id, model_name, real_model_name,
            model_kind, source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (23, 20, 10, 'r71-model', 'r71-real', 'CHAT', 'EXPLICIT', TRUE, 1, 1);
        INSERT INTO model_source_binding
            (model_id, source_id, is_default, created_at, updated_at)
        VALUES (23, 22, TRUE, 1, 1);

        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, requested_model_name,
            provider_id, provider_key, provider_name, model_id, model_name,
            real_model_name, model_kind, source_id, source_profile_type,
            upstream_protocol, source_selection_reason, upstream_method,
            status, terminal_stage, visibility, received_at, completed_at,
            persisted_at, total_duration_ms, upstream_request_sent_after_ms,
            total_input_tokens, total_output_tokens, input_text_tokens,
            output_text_tokens, input_image_tokens, output_image_tokens,
            cache_read_tokens, cache_write_tokens, reasoning_tokens, total_tokens,
            estimated_cost_nanos, estimated_cost_currency, cost_catalog_id,
            cost_catalog_version_id, cost_snapshot_json,
            actual_response_mode, downstream_http_status
        ) VALUES (
            71, '{COST_REQUEST_ID}', 1, 'R7.1 key', 'cyde', 'last',
            'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST', 'r71-model',
            20, 'r71-provider', 'R7.1 Provider', 23, 'r71-model', 'r71-real',
            'CHAT', 22, 'OPENAI_COMPATIBLE', 'OPENAI', 'protocol_match', 'POST',
            'SUCCESS', 'downstream_send', 'headers_committed', 100, 125, 130, 25, 5,
            8, 5, 8, 5, 0, 0, 0, 0, 1, 13,
            1300, 'USD', 10, 11, '{{"retired":true}}', 'NON_STREAMING', 200
        );
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms,
            actual_response_mode, downstream_http_status
        ) VALUES
            (72, '{PLAIN_REQUEST_ID}', 1, 'R7.1 key', 'cyde', 'last',
             'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
             'downstream_send', 'headers_committed', 200, 225, 230, 25,
             'NON_STREAMING', 200),
            (73, '{BUDGET_REQUEST_ID}', 1, 'R7.1 key', 'cyde', 'last',
             'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
             'downstream_send', 'headers_committed', 300, 325, 330, 25,
             'NON_STREAMING', 200);

        INSERT INTO request_diagnostic_event VALUES
            (201, '{COST_REQUEST_ID}', 71, 1, 'API_KEY_GOVERNANCE', 'governance',
             'GOVERNANCE_ADMITTED', 2, 1, 'admitted', FALSE, 8),
            (203, '{BUDGET_REQUEST_ID}', 73, 1, 'API_KEY_GOVERNANCE', 'governance',
             'GOVERNANCE_REJECTED', 2, 1, 'rejected', FALSE, 8);
        INSERT INTO request_diagnostic_governance VALUES
            (201, 'ADMITTED', NULL, NULL, NULL, NULL, NULL, NULL),
            (203, 'REJECTED', 'DAILY_BUDGET', 900, 901, 'USD', NULL, NULL);

        INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, partial_reason,
            failure_code, body_representation, storage_format, content_type,
            content_encoding, original_size_bytes, stored_size_bytes,
            content_sha256, object_sha256, storage_backend, object_key,
            object_state, captured_at, object_state_updated_at, last_verified_at
        ) VALUES (
            71, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL, NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
            0, 20, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL',
            'objects/v1/71/a1/{COST_REQUEST_ID}/downstream-request.body.gz',
            'PRESENT', 120, 120, NULL
        );

        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, persisted_at
        ) VALUES
            ('{COST_REQUEST_ID}', 71, 7, '{DIGEST}', 1, 1, 130),
            ('{PLAIN_REQUEST_ID}', 72, 7, '{DIGEST}', 0, 0, 230),
            ('{BUDGET_REQUEST_ID}', 73, 7, '{DIGEST}', 1, 0, 330);

        INSERT INTO metric_ingested_request_record VALUES (71, 100, 125, 131);
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'global', 'all', NULL, 1, 1, 0, 0,
            1, 1, 1, 1, 25, 1, 8, 5, 1, 13, 1, 1
        );
        INSERT INTO metric_http_status_rollup_minute VALUES
            (0, 'global', 'all', 200, 1, 1, 1);
        INSERT INTO metric_cost_rollup_minute VALUES
            (0, 'global', 'all', 'USD', 1300, 1, 1);
        "#
    )
}

fn insert_v8_probe_sql() -> String {
    format!(
        r#"
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms,
            actual_response_mode, downstream_http_status
        ) VALUES (
            74, '{V8_REQUEST_ID}', 1, 'R7.1 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 400, 425, 430, 25,
            'NON_STREAMING', 200
        );
        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, persisted_at
        ) VALUES ('{V8_REQUEST_ID}', 74, 8, '{DIGEST}', 0, 0, 430);
        "#
    )
}

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("SQLite count should query")
        .count
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count should query")
        .count
}

fn assert_sqlite_r71_schema(connection: &mut SqliteConnection) {
    for table in [
        "cost_catalogs",
        "cost_catalog_versions",
        "cost_components",
        "metric_cost_rollup_minute",
    ] {
        assert_eq!(
            sqlite_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = '{table}'"
                )
            ),
            0,
            "SQLite must remove {table}"
        );
    }
    for (table, columns) in [
        (
            "request_record",
            &[
                "estimated_cost_nanos",
                "estimated_cost_currency",
                "cost_catalog_id",
                "cost_catalog_version_id",
                "cost_snapshot_json",
            ][..],
        ),
        ("model", &["cost_catalog_id"][..]),
        (
            "api_key",
            &[
                "budget_daily_nanos",
                "budget_daily_currency",
                "budget_monthly_nanos",
                "budget_monthly_currency",
            ][..],
        ),
        (
            "api_key_rollup_daily",
            &["currency", "billed_amount_nanos"][..],
        ),
        (
            "api_key_rollup_monthly",
            &["currency", "billed_amount_nanos"][..],
        ),
        ("request_diagnostic_governance", &["currency"][..]),
    ] {
        for column in columns {
            assert_eq!(
                sqlite_count(
                    connection,
                    &format!(
                        "SELECT COUNT(*) AS count FROM pragma_table_info('{table}') WHERE name = '{column}'"
                    )
                ),
                0,
                "SQLite must remove {table}.{column}"
            );
        }
    }
}

fn assert_postgres_r71_schema(connection: &mut PgConnection) {
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.tables
             WHERE table_schema = current_schema() AND table_name IN (
                 'cost_catalogs', 'cost_catalog_versions', 'cost_components',
                 'metric_cost_rollup_minute'
             )",
        ),
        0
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND (
                 (table_name = 'request_record' AND column_name IN (
                     'estimated_cost_nanos', 'estimated_cost_currency', 'cost_catalog_id',
                     'cost_catalog_version_id', 'cost_snapshot_json'
                 )) OR
                 (table_name = 'model' AND column_name = 'cost_catalog_id') OR
                 (table_name = 'api_key' AND column_name IN (
                     'budget_daily_nanos', 'budget_daily_currency',
                     'budget_monthly_nanos', 'budget_monthly_currency'
                 )) OR
                 (table_name IN ('api_key_rollup_daily', 'api_key_rollup_monthly')
                     AND column_name IN ('currency', 'billed_amount_nanos')) OR
                 (table_name = 'request_diagnostic_governance' AND column_name = 'currency')
             )",
        ),
        0
    );
}

fn assert_rollup(row: RollupRow, expected: [i64; 8]) {
    assert_eq!(
        [
            row.request_count,
            row.total_input_tokens,
            row.total_output_tokens,
            row.total_reasoning_tokens,
            row.total_tokens,
            row.last_request_at,
            row.created_at,
            row.updated_at,
        ],
        expected
    );
}

fn assert_sqlite_populated_boundary(connection: &mut SqliteConnection) {
    assert_sqlite_r71_schema(connection);
    assert_eq!(
        sqlite_count(connection, "SELECT COUNT(*) AS count FROM request_record"),
        3
    );
    assert_eq!(
        sqlite_count(connection, "SELECT COUNT(*) AS count FROM request_artifact"),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_diagnostic_event"
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_diagnostic_governance WHERE dimension IS NULL"
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            &format!(
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt WHERE request_id = '{PLAIN_REQUEST_ID}' AND schema_version = 7"
            )
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM metric_ingested_request_record"
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM metric_request_rollup_minute"
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM metric_http_status_rollup_minute"
        ),
        1
    );
    let usage = diesel::sql_query(format!(
        "SELECT total_input_tokens, total_output_tokens, total_tokens FROM request_record WHERE request_id = '{COST_REQUEST_ID}'"
    ))
    .get_result::<UsageRow>(connection)
    .expect("preserved SQLite Usage should query");
    assert_eq!(
        [
            usage.total_input_tokens,
            usage.total_output_tokens,
            usage.total_tokens
        ],
        [8, 5, 13]
    );
    assert_rollup(
        diesel::sql_query(
            "SELECT request_count, total_input_tokens, total_output_tokens,
                    total_reasoning_tokens, total_tokens, last_request_at,
                    created_at, updated_at
             FROM api_key_rollup_daily WHERE api_key_id = 1 AND day_bucket = 0",
        )
        .get_result::<RollupRow>(connection)
        .expect("SQLite daily rollup should query"),
        [13, 16, 22, 26, 64, 20, 3, 9],
    );
    assert_rollup(
        diesel::sql_query(
            "SELECT request_count, total_input_tokens, total_output_tokens,
                    total_reasoning_tokens, total_tokens, last_request_at,
                    created_at, updated_at
             FROM api_key_rollup_monthly WHERE api_key_id = 1 AND month_bucket = 0",
        )
        .get_result::<RollupRow>(connection)
        .expect("SQLite monthly rollup should query"),
        [64, 72, 78, 90, 240, 40, 2, 11],
    );
    connection
        .batch_execute(&insert_v8_probe_sql())
        .expect("SQLite V8 receipt should insert after cutover");
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt WHERE schema_version IN (7, 8)"
        ),
        2
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );
}

fn assert_postgres_populated_boundary(connection: &mut PgConnection) {
    assert_postgres_r71_schema(connection);
    assert_eq!(
        postgres_count(connection, "SELECT COUNT(*) AS count FROM request_record"),
        3
    );
    assert_eq!(
        postgres_count(connection, "SELECT COUNT(*) AS count FROM request_artifact"),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_diagnostic_event"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM metric_ingested_request_record"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM metric_request_rollup_minute"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM metric_http_status_rollup_minute"
        ),
        1
    );
    let usage = diesel::sql_query(format!(
        "SELECT total_input_tokens, total_output_tokens, total_tokens FROM request_record WHERE request_id = '{COST_REQUEST_ID}'"
    ))
    .get_result::<UsageRow>(connection)
    .expect("preserved PostgreSQL Usage should query");
    assert_eq!(
        [
            usage.total_input_tokens,
            usage.total_output_tokens,
            usage.total_tokens
        ],
        [8, 5, 13]
    );
    assert_rollup(
        diesel::sql_query(
            "SELECT request_count, total_input_tokens, total_output_tokens,
                    total_reasoning_tokens, total_tokens, last_request_at,
                    created_at, updated_at
             FROM api_key_rollup_daily WHERE api_key_id = 1 AND day_bucket = 0",
        )
        .get_result::<RollupRow>(connection)
        .expect("PostgreSQL daily rollup should query"),
        [13, 16, 22, 26, 64, 20, 3, 9],
    );
    assert_rollup(
        diesel::sql_query(
            "SELECT request_count, total_input_tokens, total_output_tokens,
                    total_reasoning_tokens, total_tokens, last_request_at,
                    created_at, updated_at
             FROM api_key_rollup_monthly WHERE api_key_id = 1 AND month_bucket = 0",
        )
        .get_result::<RollupRow>(connection)
        .expect("PostgreSQL monthly rollup should query"),
        [64, 72, 78, 90, 240, 40, 2, 11],
    );
    connection
        .batch_execute(&insert_v8_probe_sql())
        .expect("PostgreSQL V8 receipt should insert after cutover");
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt WHERE schema_version IN (7, 8)"
        ),
        2
    );
}

#[test]
fn sqlite_r7_1_migration_clean_and_populated_upgrade_preserve_only_non_cost_facts() {
    let (_clean_dir, mut clean) = open_test_sqlite_connection("r71-clean.sqlite");
    run_sqlite_migrations(&mut clean).expect("clean SQLite R7.1 chain should run");
    assert_sqlite_r71_schema(&mut clean);

    let (_upgrade_dir, mut upgrade) = open_test_sqlite_connection("r71-upgrade.sqlite");
    let r71 = migrate_sqlite_to_before_r71(&mut upgrade);
    upgrade
        .batch_execute(&populated_pre_r71_state_sql())
        .expect("populated SQLite pre-R7.1 state should seed");
    upgrade
        .run_migration(r71.as_ref())
        .expect("R7.1 SQLite migration should run");
    assert_sqlite_populated_boundary(&mut upgrade);
}

#[test]
fn r7_1_migration_sql_is_irreversible_and_scoped_to_legacy_cost() {
    for (name, migration) in [
        (
            "SQLite",
            include_str!("../migrations/sqlite/2026-08-22-090000_r71_remove_legacy_cost/up.sql"),
        ),
        (
            "PostgreSQL",
            include_str!("../migrations/postgres/2026-08-22-090000_r71_remove_legacy_cost/up.sql"),
        ),
    ] {
        let upper = migration.to_ascii_uppercase();
        for required in [
            "DROP TABLE COST_CATALOGS",
            "DROP TABLE COST_CATALOG_VERSIONS",
            "DROP TABLE COST_COMPONENTS",
            "DROP TABLE METRIC_COST_ROLLUP_MINUTE",
            "SCHEMA_VERSION IN (7, 8)",
        ] {
            assert!(
                upper.contains(required),
                "{name} migration is missing {required}"
            );
        }
        for preserved in [
            "TOTAL_INPUT_TOKENS",
            "TOTAL_OUTPUT_TOKENS",
            "REASONING_TOKENS",
            "TOTAL_TOKENS",
        ] {
            assert!(
                upper.contains(preserved),
                "{name} migration does not preserve {preserved}"
            );
        }
        for forbidden in [
            "DROP TABLE REQUEST_ARTIFACT",
            "DELETE FROM REQUEST_ARTIFACT",
        ] {
            assert!(
                !upper.contains(forbidden),
                "{name} migration unexpectedly mutates retained artifacts via {forbidden}"
            );
        }
    }
    assert!(
        !std::path::Path::new(
            "crates/database/migrations/sqlite/2026-08-22-090000_r71_remove_legacy_cost/down.sql"
        )
        .exists()
    );
    assert!(
        !std::path::Path::new(
            "crates/database/migrations/postgres/2026-08-22-090000_r71_remove_legacy_cost/down.sql"
        )
        .exists()
    );
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r7_1_migration_clean_and_populated_upgrade_preserve_only_non_cost_facts() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R7.1 database should be reachable");
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .expect("PostgreSQL database name should query")
        .value;
    assert_eq!(database_name, POSTGRES_DATABASE);
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .expect("PostgreSQL version should query")
        .value
        .parse::<u32>()
        .expect("PostgreSQL version should be numeric");
    assert!(
        (170_000..180_000).contains(&version),
        "PostgreSQL 17 required"
    );

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should reset");
    let result = catch_unwind(AssertUnwindSafe(|| {
        run_postgres_migrations(&mut connection).expect("clean PostgreSQL R7.1 chain should run");
        assert_postgres_r71_schema(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r71 = migrate_postgres_to_before_r71(&mut connection);
        connection
            .batch_execute(&populated_pre_r71_state_sql())
            .expect("populated PostgreSQL pre-R7.1 state should seed");
        connection
            .run_migration(r71.as_ref())
            .expect("R7.1 PostgreSQL migration should run");
        assert_postgres_populated_boundary(&mut connection);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
