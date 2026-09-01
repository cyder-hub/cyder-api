use std::{env, fs};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    pg::Pg,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use tempfile::TempDir;

const SQLITE_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/sqlite");
const SQLITE_BASELINE: EmbeddedMigrations = embed_migrations!("migrations/sqlite_clean");
const POSTGRES_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/postgres");
const POSTGRES_BASELINE: EmbeddedMigrations = embed_migrations!("migrations/postgres_clean");
const R76_VERSION: &str = "20260825180000";
const POSTGRES_URL_ENV: &str = "CYDER_R76_POSTGRES_MIGRATION_TEST_URL";
const POSTGRES_DATABASE: &str = "cyder_r76_migration_test";
const REQUEST_ID: &str = "76a60000-0000-4000-8000-000000000076";
const PROJECTION_REQUEST_ID: &str = "76a60000-0000-4000-8000-000000000077";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OBJECT_KEY: &str =
    "objects/v1/76/a6/76a60000-0000-4000-8000-000000000076/downstream-request.body.gz";
const OBJECT_BYTES: &[u8] = b"r7.6 retained local artifact bytes";
const SQLITE_R76_UP: &str =
    include_str!("../migrations/sqlite/2026-08-25-180000_r76_credit_account/up.sql");
const POSTGRES_R76_UP: &str =
    include_str!("../migrations/postgres/2026-08-25-180000_r76_credit_account/up.sql");
const SQLITE_ARCHIVED: &[&str] = &[
    "20250320062357",
    "20250702140210",
    "20260128233111",
    "20260203230221",
    "20260408090000",
    "20260410120000",
    "20260414090000",
    "20260417100000",
    "20260417120000",
    "20260417130000",
    "20260420120000",
    "20260421090000",
    "20260422120000",
    "20260423120000",
];
const POSTGRES_ARCHIVED: &[&str] = &[
    "20250320062357",
    "20250702140210",
    "20250710221420",
    "20250923220412",
    "20260128233111",
    "20260203230221",
    "20260408083622",
    "20260410120000",
    "20260414090000",
    "20260417100000",
    "20260417120000",
    "20260417130000",
    "20260420120000",
    "20260421090000",
    "20260422120000",
    "20260423120000",
];

const RESET_TABLES: &[&str] = &[
    "request_diagnostic_source",
    "request_diagnostic_acl",
    "request_diagnostic_governance",
    "request_diagnostic_usage",
    "request_diagnostic_provider_key",
    "request_diagnostic_patch_evaluation",
    "request_diagnostic_patch_layer",
    "request_diagnostic_patch_rule",
    "request_diagnostic_patch_conflict",
    "request_diagnostic_transform_segment",
    "request_diagnostic_transform_issue",
    "request_diagnostic_truncation",
    "request_diagnostic_event",
    "request_artifact",
    "request_evidence_envelope_receipt",
    "usage_fact",
    "cost_fact_issue",
    "cost_fact_line",
    "cost_fact",
    "reported_cost_evidence",
    "cost_analysis_gap_projection",
    "cost_analysis_request_projection",
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_http_status_rollup_minute",
    "api_key_rollup_daily",
    "api_key_rollup_monthly",
    "api_key_acl_rule",
    "api_key",
    "request_record",
];

const RETAINED_TABLES: &[&str] = &[
    "provider",
    "upstream_source",
    "model",
    "model_source_binding",
    "provider_api_key",
    "rate_card",
    "rate_card_version",
    "rate_card_price_band",
    "rate_card_price_item",
    "rate_card_tou_window",
    "model_rate_card_binding",
    "promotion",
    "manager_credential",
    "manager_totp_recovery_code",
    "manager_auth_instance",
    "request_patch_variant",
    "request_patch_rule",
];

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

#[derive(Debug, PartialEq, Eq)]
struct RetainedRowSnapshot {
    table: String,
    columns: Vec<String>,
    fingerprint: String,
}

fn open_sqlite(name: &str) -> (TempDir, SqliteConnection) {
    let directory = tempfile::tempdir().expect("temporary directory should create");
    let path = directory.path().join(name);
    let mut connection = SqliteConnection::establish(&path.to_string_lossy())
        .expect("SQLite connection should establish");
    connection
        .batch_execute("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
        .expect("SQLite pragmas should apply");
    (directory, connection)
}

fn record_archived(connection: &mut SqliteConnection) {
    for version in SQLITE_ARCHIVED {
        diesel::sql_query("INSERT OR IGNORE INTO __diesel_schema_migrations (version) VALUES (?)")
            .bind::<Text, _>(*version)
            .execute(connection)
            .expect("archived migration version should record");
    }
}

fn record_postgres_archived(connection: &mut PgConnection) {
    for version in POSTGRES_ARCHIVED {
        diesel::sql_query(
            "INSERT INTO __diesel_schema_migrations (version) VALUES ($1)
             ON CONFLICT (version) DO NOTHING",
        )
        .bind::<Text, _>(*version)
        .execute(connection)
        .expect("archived PostgreSQL migration version should record");
    }
}

fn migrate_to_before_r76(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_BASELINE)
        .expect("SQLite clean baseline should run");
    record_archived(connection);
    let mut pending = connection
        .pending_migrations(SQLITE_MIGRATIONS)
        .expect("SQLite migrations should load");
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 SQLite migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 SQLite migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R7.6 should run");
    r76
}

fn migrate_postgres_to_before_r76(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_archived(connection);
    let mut pending = connection
        .pending_migrations(POSTGRES_MIGRATIONS)
        .expect("PostgreSQL migrations should load");
    let r76_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R76_VERSION)
        .expect("R7.6 PostgreSQL migration should exist");
    let r76 = pending.remove(r76_index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R76_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R7.6 should run");
    r76
}

fn count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("count query should succeed")
        .count
}

fn scalar(connection: &mut SqliteConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("text query should succeed")
        .value
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count query should succeed")
        .count
}

fn postgres_scalar(connection: &mut PgConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("PostgreSQL text query should succeed")
        .value
}

fn sqlite_retained_snapshots(connection: &mut SqliteConnection) -> Vec<RetainedRowSnapshot> {
    RETAINED_TABLES
        .iter()
        .map(|table| {
            let columns = diesel::sql_query(format!(
                "SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"
            ))
            .load::<TextRow>(connection)
            .expect("SQLite retained-table columns should query")
            .into_iter()
            .map(|row| row.value)
            .collect::<Vec<_>>();
            let expression = columns
                .iter()
                .map(|column| format!("COALESCE(quote(\"{column}\"), '<NULL>')"))
                .collect::<Vec<_>>()
                .join(" || '|' || ");
            let fingerprint = scalar(
                connection,
                &format!("SELECT {expression} AS value FROM {table}"),
            );
            RetainedRowSnapshot {
                table: (*table).to_string(),
                columns,
                fingerprint,
            }
        })
        .collect()
}

fn sqlite_retained_snapshots_for_columns(
    connection: &mut SqliteConnection,
    expected: &[RetainedRowSnapshot],
) -> Vec<RetainedRowSnapshot> {
    expected
        .iter()
        .map(|snapshot| {
            let expression = snapshot
                .columns
                .iter()
                .map(|column| format!("COALESCE(quote(\"{column}\"), '<NULL>')"))
                .collect::<Vec<_>>()
                .join(" || '|' || ");
            RetainedRowSnapshot {
                table: snapshot.table.clone(),
                columns: snapshot.columns.clone(),
                fingerprint: scalar(
                    connection,
                    &format!("SELECT {expression} AS value FROM {}", snapshot.table),
                ),
            }
        })
        .collect()
}

fn postgres_retained_snapshots(connection: &mut PgConnection) -> Vec<RetainedRowSnapshot> {
    RETAINED_TABLES
        .iter()
        .map(|table| {
            let columns = diesel::sql_query(format!(
                "SELECT column_name::text AS value FROM information_schema.columns
                 WHERE table_schema=current_schema() AND table_name='{table}'
                 ORDER BY ordinal_position"
            ))
            .load::<TextRow>(connection)
            .expect("PostgreSQL retained-table columns should query")
            .into_iter()
            .map(|row| row.value)
            .collect::<Vec<_>>();
            let expression = columns
                .iter()
                .map(|column| format!("COALESCE(\"{column}\"::text, '<NULL>')"))
                .collect::<Vec<_>>()
                .join(" || '|' || ");
            let fingerprint = postgres_scalar(
                connection,
                &format!("SELECT {expression} AS value FROM {table}"),
            );
            RetainedRowSnapshot {
                table: (*table).to_string(),
                columns,
                fingerprint,
            }
        })
        .collect()
}

fn postgres_retained_snapshots_for_columns(
    connection: &mut PgConnection,
    expected: &[RetainedRowSnapshot],
) -> Vec<RetainedRowSnapshot> {
    expected
        .iter()
        .map(|snapshot| {
            let expression = snapshot
                .columns
                .iter()
                .map(|column| format!("COALESCE(\"{column}\"::text, '<NULL>')"))
                .collect::<Vec<_>>()
                .join(" || '|' || ");
            RetainedRowSnapshot {
                table: snapshot.table.clone(),
                columns: snapshot.columns.clone(),
                fingerprint: postgres_scalar(
                    connection,
                    &format!("SELECT {expression} AS value FROM {}", snapshot.table),
                ),
            }
        })
        .collect()
}

fn schema_inventory(connection: &mut SqliteConnection) -> Vec<String> {
    diesel::sql_query(
        "SELECT type || ':' || name || ':' || COALESCE(sql, '') AS value
         FROM sqlite_master
         WHERE name NOT LIKE 'sqlite_%' AND name <> '__diesel_schema_migrations'
         ORDER BY type, name",
    )
    .load::<TextRow>(connection)
    .expect("schema inventory should query")
    .into_iter()
    .map(|row| row.value)
    .collect()
}

fn insert_retained_and_reset_fixtures(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, created_at, updated_at
            ) VALUES (1, 'r76-provider', 'R7.6 provider', 'QUEUE', TRUE, 1, 1);
            INSERT INTO upstream_source (
                id, provider_id, profile_type, reported_cost_profile, base_url, use_proxy,
                chat_completions_enabled, embeddings_enabled, rerank_enabled,
                is_enabled, is_default, created_at, updated_at
            ) VALUES (5, 1, 'OPENAI_COMPATIBLE', 'NONE', 'https://r76.example/v1', FALSE,
                      TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1);
            INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, is_enabled, created_at, updated_at
            ) VALUES (2, 1, 'r76-model', 'r76-real-model', 'CHAT',
                      'EXPLICIT', TRUE, 1, 1);
            INSERT INTO model_source_binding
                (model_id, source_id, is_default, created_at, updated_at)
            VALUES (2, 5, TRUE, 1, 1);
            INSERT INTO provider_api_key (
                id, provider_id, description, key_prefix, key_last4,
                deleted_at, is_enabled, created_at, updated_at
            ) VALUES (6, 1, 'retained provider key tombstone', 'old', 'last', 1, FALSE, 1, 1);

            INSERT INTO request_patch_variant (
                id, source_id, model_id, suffix, enabled, expose_in_models,
                created_at, updated_at
            ) VALUES (14, 5, 2, NULL, TRUE, FALSE, 1, 1);
            INSERT INTO request_patch_rule (
                id, variant_id, placement, target, operation, value_json,
                created_at, updated_at
            ) VALUES (15, 14, 'BODY', '/temperature', 'SET', '0.5', 1, 1);

            INSERT INTO rate_card VALUES
                (7, 'R7.6 retained card', 'retained rate card', NULL,
                 'CHAT', 'USD', 'ACTIVE', 0, 1, 1);
            INSERT INTO rate_card_version VALUES
                (8, 7, 1, 'PUBLISHED', 0, 100, 1, 1);
            INSERT INTO rate_card_price_band VALUES (9, 8, 0, 1, 1);
            INSERT INTO rate_card_price_item VALUES
                (10, 9, 'request.count', 5, 1, 'UPSTREAM_DISPATCHED', 1, 1);
            INSERT INTO rate_card_tou_window VALUES
                (11, 8, 1, 0, 60, 1000000, 1, 1);
            INSERT INTO model_rate_card_binding VALUES (2, 7, 0, 1, 1);
            INSERT INTO promotion VALUES
                (12, 'R7.6 retained promotion', NULL, 'PROVIDER', 1, NULL,
                 900000, 1, 1000, 0, NULL, NULL, 1, 1);

            INSERT INTO manager_credential (
                manager_id, manager_subject, password_verifier, credential_epoch,
                created_at, updated_at
            ) VALUES (0, 'admin', 'retained-verifier', '{REQUEST_ID}', 1, 1);
            INSERT INTO manager_totp_recovery_code VALUES
                ('r760', 0, 'retained-code-verifier', 1);
            INSERT INTO manager_auth_instance (
                id, manager_id, manager_subject, current_refresh_jti,
                refresh_generation, session_version, signing_key_id, credential_epoch,
                created_at, last_rotated_at, idle_expires_at, absolute_expires_at
            ) VALUES (
                1, 0, 'admin', 'r76-refresh-jti', 1, 1, '{DIGEST}', '{REQUEST_ID}',
                1, 1, 2, 3
            );

            INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
            ) VALUES (3, 'r76-old-secret-hash', 'cyde', '0076', 'R7.6 old key', 'ALLOW', TRUE, 1, 1);
            INSERT INTO api_key_acl_rule (
                id, api_key_id, effect, scope, provider_id, model_id,
                priority, is_enabled, created_at, updated_at
            ) VALUES (4, 3, 'ALLOW', 'MODEL', 1, 2, 0, TRUE, 1, 1);
            INSERT INTO api_key_rollup_daily VALUES (3, 0, 1, 1, 0, 100, 1, 1);
            INSERT INTO api_key_rollup_monthly VALUES (3, 0, 1, 1, 0, 100, 1, 1);

            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, requested_model_name,
                provider_id, provider_key, provider_name,
                model_id, model_name, real_model_name, model_kind,
                source_id, source_profile_type, upstream_protocol,
                source_selection_reason, upstream_method, upstream_http_status,
                upstream_outcome, actual_response_mode, downstream_http_status,
                status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms,
                upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                first_token_after_ms, max_upstream_response_idle_ms
            ) VALUES (
                76, '{REQUEST_ID}', 3, 'R7.6 old key', 'cyde', '0076',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST', 'r76-model',
                1, 'r76-provider', 'R7.6 provider',
                2, 'r76-model', 'r76-real-model', 'CHAT',
                5, 'OPENAI_COMPATIBLE', 'OPENAI', 'protocol_match', 'POST', 200,
                'SUCCEEDED', 'NON_STREAMING', 200, 'SUCCESS',
                'downstream_send', 'headers_committed', 100, 110, 111, 10,
                1, 2, 3, 3, 4, 1
            );
            INSERT INTO usage_fact (
                request_record_id, schema_version, billability, completeness, finality,
                request_count_quantity, request_count_source
            ) VALUES (76, 1, 1, 1, 1, 1, 2);

            INSERT INTO request_diagnostic_event VALUES
                (7601, '{REQUEST_ID}', 76, 1, 'SOURCE', 'capability', 'SOURCE_SELECTED', 3, 1, 'event', FALSE, 5),
                (7602, '{REQUEST_ID}', 76, 2, 'API_KEY_ACL', 'authentication', 'ACL_ALLOWED', 3, 2, 'event', FALSE, 5),
                (7603, '{REQUEST_ID}', 76, 3, 'API_KEY_GOVERNANCE', 'governance', 'GOVERNANCE_ADMITTED', 3, 3, 'event', FALSE, 5),
                (7604, '{REQUEST_ID}', 76, 4, 'PROVIDER_KEY', 'materialize', 'PROVIDER_KEY_SELECTED', 3, 4, 'event', FALSE, 5),
                (7605, '{REQUEST_ID}', 76, 5, 'REQUEST_PATCH', 'patch', 'PATCH_EVALUATED', 3, 5, 'event', FALSE, 5),
                (7606, '{REQUEST_ID}', 76, 6, 'REQUEST_PATCH', 'patch', 'PATCH_LAYER', 3, 6, 'event', FALSE, 5),
                (7607, '{REQUEST_ID}', 76, 7, 'REQUEST_PATCH', 'patch', 'PATCH_RULE_APPLIED', 3, 7, 'event', FALSE, 5),
                (7608, '{REQUEST_ID}', 76, 8, 'REQUEST_PATCH', 'patch', 'PATCH_CONFLICT', 3, 8, 'event', FALSE, 5),
                (7609, '{REQUEST_ID}', 76, 9, 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 3, 9, 'event', FALSE, 5),
                (7610, '{REQUEST_ID}', 76, 10, 'TRANSFORM', 'transform', 'TRANSFORM_SEGMENT_SUMMARIZED', 3, 10, 'event', FALSE, 5),
                (7611, '{REQUEST_ID}', 76, 11, 'EVIDENCE', 'patch', 'COLLECTION_TRUNCATED', 3, 11, 'event', FALSE, 5),
                (7612, '{REQUEST_ID}', 76, 12, 'USAGE', 'upstream_response', 'USAGE_OBSERVATION_DEGRADED', 3, 12, 'event', FALSE, 5);
            INSERT INTO request_diagnostic_source VALUES
                (7601, TRUE, 'EXPLICIT', 'OPENAI', 'PROTOCOL_MATCH', NULL, 5, 1, 1, 1);
            INSERT INTO request_diagnostic_acl VALUES
                (7602, TRUE, 'RULE', 'ALLOW', 4, 'MODEL');
            INSERT INTO request_diagnostic_governance VALUES
                (7603, 'ADMITTED', NULL, NULL, NULL, NULL, NULL);
            INSERT INTO request_diagnostic_provider_key VALUES
                (7604, TRUE, 'QUEUE', 1, 1, NULL);
            INSERT INTO request_diagnostic_patch_evaluation VALUES
                (7605, 5, 2, NULL, NULL, NULL, TRUE, 1, 1, 0, 1, NULL);
            INSERT INTO request_diagnostic_patch_layer VALUES
                (7606, 14, 'MODEL_BASE', 'EFFECTIVE', 1, TRUE, FALSE);
            INSERT INTO request_diagnostic_patch_rule VALUES
                (7607, 'APPLIED', 14, 15, 'MODEL_BASE', 'BODY', '/temperature',
                 FALSE, 12, 'SET', 1, NULL);
            INSERT INTO request_diagnostic_patch_conflict VALUES
                (7608, 14, 15, 'MODEL_BASE', 14, 16, 'MODEL_BASE', 'BODY',
                 '/a', FALSE, 2, '/a/b', FALSE, 4, 'LOWER_ANCESTOR_OF_HIGHER');
            INSERT INTO request_diagnostic_transform_issue VALUES
                (7609, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE',
                 'CONTROLLED_LOSS_MAJOR', 'DROP', 'UNSUPPORTED_CONTENT', 1, 0, NULL);
            INSERT INTO request_diagnostic_transform_segment VALUES
                (7610, 'REQUEST', 1, 1, 0, 1, 0, 0, 0, 0, 0,
                 0, 0, 0, 1, 0, 0, 0, 'CONTROLLED_LOSS_MAJOR');
            INSERT INTO request_diagnostic_truncation VALUES
                (7611, 128, 12, 11, 1, 1, 0, 0);
            INSERT INTO request_diagnostic_usage VALUES
                (7612, 'MALFORMED_VALUE', 1);

            INSERT INTO request_artifact (
                request_record_id, artifact_kind, capture_outcome, partial_reason,
                failure_code, body_representation, storage_format, content_type,
                content_encoding, original_size_bytes, stored_size_bytes,
                content_sha256, object_sha256, storage_backend, object_key,
                object_state, captured_at, object_state_updated_at, last_verified_at
            ) VALUES (
                76, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL, NULL,
                'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
                0, 20, '{DIGEST}', '{DIGEST}', 'LOCAL', '{OBJECT_KEY}',
                'PRESENT', 105, 105, NULL
            );
            INSERT INTO request_evidence_envelope_receipt VALUES
                ('{REQUEST_ID}', 76, 10, '{DIGEST}', 12, 1, TRUE, 111);
            INSERT INTO metric_ingested_request_record VALUES (76, 100, 110, 112);
            INSERT INTO metric_request_rollup_minute (
                bucket_start_ms, scope_type, scope_id, scope_label,
                request_count, success_count, error_count, cancelled_count,
                time_to_first_response_body_sum_ms, time_to_first_response_body_count,
                ttft_sum_ms, ttft_count, total_latency_sum_ms, total_latency_count,
                token_uncached_input_sum, token_uncached_input_known_count,
                token_cache_write_sum, token_cache_write_known_count,
                token_cache_read_sum, token_cache_read_known_count,
                token_output_sum, token_output_known_count,
                request_meter_sum, request_meter_known_count,
                image_input_count_sum, image_input_count_known_count,
                image_output_count_sum, image_output_count_known_count,
                reasoning_output_tokens_sum, reasoning_output_tokens_known_count,
                image_input_tokens_sum, image_input_tokens_known_count,
                image_output_tokens_sum, image_output_tokens_known_count,
                usage_fact_count, usage_complete_count, usage_partial_count,
                usage_non_final_count, token_usage_gap_count, created_at, updated_at
            ) VALUES (
                0, 'global', 'global', NULL, 1, 1, 0, 0,
                0, 0, 0, 0, 10, 1,
                0, 0, 0, 0, 0, 0, 0, 0, 1, 1,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                1, 1, 0, 0, 0, 1, 1
            );
            INSERT INTO metric_http_status_rollup_minute VALUES
                (0, 'global', 'global', 200, 1, 1, 1);

            INSERT INTO cost_fact (
                id, request_record_id, revision, trigger, status,
                schema_version, engine_version, input_fingerprint, created_at
            ) VALUES (76, 76, 1, 'INITIAL', 'NOT_BILLABLE', 1, 1, '{DIGEST}', 112);
            INSERT INTO cost_fact_line VALUES (
                76, 0, 'request.count', 1, 'DERIVED_EXACT', 0, FALSE,
                5, 1, 'UPSTREAM_DISPATCHED', TRUE,
                NULL, NULL, NULL, 1000000, 1000000, 'USD', 5
            );
            INSERT INTO cost_fact_issue VALUES
                (76, 0, 'MISSING_USAGE', 'token.output', NULL, 'safe');
            INSERT INTO reported_cost_evidence (
                request_record_id, profile, state, details_truncated, observed_at
            ) VALUES (76, 'NONE', 'ABSENT', FALSE, 112);

            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, upstream_outcome, actual_response_mode,
                downstream_http_status, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                77, '{PROJECTION_REQUEST_ID}', 3, 'R7.6 old key', 'cyde', '0076',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                'NOT_DISPATCHED', 'NON_STREAMING', 200, 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 201, 202, 1
            );
            INSERT INTO cost_analysis_request_projection (
                request_record_id, projection_epoch, source_fingerprint,
                source_cost_fact_revision, source_changed_at, projected_at,
                request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                downstream_protocol, request_status, upstream_dispatched,
                received_at, completed_at, cost_event_at,
                reported_profile, reported_state
            ) VALUES (
                77, 1, '{DIGEST}', 0, 202, 203,
                '{PROJECTION_REQUEST_ID}', 3, 'R7.6 old key', 'cyde', '0076',
                'OPENAI', 'SUCCESS', FALSE, 200, 201, 200, 'NONE', 'ABSENT'
            );
            INSERT INTO cost_analysis_gap_projection VALUES
                (77, 0, 1, 0, 'RATING_EVIDENCE_MISSING', NULL, NULL, 'safe');
            "#
        ))
        .expect("pre-R7.6 retained/reset fixtures should insert");
}

fn assert_r76_schema(connection: &mut SqliteConnection) {
    for table in [
        "request_diagnostic_billing",
        "credit_account",
        "credit_transaction",
        "credit_operation_receipt",
        "credit_balance_projection",
        "credit_settlement",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_source_state",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        assert_eq!(
            count(
                connection,
                &format!(
                    "SELECT CAST(COUNT(*) AS BIGINT) AS count FROM sqlite_master
                     WHERE type='table' AND name='{table}'"
                ),
            ),
            1,
            "{table} should exist",
        );
    }
    let cost_fact_sql = scalar(
        connection,
        "SELECT sql AS value FROM sqlite_master WHERE type='table' AND name='cost_fact'",
    );
    assert!(cost_fact_sql.contains("request_record_id BIGINT NOT NULL UNIQUE"));
    assert!(cost_fact_sql.contains("billing_mode"));
    assert!(cost_fact_sql.contains("non_billable_reason"));
    assert!(!cost_fact_sql.contains(" revision "));
    let cycle_sql = scalar(
        connection,
        "SELECT sql AS value FROM sqlite_master WHERE type='table' AND name='credit_replenishment_cycle'",
    );
    assert!(cycle_sql.contains("balance_before_picos BIGINT NOT NULL"));
    assert!(cycle_sql.contains("balance_after_picos BIGINT NOT NULL"));
    assert!(!cost_fact_sql.contains(" trigger "));
    let projection_sql = scalar(
        connection,
        "SELECT sql AS value FROM sqlite_master
         WHERE type='table' AND name='cost_analysis_request_projection'",
    );
    assert!(!projection_sql.contains("source_cost_fact_revision"));
    assert_eq!(
        count(
            connection,
            "SELECT CAST(COUNT(*) AS BIGINT) AS count FROM sqlite_master
             WHERE type='trigger' AND name IN (
                'cost_fact_reject_update', 'cost_fact_reject_delete',
                'cost_fact_line_reject_update', 'cost_fact_line_reject_delete',
                'cost_fact_issue_reject_update', 'cost_fact_issue_reject_delete',
                'reported_cost_evidence_reject_update', 'reported_cost_evidence_reject_delete',
                'credit_transaction_reject_update', 'credit_transaction_reject_delete',
                'credit_operation_receipt_reject_update', 'credit_operation_receipt_reject_delete',
                'credit_settlement_reject_update', 'credit_settlement_reject_delete',
                'credit_plan_version_reject_update', 'credit_plan_version_reject_delete',
                'credit_cycle_reject_update', 'credit_cycle_reject_delete',
                'fx_observation_reject_update', 'fx_observation_reject_delete',
                'fx_fact_reject_update', 'fx_fact_reject_delete'
             )",
        ),
        22,
    );
    assert_eq!(
        count(
            connection,
            "SELECT CAST(COUNT(*) AS BIGINT) AS count FROM pragma_foreign_key_check",
        ),
        0,
    );
}

fn assert_sqlite_reset_and_retained(connection: &mut SqliteConnection) {
    for table in RESET_TABLES {
        assert_eq!(
            count(
                connection,
                &format!("SELECT CAST(COUNT(*) AS BIGINT) AS count FROM {table}"),
            ),
            0,
            "R7.6 must reset SQLite {table}",
        );
    }
    assert_eq!(
        count(
            connection,
            "SELECT CAST(COUNT(*) AS BIGINT) AS count
             FROM cost_analysis_projection_state
             WHERE id=1 AND active_epoch=1 AND mode='READY' AND health='HEALTHY'",
        ),
        1,
    );
    for table in RETAINED_TABLES {
        assert_eq!(
            count(
                connection,
                &format!("SELECT CAST(COUNT(*) AS BIGINT) AS count FROM {table}"),
            ),
            1,
            "R7.6 must retain SQLite {table}",
        );
    }
    assert_eq!(
        scalar(connection, "SELECT name AS value FROM provider WHERE id=1",),
        "R7.6 provider",
    );
    assert_eq!(
        scalar(
            connection,
            "SELECT billing_mode AS value FROM model WHERE id=2",
        ),
        "METERED",
    );
    assert_eq!(
        scalar(
            connection,
            "SELECT password_verifier AS value FROM manager_credential WHERE manager_id=0",
        ),
        "retained-verifier",
    );
}

fn assert_postgres_r76_schema(connection: &mut PgConnection) {
    for table in [
        "request_diagnostic_billing",
        "credit_account",
        "credit_transaction",
        "credit_operation_receipt",
        "credit_balance_projection",
        "credit_settlement",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_source_state",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.tables
                     WHERE table_schema=current_schema() AND table_name='{table}'"
                ),
            ),
            1,
            "PostgreSQL table {table} should exist",
        );
    }
    for enum_name in [
        "billing_mode_enum",
        "account_currency_enum",
        "credit_transaction_kind_enum",
        "credit_settlement_status_enum",
        "fx_rate_provider_enum",
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM pg_type
                     WHERE typname='{enum_name}'"
                ),
            ),
            1,
            "PostgreSQL enum {enum_name} should exist",
        );
    }
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema=current_schema() AND table_name='cost_fact'
               AND column_name IN ('revision', 'trigger', 'reason')",
        ),
        0,
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM pg_trigger
             WHERE NOT tgisinternal AND tgname IN (
                'cost_fact_reject_mutation', 'cost_fact_line_reject_mutation',
                'cost_fact_issue_reject_mutation', 'reported_cost_evidence_reject_mutation',
                'credit_transaction_reject_mutation',
                'credit_operation_receipt_reject_mutation',
                'credit_settlement_reject_mutation', 'credit_plan_version_reject_mutation',
                'credit_cycle_reject_mutation', 'fx_observation_reject_mutation',
                'fx_fact_reject_mutation'
             )",
        ),
        11,
    );
}

fn assert_postgres_reset_and_retained(connection: &mut PgConnection) {
    for table in RESET_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            0,
            "R7.6 must reset PostgreSQL {table}",
        );
    }
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_projection_state
             WHERE id=1 AND active_epoch=1 AND mode='READY' AND health='HEALTHY'",
        ),
        1,
    );
    for table in RETAINED_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "R7.6 must retain PostgreSQL {table}",
        );
    }
    assert_eq!(
        postgres_scalar(
            connection,
            "SELECT name::text AS value FROM provider WHERE id=1",
        ),
        "R7.6 provider",
    );
    assert_eq!(
        postgres_scalar(
            connection,
            "SELECT billing_mode::text AS value FROM model WHERE id=2",
        ),
        "METERED",
    );
    assert_eq!(
        postgres_scalar(
            connection,
            "SELECT password_verifier::text AS value FROM manager_credential WHERE manager_id=0",
        ),
        "retained-verifier",
    );
}

fn assert_sqlite_initial_r76_state(connection: &mut SqliteConnection) {
    for table in [
        "credit_account",
        "credit_transaction",
        "credit_operation_receipt",
        "credit_balance_projection",
        "credit_settlement",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        assert_eq!(
            count(
                connection,
                &format!("SELECT CAST(COUNT(*) AS BIGINT) AS count FROM {table}"),
            ),
            0,
            "clean R7.6 SQLite {table} should be empty",
        );
    }
    assert_eq!(
        count(
            connection,
            "SELECT CAST(COUNT(*) AS BIGINT) AS count FROM fx_rate_source_state
             WHERE id=1 AND automatic_enabled=TRUE AND active_provider='ECB'
               AND pending_provider IS NULL AND manual_override=FALSE AND revision=0
               AND last_attempt_at IS NULL AND last_success_at IS NULL
               AND last_error_code IS NULL AND updated_at=0",
        ),
        1,
    );
}

fn assert_postgres_initial_r76_state(connection: &mut PgConnection) {
    for table in [
        "credit_account",
        "credit_transaction",
        "credit_operation_receipt",
        "credit_balance_projection",
        "credit_settlement",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "clean R7.6 PostgreSQL {table} should be empty",
        );
    }
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM fx_rate_source_state
             WHERE id=1 AND automatic_enabled=TRUE AND active_provider='ECB'
               AND pending_provider IS NULL AND manual_override=FALSE AND revision=0
               AND last_attempt_at IS NULL AND last_success_at IS NULL
               AND last_error_code IS NULL AND updated_at=0",
        ),
        1,
    );
}

fn seed_r76_constraint_fixture(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
            ) VALUES (30, 'new-r76-hash', 'cyde', '0030', 'new key', 'ALLOW', TRUE, 2, 2);
            INSERT INTO credit_account (
                id, api_key_id, currency, status, revision, created_at, updated_at
            ) VALUES (31, 30, 'USD', 'OPEN', 2, 2, 2);
            INSERT INTO credit_replenishment_plan (
                id, credit_account_id, revision, enabled, next_scheduled_at,
                created_at, updated_at
            ) VALUES (34, 31, 1, TRUE, 1000, 2, 2);
            INSERT INTO credit_replenishment_plan_version (
                id, plan_id, version, mode, amount_picos, cap_amount_picos,
                interval_kind, timezone, effective_from, created_at
            ) VALUES (35, 34, 1, 'FIXED_GRANT', 10, 100, 'DAILY', 'UTC', 2, 2);
            INSERT INTO credit_replenishment_cycle (
                id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                balance_before_picos, balance_after_picos, granted_amount_picos, created_at
            ) VALUES (36, 34, 35, 'DAILY:2030-01-01', 1000, 1000, 1010, 10, 2);

            INSERT INTO fx_rate_observation (
                id, kind, provider, provider_date, published_at, fetched_at,
                effective_at, server_local_date, fingerprint, raw_sha256,
                manual_reason, created_at
            ) VALUES (
                40, 'AUTOMATIC', 'ECB', '2030-01-01', 2, 2, 2,
                '2030-01-01', '{DIGEST}', '{DIGEST}', NULL, 2
            );
            INSERT INTO fx_rate_fact (
                id, observation_id, base_currency, quote_currency,
                rate_numerator, rate_denominator, derivation,
                parent_fact_id_a, parent_fact_id_b, provider_date,
                published_at, effective_at, fingerprint, created_at
            ) VALUES (
                41, 40, 'USD', 'CNY', 7, 1, 'DIRECT', NULL, NULL,
                '2030-01-01', 2, 2,
                'abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789', 2
            );

            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, provider_id, provider_key, provider_name,
                model_id, model_name, real_model_name, model_kind,
                source_id, source_profile_type, upstream_protocol,
                source_selection_reason, upstream_method, upstream_http_status,
                upstream_outcome, actual_response_mode, downstream_http_status,
                status, terminal_stage, visibility, received_at, completed_at,
                persisted_at, total_duration_ms, upstream_request_sent_after_ms
            ) VALUES (
                50, '76a60000-0000-4000-8000-000000000050', 30,
                'new key', 'cyde', '0030', 'GENERATION', 'OPENAI',
                'NON_STREAMING', 'POST', 1, 'r76-provider', 'R7.6 provider',
                2, 'r76-model', 'r76-real-model', 'CHAT', 5,
                'OPENAI_COMPATIBLE', 'OPENAI', 'protocol_match', 'POST', 200,
                'SUCCEEDED', 'NON_STREAMING', 200, 'SUCCESS',
                'downstream_send', 'headers_committed', 2, 3, 4, 1, 1
            );
            INSERT INTO cost_fact (
                id, request_record_id, billing_mode, non_billable_reason, status,
                pricing_at, schema_version, engine_version, input_fingerprint,
                version_currency_code, calculated_currency_code,
                calculated_amount_picos, created_at
            ) VALUES (
                51, 50, 'METERED', NULL, 'RATED', 2, 2, 1, '{DIGEST}',
                'USD', 'USD', 100, 4
            );
            INSERT INTO credit_transaction (
                id, credit_account_id, kind, amount_picos, operation_id, reason,
                request_record_id, replenishment_cycle_id, created_at
            ) VALUES
                (32, 31, 'MANUAL_ADD', 1000,
                 '00000000-0000-4000-8000-000000000076', 'migration test',
                 NULL, NULL, 2),
                (52, 31, 'COST_DEBIT', -700, NULL, NULL, 50, NULL, 4);
            INSERT INTO credit_operation_receipt (
                operation_id, credit_account_id, operation, amount_micros, reason,
                payload_fingerprint, credit_transaction_id,
                resulting_available_amount_picos, projection_revision, created_at
            ) VALUES (
                '00000000-0000-4000-8000-000000000076', 31, 'ADD', 1,
                'migration test', '{DIGEST}', 32, 1000, 1, 2
            );
            INSERT INTO credit_balance_projection (
                credit_account_id, revision, available_amount_picos,
                consumed_amount_picos, unknown_exposure_count,
                last_transaction_id, updated_at
            ) VALUES (31, 2, 300, 700, 0, 52, 4);
            INSERT INTO credit_settlement (
                id, request_record_id, cost_fact_id, credit_account_id,
                fx_rate_fact_id, status, source_currency, source_amount_picos,
                account_currency, converted_amount_picos, credit_transaction_id,
                unknown_exposure_delta, failure_reason, created_at
            ) VALUES (
                53, 50, 51, 31, 41, 'SETTLED', 'USD', 100,
                'USD', 700, 52, 0, NULL, 4
            );
            "#
        ))
        .expect("valid R7.6 constraint fixture should insert");
}

fn assert_r76_constraints(connection: &mut impl SimpleConnection) {
    for (label, sql) in [
        (
            "account currency",
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
             ) VALUES (61, 'invalid-currency-key', 'cyde', '0061', 'invalid', 'ALLOW', TRUE, 2, 2);
             INSERT INTO credit_account (
                id, api_key_id, currency, status, revision, created_at, updated_at
             ) VALUES (62, 61, 'EUR', 'OPEN', 0, 2, 2);",
        ),
        (
            "model billing mode",
            "UPDATE model SET billing_mode='LEGACY' WHERE id=2",
        ),
        (
            "FX source singleton",
            "INSERT INTO fx_rate_source_state VALUES
             (2, TRUE, 'ECB', NULL, FALSE, 0, NULL, NULL, NULL, 2)",
        ),
        (
            "operation idempotency",
            "INSERT INTO credit_transaction (
                id, credit_account_id, kind, amount_picos, operation_id, reason,
                request_record_id, replenishment_cycle_id, created_at
             ) VALUES (
                63, 31, 'MANUAL_ADD', 1,
                '00000000-0000-4000-8000-000000000076', 'duplicate',
                NULL, NULL, 3
             )",
        ),
        (
            "cycle idempotency",
            "INSERT INTO credit_replenishment_cycle (
                id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                balance_before_picos, balance_after_picos, granted_amount_picos, created_at
             ) VALUES (64, 34, 35, 'DAILY:2030-01-01', 1000, 1, 1, 0, 3)",
        ),
        (
            "request settlement uniqueness",
            "INSERT INTO credit_settlement (
                id, request_record_id, cost_fact_id, credit_account_id,
                fx_rate_fact_id, status, source_currency, source_amount_picos,
                account_currency, converted_amount_picos, credit_transaction_id,
                unknown_exposure_delta, failure_reason, created_at
             ) VALUES (
                65, 50, 51, 31, 41, 'UNSETTLED', NULL, NULL,
                'USD', NULL, NULL, 1, 'UNRATED', 5
             )",
        ),
        (
            "append-only CostFact",
            "UPDATE cost_fact SET status='UNRATED' WHERE id=51",
        ),
        (
            "append-only credit transaction",
            "UPDATE credit_transaction SET amount_picos=2 WHERE id=32",
        ),
        (
            "append-only credit operation receipt",
            "UPDATE credit_operation_receipt SET reason='changed' WHERE credit_transaction_id=32",
        ),
        (
            "append-only settlement",
            "DELETE FROM credit_settlement WHERE id=53",
        ),
        (
            "append-only plan version",
            "UPDATE credit_replenishment_plan_version SET timezone='Asia/Shanghai' WHERE id=35",
        ),
        (
            "append-only replenishment cycle",
            "DELETE FROM credit_replenishment_cycle WHERE id=36",
        ),
        (
            "append-only FX observation",
            "UPDATE fx_rate_observation SET fetched_at=3 WHERE id=40",
        ),
        (
            "append-only FX fact",
            "DELETE FROM fx_rate_fact WHERE id=41",
        ),
    ] {
        assert!(
            connection.batch_execute(sql).is_err(),
            "R7.6 must reject invalid {label}",
        );
    }
}

#[test]
fn r76_paired_sql_pins_explicit_reset_retain_and_append_only_contracts() {
    for table in RESET_TABLES
        .iter()
        .copied()
        .chain(["cost_analysis_projection_state"])
    {
        assert!(
            SQLITE_R76_UP.contains(&format!("DELETE FROM {table};"))
                || SQLITE_R76_UP.contains(&format!("DROP TABLE {table};")),
            "SQLite reset must explicitly name {table}",
        );
        assert!(
            POSTGRES_R76_UP.contains(&format!("    {table},"))
                || POSTGRES_R76_UP.contains(&format!("    {table}\n"))
                || POSTGRES_R76_UP.contains(&format!("DROP TABLE {table};")),
            "PostgreSQL reset must explicitly name {table}",
        );
    }

    for table in RETAINED_TABLES {
        assert!(!SQLITE_R76_UP.contains(&format!("DELETE FROM {table};")));
        assert!(!SQLITE_R76_UP.contains(&format!("DROP TABLE {table};")));
        assert!(!POSTGRES_R76_UP.contains(&format!("    {table},")));
        assert!(!POSTGRES_R76_UP.contains(&format!("DROP TABLE {table};")));
    }

    for table in [
        "request_diagnostic_billing",
        "credit_account",
        "credit_transaction",
        "credit_operation_receipt",
        "credit_balance_projection",
        "credit_settlement",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_source_state",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        let create = format!("CREATE TABLE {table} (");
        assert!(SQLITE_R76_UP.contains(&create), "SQLite lacks {table}");
        assert!(
            POSTGRES_R76_UP.contains(&create),
            "PostgreSQL lacks {table}"
        );
    }
    for sql in [SQLITE_R76_UP, POSTGRES_R76_UP] {
        assert!(sql.contains("balance_before_picos BIGINT NOT NULL"));
        assert!(sql.contains("balance_after_picos BIGINT NOT NULL"));
        assert!(sql.contains("request_record_id BIGINT NOT NULL UNIQUE"));
        assert!(sql.contains("billing_mode"));
        assert!(sql.contains("non_billable_reason"));
        assert!(!sql.contains("source_cost_fact_revision"));
        let lower = sql.to_ascii_lowercase();
        for forbidden in [
            "delete_object",
            "remove_file",
            "aws_s3",
            "s3://",
            "artifact-root",
        ] {
            assert!(
                !lower.contains(forbidden),
                "migration SQL must not delete Local/S3 object bytes via {forbidden}",
            );
        }
    }
    for enum_name in [
        "billing_mode_enum",
        "account_currency_enum",
        "cost_non_billable_reason_enum",
        "credit_account_status_enum",
        "credit_transaction_kind_enum",
        "credit_settlement_status_enum",
        "credit_replenishment_mode_enum",
        "credit_replenishment_interval_enum",
        "fx_observation_kind_enum",
        "fx_rate_provider_enum",
        "fx_rate_derivation_enum",
    ] {
        assert!(
            POSTGRES_R76_UP.contains(&format!("CREATE TYPE {enum_name} AS ENUM")),
            "PostgreSQL must use a native enum for {enum_name}",
        );
    }
}

#[test]
fn sqlite_r76_clean_and_populated_cutover_and_up_down_up_are_equivalent() {
    let (_clean_dir, mut clean) = open_sqlite("r76-clean.sqlite");
    let clean_r76 = migrate_to_before_r76(&mut clean);
    clean
        .run_migrations(&[clean_r76])
        .expect("clean R7.6 migration should run");
    assert_r76_schema(&mut clean);
    assert_sqlite_initial_r76_state(&mut clean);

    let (populated_dir, mut populated) = open_sqlite("r76-populated.sqlite");
    let populated_r76 = migrate_to_before_r76(&mut populated);
    insert_retained_and_reset_fixtures(&mut populated);
    let retained_before = sqlite_retained_snapshots(&mut populated);
    let artifact_path = populated_dir.path().join("artifact-root").join(OBJECT_KEY);
    fs::create_dir_all(
        artifact_path
            .parent()
            .expect("artifact path should have parent"),
    )
    .expect("Local artifact directory should create");
    fs::write(&artifact_path, OBJECT_BYTES).expect("Local artifact bytes should write");
    populated
        .run_migrations(&[populated_r76])
        .expect("populated R7.6 migration should run");

    assert_sqlite_reset_and_retained(&mut populated);
    assert_eq!(
        sqlite_retained_snapshots_for_columns(&mut populated, &retained_before),
        retained_before,
        "R7.6 must preserve every pre-existing column of every retained SQLite fixture row",
    );
    assert_r76_schema(&mut populated);
    assert_eq!(
        fs::read(&artifact_path).expect("Local artifact should remain reachable by object path"),
        OBJECT_BYTES,
    );
    seed_r76_constraint_fixture(&mut populated);
    assert_r76_constraints(&mut populated);

    let final_schema = schema_inventory(&mut populated);
    populated
        .revert_last_migration(SQLITE_MIGRATIONS)
        .expect("R7.6 down migration should revert schema only");
    assert_eq!(
        count(
            &mut populated,
            "SELECT COUNT(*) AS count FROM api_key WHERE id=3",
        ),
        0,
        "down migration must not claim to restore the pre-cutover API key",
    );
    assert_eq!(
        fs::read(&artifact_path).expect("down migration must not delete Local artifact bytes"),
        OBJECT_BYTES,
    );
    let mut pending = populated
        .pending_migrations(SQLITE_MIGRATIONS)
        .expect("migrations after R7.6 down should load");
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 SQLite migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 SQLite migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    assert!(
        pending.is_empty(),
        "only R7.6, R5.1, and R5.2 should be pending",
    );
    populated
        .run_migration(r76.as_ref())
        .expect("R7.6 should apply again after down");
    assert_eq!(schema_inventory(&mut populated), final_schema);
    assert_eq!(
        count(&mut populated, "SELECT COUNT(*) AS count FROM api_key"),
        0
    );
    assert_eq!(
        fs::read(&artifact_path).expect("up-down-up must not delete Local artifact bytes"),
        OBJECT_BYTES,
    );
}

#[test]
#[ignore = "requires destructive dedicated PostgreSQL 17 CYDER_R76_POSTGRES_MIGRATION_TEST_URL database"]
fn postgres17_r76_clean_populated_up_down_up_and_constraint_contract() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated R7.6 PostgreSQL database should connect");
    let database_name =
        postgres_scalar(&mut connection, "SELECT current_database()::text AS value");
    assert_eq!(database_name, POSTGRES_DATABASE);
    let version = postgres_scalar(
        &mut connection,
        "SELECT current_setting('server_version_num')::text AS value",
    )
    .parse::<u32>()
    .expect("PostgreSQL version should be numeric");
    assert_eq!(version / 10_000, 17, "R7.6 destructive test requires PG17");

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("clean PostgreSQL schema should reset");
    let clean_r76 = migrate_postgres_to_before_r76(&mut connection);
    connection
        .run_migration(clean_r76.as_ref())
        .expect("clean PostgreSQL R7.6 migration should run");
    assert_postgres_r76_schema(&mut connection);
    assert_postgres_initial_r76_state(&mut connection);
    connection
        .revert_last_migration(POSTGRES_MIGRATIONS)
        .expect("clean PostgreSQL R7.6 down should run");
    connection
        .run_migration(clean_r76.as_ref())
        .expect("clean PostgreSQL R7.6 up-down-up should run");
    assert_postgres_r76_schema(&mut connection);
    assert_postgres_initial_r76_state(&mut connection);

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("populated PostgreSQL schema should reset");
    let populated_r76 = migrate_postgres_to_before_r76(&mut connection);
    insert_retained_and_reset_fixtures(&mut connection);
    let retained_before = postgres_retained_snapshots(&mut connection);
    connection
        .run_migration(populated_r76.as_ref())
        .expect("populated PostgreSQL R7.6 migration should run");
    assert_postgres_r76_schema(&mut connection);
    assert_postgres_reset_and_retained(&mut connection);
    assert_eq!(
        postgres_retained_snapshots_for_columns(&mut connection, &retained_before),
        retained_before,
        "R7.6 must preserve every pre-existing column of every retained PostgreSQL fixture row",
    );
    seed_r76_constraint_fixture(&mut connection);
    assert_r76_constraints(&mut connection);

    connection
        .revert_last_migration(POSTGRES_MIGRATIONS)
        .expect("populated PostgreSQL R7.6 down should run");
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM api_key WHERE id=3",
        ),
        0,
        "PostgreSQL down must not claim to restore the pre-cutover API key",
    );
    connection
        .run_pending_migrations(POSTGRES_MIGRATIONS)
        .expect("populated PostgreSQL R7.6 should apply again after down");
    assert_postgres_r76_schema(&mut connection);
    assert_eq!(
        postgres_count(&mut connection, "SELECT COUNT(*) AS count FROM api_key"),
        0,
    );

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should be cleaned after the destructive test");
}
