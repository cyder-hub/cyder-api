use std::env;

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
const R74_VERSION: &str = "20260824090000";
const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r74_migration_test";
const REQUEST_ID: &str = "74a40000-0000-4000-8000-000000000074";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OBJECT_DIGEST: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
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
const NEW_TABLES: &[&str] = &[
    "promotion",
    "cost_fact",
    "cost_fact_line",
    "cost_fact_issue",
    "reported_cost_evidence",
];
const RESET_TABLES: &[&str] = &[
    "request_diagnostic_source",
    "request_diagnostic_acl",
    "request_diagnostic_governance",
    "request_diagnostic_provider_key",
    "request_diagnostic_patch_evaluation",
    "request_diagnostic_patch_layer",
    "request_diagnostic_patch_rule",
    "request_diagnostic_patch_conflict",
    "request_diagnostic_transform_segment",
    "request_diagnostic_transform_issue",
    "request_diagnostic_truncation",
    "request_diagnostic_usage",
    "request_artifact",
    "request_evidence_envelope_receipt",
    "request_diagnostic_event",
    "usage_fact",
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_http_status_rollup_minute",
    "request_record",
    "api_key_rollup_daily",
    "api_key_rollup_monthly",
];
const RETAINED_TABLES: &[&str] = &[
    "provider",
    "upstream_source",
    "model",
    "model_source_binding",
    "api_key",
    "api_key_acl_rule",
    "request_patch_variant",
    "request_patch_rule",
    "rate_card",
    "rate_card_version",
    "rate_card_price_band",
    "rate_card_price_item",
    "rate_card_tou_window",
    "model_rate_card_binding",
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

fn open_sqlite(file_name: &str) -> (TempDir, SqliteConnection) {
    let directory = tempfile::tempdir().expect("temporary directory should create");
    let path = directory.path().join(file_name);
    let mut connection = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    connection
        .batch_execute("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
        .unwrap();
    (directory, connection)
}

fn record_sqlite_versions(connection: &mut SqliteConnection) {
    for version in SQLITE_ARCHIVED {
        diesel::sql_query("INSERT OR IGNORE INTO __diesel_schema_migrations (version) VALUES (?)")
            .bind::<Text, _>(*version)
            .execute(connection)
            .unwrap();
    }
}

fn record_postgres_versions(connection: &mut PgConnection) {
    for version in POSTGRES_ARCHIVED {
        diesel::sql_query(
            "INSERT INTO __diesel_schema_migrations (version) VALUES ($1)
             ON CONFLICT (version) DO NOTHING",
        )
        .bind::<Text, _>(*version)
        .execute(connection)
        .unwrap();
    }
}

fn sqlite_to_r73(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection.run_pending_migrations(SQLITE_BASELINE).unwrap();
    record_sqlite_versions(connection);
    let mut pending = connection.pending_migrations(SQLITE_MIGRATIONS).unwrap();
    let r74_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R74_VERSION)
        .expect("R7.4 SQLite migration should exist");
    let r74 = pending.remove(r74_index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R74_VERSION);
    connection.run_migrations(&pending).unwrap();
    r74
}

fn postgres_to_r73(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .unwrap();
    record_postgres_versions(connection);
    let mut pending = connection.pending_migrations(POSTGRES_MIGRATIONS).unwrap();
    let r74_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R74_VERSION)
        .expect("R7.4 PostgreSQL migration should exist");
    let r74 = pending.remove(r74_index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R74_VERSION);
    connection.run_migrations(&pending).unwrap();
    r74
}

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn seed_pre_r74_sql() -> String {
    format!(
        r#"
        INSERT INTO provider (
            id, provider_key, name, provider_api_key_mode,
            is_enabled, created_at, updated_at
        ) VALUES (74, 'r74-provider', 'R7.4 Provider', 'QUEUE', TRUE, 1, 1);
        INSERT INTO upstream_source (
            id, provider_id, profile_type, base_url, use_proxy,
            chat_completions_enabled, embeddings_enabled, rerank_enabled,
            is_enabled, is_default, created_at, updated_at
        ) VALUES (75, 74, 'OPENAI_COMPATIBLE', 'https://r74.example/v1', FALSE,
                  TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1);
        INSERT INTO model (
            id, provider_id, model_name, real_model_name, model_kind,
            source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (76, 74, 'r74-model', 'r74-real-model', 'CHAT',
                  'EXPLICIT', TRUE, 1, 1);
        INSERT INTO model_source_binding
            (model_id, source_id, is_default, created_at, updated_at)
        VALUES (76, 75, TRUE, 1, 1);
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (77, 'r74-hash', 'cyde', 'last', 'R7.4 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO api_key_acl_rule (
            id, api_key_id, effect, scope, provider_id, model_id,
            priority, is_enabled, created_at, updated_at
        ) VALUES (78, 77, 'ALLOW', 'MODEL', 74, 76, 0, TRUE, 1, 1);
        INSERT INTO request_patch_variant (
            id, source_id, model_id, suffix, enabled, expose_in_models,
            created_at, updated_at
        ) VALUES (79, 75, 76, NULL, TRUE, FALSE, 1, 1);
        INSERT INTO request_patch_rule (
            id, variant_id, placement, target, operation, value_json,
            created_at, updated_at
        ) VALUES (80, 79, 'BODY', '/temperature', 'SET', '0.5', 1, 1);

        INSERT INTO rate_card VALUES
            (81, 'R7.4 retained card', 'r7.4 retained card', NULL,
             'CHAT', 'USD', 'ACTIVE', 0, 1, 1);
        INSERT INTO rate_card_version VALUES
            (82, 81, 1, 'PUBLISHED', 0, 100, 1, 1);
        INSERT INTO rate_card_price_band VALUES (83, 82, 0, 1, 1);
        INSERT INTO rate_card_price_item VALUES
            (84, 83, 'request.count', 5, 1, 'UPSTREAM_DISPATCHED', 1, 1);
        INSERT INTO rate_card_tou_window VALUES
            (85, 82, 1, 0, 60, 1000000, 1, 1);
        INSERT INTO model_rate_card_binding VALUES (76, 81, 0, 1, 1);

        INSERT INTO api_key_rollup_daily VALUES (77, 0, 1, 1, 0, 100, 1, 1);
        INSERT INTO api_key_rollup_monthly VALUES (77, 0, 1, 1, 0, 100, 1, 1);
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
            74, '{REQUEST_ID}', 77, 'R7.4 key', 'cyde', 'last',
            'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST', 'r74-model',
            74, 'r74-provider', 'R7.4 Provider',
            76, 'r74-model', 'r74-real-model', 'CHAT',
            75, 'OPENAI_COMPATIBLE', 'OPENAI', 'protocol_match', 'POST', 200,
            'SUCCEEDED', 'NON_STREAMING', 200, 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 110, 111, 10,
            1, 2, 3, 3, 4, 1
        );
        INSERT INTO usage_fact (
            request_record_id, schema_version, billability, completeness, finality,
            request_count_quantity, request_count_source
        ) VALUES (74, 1, 0, 1, 1, 1, 2);

        INSERT INTO request_diagnostic_event VALUES
            (7401, '{REQUEST_ID}', 74, 1, 'SOURCE', 'capability', 'SOURCE_SELECTED', 3, 1, 'event', FALSE, 5),
            (7402, '{REQUEST_ID}', 74, 2, 'API_KEY_ACL', 'authentication', 'ACL_ALLOWED', 3, 2, 'event', FALSE, 5),
            (7403, '{REQUEST_ID}', 74, 3, 'API_KEY_GOVERNANCE', 'governance', 'GOVERNANCE_ADMITTED', 3, 3, 'event', FALSE, 5),
            (7404, '{REQUEST_ID}', 74, 4, 'PROVIDER_KEY', 'materialize', 'PROVIDER_KEY_SELECTED', 3, 4, 'event', FALSE, 5),
            (7405, '{REQUEST_ID}', 74, 5, 'REQUEST_PATCH', 'patch', 'PATCH_EVALUATED', 3, 5, 'event', FALSE, 5),
            (7406, '{REQUEST_ID}', 74, 6, 'REQUEST_PATCH', 'patch', 'PATCH_LAYER', 3, 6, 'event', FALSE, 5),
            (7407, '{REQUEST_ID}', 74, 7, 'REQUEST_PATCH', 'patch', 'PATCH_RULE_APPLIED', 3, 7, 'event', FALSE, 5),
            (7408, '{REQUEST_ID}', 74, 8, 'REQUEST_PATCH', 'patch', 'PATCH_CONFLICT', 3, 8, 'event', FALSE, 5),
            (7409, '{REQUEST_ID}', 74, 9, 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 3, 9, 'event', FALSE, 5),
            (7410, '{REQUEST_ID}', 74, 10, 'TRANSFORM', 'transform', 'TRANSFORM_SEGMENT_SUMMARIZED', 3, 10, 'event', FALSE, 5),
            (7411, '{REQUEST_ID}', 74, 11, 'EVIDENCE', 'patch', 'COLLECTION_TRUNCATED', 3, 11, 'event', FALSE, 5),
            (7412, '{REQUEST_ID}', 74, 12, 'USAGE', 'upstream_response', 'USAGE_OBSERVATION_DEGRADED', 3, 12, 'event', FALSE, 5);
        INSERT INTO request_diagnostic_source VALUES
            (7401, TRUE, 'EXPLICIT', 'OPENAI', 'PROTOCOL_MATCH', NULL, 75, 1, 1, 1);
        INSERT INTO request_diagnostic_acl VALUES
            (7402, TRUE, 'RULE', 'ALLOW', 78, 'MODEL');
        INSERT INTO request_diagnostic_governance VALUES
            (7403, 'ADMITTED', NULL, NULL, NULL, NULL, NULL);
        INSERT INTO request_diagnostic_provider_key VALUES
            (7404, TRUE, 'QUEUE', 1, 1, NULL);
        INSERT INTO request_diagnostic_patch_evaluation VALUES
            (7405, 75, 76, NULL, NULL, NULL, TRUE, 1, 1, 0, 1, NULL);
        INSERT INTO request_diagnostic_patch_layer VALUES
            (7406, 79, 'MODEL_BASE', 'EFFECTIVE', 1, TRUE, FALSE);
        INSERT INTO request_diagnostic_patch_rule VALUES
            (7407, 'APPLIED', 79, 80, 'MODEL_BASE', 'BODY', '/temperature',
             FALSE, 12, 'SET', 1, NULL);
        INSERT INTO request_diagnostic_patch_conflict VALUES
            (7408, 79, 80, 'MODEL_BASE', 79, 81, 'MODEL_BASE', 'BODY',
             '/a', FALSE, 2, '/a/b', FALSE, 4, 'LOWER_ANCESTOR_OF_HIGHER');
        INSERT INTO request_diagnostic_transform_issue VALUES
            (7409, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE',
             'CONTROLLED_LOSS_MAJOR', 'DROP', 'UNSUPPORTED_CONTENT', 1, 0, NULL);
        INSERT INTO request_diagnostic_transform_segment VALUES
            (7410, 'REQUEST', 1, 1, 0, 1, 0, 0, 0, 0, 0,
             0, 0, 0, 1, 0, 0, 0, 'CONTROLLED_LOSS_MAJOR');
        INSERT INTO request_diagnostic_truncation VALUES
            (7411, 128, 12, 11, 1, 1, 0, 0);
        INSERT INTO request_diagnostic_usage VALUES
            (7412, 'MALFORMED_VALUE', 1);

        INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, partial_reason,
            failure_code, body_representation, storage_format, content_type,
            content_encoding, original_size_bytes, stored_size_bytes,
            content_sha256, object_sha256, storage_backend, object_key,
            object_state, captured_at, object_state_updated_at, last_verified_at
        ) VALUES (
            74, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL, NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
            0, 20, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL',
            'objects/v1/74/a4/{REQUEST_ID}/downstream-request.body.gz',
            'PRESENT', 105, 105, NULL
        );
        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, usage_fact_present, persisted_at
        ) VALUES ('{REQUEST_ID}', 74, 9, '{DIGEST}', 12, 1, TRUE, 111);
        INSERT INTO metric_ingested_request_record VALUES (74, 100, 110, 112);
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
            3, 1, 4, 1, 10, 1,
            0, 0, 0, 0, 0, 0, 0, 0, 1, 1,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            1, 1, 0, 0, 0, 1, 1
        );
        INSERT INTO metric_http_status_rollup_minute VALUES
            (0, 'global', 'global', 200, 1, 1, 1);
        "#
    )
}

fn assert_sqlite_r74_schema(connection: &mut SqliteConnection) {
    for table in NEW_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master
                     WHERE type = 'table' AND name = '{table}'"
                ),
            ),
            1,
            "missing SQLite table {table}"
        );
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            0,
            "new SQLite table {table} must begin empty"
        );
    }
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check",
        ),
        0
    );
    assert_sqlite_receipt_schema_version(connection, 10);
}

fn assert_postgres_r74_schema(connection: &mut PgConnection) {
    for table in NEW_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.tables
                     WHERE table_schema = current_schema() AND table_name = '{table}'"
                ),
            ),
            1,
            "missing PostgreSQL table {table}"
        );
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "new PostgreSQL table {table} must begin empty"
        );
    }
    assert_postgres_receipt_schema_version(connection, 10);
}

fn assert_sqlite_receipt_schema_version(connection: &mut SqliteConnection, version: i32) {
    let definition = diesel::sql_query(
        "SELECT sql AS value FROM sqlite_master
         WHERE type = 'table' AND name = 'request_evidence_envelope_receipt'",
    )
    .get_result::<TextRow>(connection)
    .unwrap()
    .value;
    assert!(
        definition.contains(&format!("schema_version = {version}")),
        "SQLite receipt constraint must require Evidence V{version}",
    );
}

fn assert_postgres_receipt_schema_version(connection: &mut PgConnection, version: i32) {
    let definition = diesel::sql_query(
        "SELECT pg_get_constraintdef(oid) AS value FROM pg_constraint
         WHERE conname = 'chk_request_evidence_receipt_schema_version'",
    )
    .get_result::<TextRow>(connection)
    .unwrap()
    .value;
    assert!(
        definition.contains(&format!("schema_version = {version}")),
        "PostgreSQL receipt constraint must require Evidence V{version}",
    );
}

fn assert_sqlite_reset_and_retained(connection: &mut SqliteConnection) {
    for table in RESET_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "R7.4 must reset SQLite {table}"
        );
    }
    for table in RETAINED_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "R7.4 must retain SQLite {table}"
        );
    }
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM upstream_source
             WHERE id = 75 AND reported_cost_profile = 'NONE'",
        ),
        1
    );
}

fn assert_postgres_reset_and_retained(connection: &mut PgConnection) {
    for table in RESET_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "R7.4 must reset PostgreSQL {table}"
        );
    }
    for table in RETAINED_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "R7.4 must retain PostgreSQL {table}"
        );
    }
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM upstream_source
             WHERE id = 75 AND reported_cost_profile = 'NONE'",
        ),
        1
    );
}

fn insert_post_r74_request(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, upstream_outcome, actual_response_mode,
                downstream_http_status, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                1, '{REQUEST_ID}', 77, 'R7.4 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                'NOT_DISPATCHED', 'NON_STREAMING', 200, 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 201, 202, 1
            );
            "#
        ))
        .unwrap();
}

fn valid_cost_fact_sql() -> String {
    format!(
        "INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, reason, status, pricing_at,
            schema_version, engine_version, input_fingerprint, context_state,
            provider_id, model_id, source_id, binding_revision, rate_card_id,
            version_id, version_number, version_revision, version_model_kind,
            version_currency_code, version_effective_from, version_config_json,
            promotion_id, promotion_revision, promotion_scope, promotion_target_id,
            promotion_multiplier_ppm, promotion_starts_at, promotion_ends_at,
            calculated_currency_code, calculated_amount_picos, created_at
        ) VALUES (
            1, 1, 1, 'INITIAL', NULL, 'RATED', 200,
            1, 1, '{DIGEST}', 'RESOLVED',
            74, 76, 75, 0, 81, 82, 1, 0, 'CHAT',
            'USD', 100, '{{\"effective_from\":100}}',
            1, 0, 'MODEL', 76, 800000, 150, 250,
            'USD', 4, 203
        );
        INSERT INTO cost_fact_line VALUES (
            1, 0, 'request.count', 1, 'DERIVED_EXACT', 0, FALSE,
            5, 1, 'UPSTREAM_DISPATCHED', TRUE,
            NULL, NULL, NULL, 1000000, 800000, 'USD', 4
        );
        INSERT INTO reported_cost_evidence (
            request_record_id, profile, state, amount_picos, raw_scalar,
            json_path, details_truncated, observed_at
        ) VALUES (
            1, 'OPENROUTER_USAGE_COST_USD', 'REPORTED', 6, '0.000000000006',
            '$.usage.cost', FALSE, 203
        );"
    )
}

#[test]
fn sqlite_r7_4_clean_and_populated_upgrade_reset_only_request_derived_rows() {
    let (_clean_dir, mut clean) = open_sqlite("r74-clean.sqlite");
    clean.run_pending_migrations(SQLITE_BASELINE).unwrap();
    record_sqlite_versions(&mut clean);
    clean.run_pending_migrations(SQLITE_MIGRATIONS).unwrap();
    assert_sqlite_r74_schema(&mut clean);

    let (_populated_dir, mut populated) = open_sqlite("r74-populated.sqlite");
    let r74 = sqlite_to_r73(&mut populated);
    populated.batch_execute(&seed_pre_r74_sql()).unwrap();
    for table in RESET_TABLES {
        assert!(
            sqlite_count(
                &mut populated,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ) > 0,
            "fixture must populate SQLite {table}"
        );
    }
    populated
        .batch_execute("CREATE TABLE promotion (collision INTEGER);")
        .unwrap();
    assert!(
        populated.run_migration(r74.as_ref()).is_err(),
        "SQLite R7.4 migration must fail on the injected late DDL collision"
    );
    assert_eq!(
        sqlite_count(
            &mut populated,
            "SELECT COUNT(*) AS count FROM request_record",
        ),
        1,
        "failed SQLite migration must roll back the epoch reset"
    );
    assert_eq!(
        sqlite_count(
            &mut populated,
            "SELECT COUNT(*) AS count FROM pragma_table_info('upstream_source')
             WHERE name = 'reported_cost_profile'",
        ),
        0,
        "failed SQLite migration must roll back the Source column"
    );
    populated.batch_execute("DROP TABLE promotion;").unwrap();
    populated.run_migration(r74.as_ref()).unwrap();
    assert_sqlite_reset_and_retained(&mut populated);
    assert_sqlite_r74_schema(&mut populated);
}

#[test]
fn sqlite_r7_4_constraints_cover_snapshots_uniques_and_append_only_tables() {
    let (_dir, mut connection) = open_sqlite("r74-constraints.sqlite");
    let r74 = sqlite_to_r73(&mut connection);
    connection.batch_execute(&seed_pre_r74_sql()).unwrap();
    connection.run_migration(r74.as_ref()).unwrap();
    insert_post_r74_request(&mut connection);

    connection
        .batch_execute(
            "INSERT INTO promotion VALUES
                (1, 'Provider promo', NULL, 'PROVIDER', 74, NULL,
                 800000, 100, 200, 0, NULL, NULL, 1, 1);",
        )
        .unwrap();
    connection.batch_execute(&valid_cost_fact_sql()).unwrap();
    connection
        .batch_execute(
            "INSERT INTO cost_fact_issue VALUES
                (1, 0, 'MISSING_USAGE', 'token.output', NULL, 'safe');",
        )
        .unwrap();

    for invalid in [
        "INSERT INTO promotion VALUES
            (2, 'bad xor', NULL, 'PROVIDER', 74, 76, 800000, 100, 200, 0, NULL, NULL, 1, 1)",
        "INSERT INTO promotion VALUES
            (2, 'bad ppm', NULL, 'MODEL', NULL, 76, 1000001, 100, 200, 0, NULL, NULL, 1, 1)",
        "INSERT INTO promotion VALUES
            (2, 'bad interval', NULL, 'MODEL', NULL, 76, 1, 200, 200, 0, NULL, NULL, 1, 1)",
        "INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, status, schema_version,
            engine_version, input_fingerprint, created_at
         ) VALUES (
            2, 1, 2, 'INITIAL', 'RATED', 1, 1,
            'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1)",
        "INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, status, schema_version,
            engine_version, input_fingerprint, created_at
         ) VALUES (
            2, 1, 1, 'INITIAL', 'NOT_BILLABLE', 1, 1,
            'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1)",
        "INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, status, schema_version,
            engine_version, input_fingerprint, created_at
         ) VALUES (
            2, 1, 2, 'INITIAL', 'NOT_BILLABLE', 1, 1,
            '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', 1)",
        "INSERT INTO cost_fact_line VALUES (
            1, 1, 'token.output', -1, 'PROVIDER_REPORTED', 0, FALSE,
            1, 1, NULL, NULL, NULL, NULL, NULL, 1000000, 1000000, 'USD', 1)",
        "INSERT INTO cost_fact_issue VALUES
            (1, 1, 'UNKNOWN', NULL, NULL, NULL)",
        "INSERT INTO reported_cost_evidence (
            request_record_id, profile, state, amount_picos, raw_scalar,
            json_path, details_truncated, observed_at
         ) VALUES (1, 'NONE', 'REPORTED', 1, '1', '$.usage.cost', FALSE, 1)",
        "UPDATE upstream_source SET reported_cost_profile = 'OPENROUTER_USAGE_COST_USD',
            profile_type = 'ANTHROPIC' WHERE id = 75",
    ] {
        assert!(
            connection.batch_execute(invalid).is_err(),
            "SQLite accepted invalid R7.4 row: {invalid}"
        );
    }

    for immutable in [
        "UPDATE cost_fact SET created_at = 204 WHERE id = 1",
        "DELETE FROM cost_fact WHERE id = 1",
        "UPDATE cost_fact_line SET amount_picos = 5 WHERE cost_fact_id = 1",
        "DELETE FROM cost_fact_line WHERE cost_fact_id = 1",
        "UPDATE cost_fact_issue SET safe_message = 'changed' WHERE cost_fact_id = 1",
        "DELETE FROM cost_fact_issue WHERE cost_fact_id = 1",
        "UPDATE reported_cost_evidence SET amount_picos = 7 WHERE request_record_id = 1",
        "DELETE FROM reported_cost_evidence WHERE request_record_id = 1",
    ] {
        assert!(
            connection.batch_execute(immutable).is_err(),
            "SQLite mutated append-only R7.4 table: {immutable}"
        );
    }
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check",
        ),
        0
    );
}

#[test]
fn sqlite_r7_4_down_removes_only_new_schema_and_does_not_claim_reset_recovery() {
    let (_dir, mut connection) = open_sqlite("r74-down.sqlite");
    let r74 = sqlite_to_r73(&mut connection);
    connection.batch_execute(&seed_pre_r74_sql()).unwrap();
    connection.run_migration(r74.as_ref()).unwrap();
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record",
        ),
        0
    );

    connection.revert_last_migration(SQLITE_MIGRATIONS).unwrap();
    assert_sqlite_receipt_schema_version(&mut connection, 9);
    for table in NEW_TABLES {
        assert_eq!(
            sqlite_count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master
                     WHERE type = 'table' AND name = '{table}'"
                ),
            ),
            0,
            "SQLite down migration must remove {table}"
        );
    }
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('upstream_source')
             WHERE name = 'reported_cost_profile'",
        ),
        0
    );
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record",
        ),
        0,
        "R7.4 down migration must not pretend to restore reset evidence"
    );
    for table in RETAINED_TABLES {
        assert_eq!(
            sqlite_count(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            1,
            "SQLite down migration must retain {table}"
        );
    }
}

#[test]
fn r7_4_migrations_have_equivalent_explicit_reset_and_schema_contracts() {
    let sqlite = include_str!("../migrations/sqlite/2026-08-24-090000_r74_cost_fact/up.sql")
        .to_ascii_uppercase();
    let postgres = include_str!("../migrations/postgres/2026-08-24-090000_r74_cost_fact/up.sql")
        .to_ascii_uppercase();
    for table in NEW_TABLES {
        let table = table.to_ascii_uppercase();
        assert!(sqlite.contains(&format!("CREATE TABLE {table}")));
        assert!(postgres.contains(&format!("CREATE TABLE {table}")));
    }
    for table in RESET_TABLES {
        let table = table.to_ascii_uppercase();
        assert!(sqlite.contains(&format!("DELETE FROM {table}")));
        assert!(postgres.contains(&table));
    }
    for retained in [
        "PROVIDER",
        "MODEL",
        "API_KEY",
        "API_KEY_ACL_RULE",
        "REQUEST_PATCH_VARIANT",
        "RATE_CARD",
        "MODEL_RATE_CARD_BINDING",
        "MANAGER_CREDENTIAL",
    ] {
        assert!(!sqlite.contains(&format!("DELETE FROM {retained};")));
        assert!(!postgres.contains(&format!("    {retained},")));
    }
    for required in [
        "UQ_COST_FACT_REVISION",
        "UQ_COST_FACT_FINGERPRINT",
        "IDX_COST_FACT_REQUEST_LATEST",
        "IDX_PROMOTION_PROVIDER_TIMELINE",
        "IDX_PROMOTION_MODEL_TIMELINE",
        "REPORTED_COST_PROFILE",
        "APPEND-ONLY",
    ] {
        assert!(sqlite.contains(required), "SQLite misses {required}");
        assert!(postgres.contains(required), "PostgreSQL misses {required}");
    }
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r7_4_clean_populated_constraints_and_append_only_contracts() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url).unwrap();
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(database_name, POSTGRES_DATABASE);
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value
        .parse::<u32>()
        .unwrap();
    assert!((170_000..180_000).contains(&version));

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .unwrap();
    record_postgres_versions(&mut connection);
    connection
        .run_pending_migrations(POSTGRES_MIGRATIONS)
        .unwrap();
    assert_postgres_r74_schema(&mut connection);

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    let r74 = postgres_to_r73(&mut connection);
    connection.batch_execute(&seed_pre_r74_sql()).unwrap();
    connection
        .batch_execute("CREATE TABLE promotion (collision INTEGER);")
        .unwrap();
    assert!(
        connection.run_migration(r74.as_ref()).is_err(),
        "PostgreSQL R7.4 migration must fail on the injected late DDL collision"
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record",
        ),
        1,
        "failed PostgreSQL migration must roll back the epoch reset"
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND table_name = 'upstream_source'
               AND column_name = 'reported_cost_profile'",
        ),
        0,
        "failed PostgreSQL migration must roll back the Source column"
    );
    connection.batch_execute("DROP TABLE promotion;").unwrap();
    connection.run_migration(r74.as_ref()).unwrap();
    assert_postgres_reset_and_retained(&mut connection);
    assert_postgres_r74_schema(&mut connection);
    insert_post_r74_request(&mut connection);
    connection.batch_execute(&valid_cost_fact_sql()).unwrap();
    connection
        .batch_execute(
            "INSERT INTO cost_fact_issue VALUES
                (1, 0, 'MISSING_USAGE', 'token.output', NULL, 'safe');",
        )
        .unwrap();

    for invalid in [
        "INSERT INTO promotion VALUES
            (2, 'bad xor', NULL, 'PROVIDER', 74, 76, 800000, 100, 200, 0, NULL, NULL, 1, 1)",
        "INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, status, schema_version,
            engine_version, input_fingerprint, created_at
         ) VALUES (
            2, 1, 2, 'INITIAL', 'RATED', 1, 1,
            'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1)",
        "INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, status, schema_version,
            engine_version, input_fingerprint, created_at
         ) VALUES (
            2, 1, 1, 'INITIAL', 'NOT_BILLABLE', 1, 1,
            'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1)",
        "INSERT INTO cost_fact_line VALUES (
            1, 1, 'token.output', -1, 'PROVIDER_REPORTED', 0, FALSE,
            1, 1, NULL, NULL, NULL, NULL, NULL, 1000000, 1000000, 'USD', 1)",
        "INSERT INTO reported_cost_evidence (
            request_record_id, profile, state, amount_picos, raw_scalar,
            json_path, details_truncated, observed_at
         ) VALUES (1, 'NONE', 'REPORTED', 1, '1', '$.usage.cost', FALSE, 1)",
        "UPDATE upstream_source SET reported_cost_profile = 'OPENROUTER_USAGE_COST_USD',
            profile_type = 'ANTHROPIC' WHERE id = 75",
    ] {
        assert!(
            connection
                .transaction::<(), diesel::result::Error, _>(|connection| {
                    connection.batch_execute(invalid)?;
                    Ok(())
                })
                .is_err(),
            "PostgreSQL accepted invalid R7.4 row: {invalid}"
        );
    }

    for immutable in [
        "UPDATE cost_fact SET created_at = 204 WHERE id = 1",
        "DELETE FROM cost_fact WHERE id = 1",
        "UPDATE cost_fact_line SET amount_picos = 5 WHERE cost_fact_id = 1",
        "DELETE FROM cost_fact_line WHERE cost_fact_id = 1",
        "UPDATE cost_fact_issue SET safe_message = 'changed' WHERE cost_fact_id = 1",
        "DELETE FROM cost_fact_issue WHERE cost_fact_id = 1",
        "UPDATE reported_cost_evidence SET amount_picos = 7 WHERE request_record_id = 1",
        "DELETE FROM reported_cost_evidence WHERE request_record_id = 1",
    ] {
        assert!(
            connection
                .transaction::<(), diesel::result::Error, _>(|connection| {
                    connection.batch_execute(immutable)?;
                    Ok(())
                })
                .is_err(),
            "PostgreSQL mutated append-only R7.4 table: {immutable}"
        );
    }

    connection
        .revert_last_migration(POSTGRES_MIGRATIONS)
        .unwrap();
    assert_postgres_receipt_schema_version(&mut connection, 9);
    for table in NEW_TABLES {
        assert_eq!(
            postgres_count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.tables
                     WHERE table_schema = current_schema() AND table_name = '{table}'"
                ),
            ),
            0,
            "PostgreSQL down migration must remove {table}"
        );
    }
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND table_name = 'upstream_source'
               AND column_name = 'reported_cost_profile'",
        ),
        0
    );
}
