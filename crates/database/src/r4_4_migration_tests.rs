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
    record_postgres_migration_versions, record_sqlite_migration_versions,
};

const R44_VERSION: &str = "20260820090000";
const R45_VERSION: &str = "20260820120000";
const R46_VERSION: &str = "20260820180000";
const R47_VERSION: &str = "20260821090000";
const R48_VERSION: &str = "20260821120000";
const POSTGRES_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
const POSTGRES_DATABASE: &str = "cyder_r1_migration_smoke";
const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const DIAGNOSTIC_TABLES: [&str; 12] = [
    "request_diagnostic_event",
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

fn count_sqlite(connection: &mut SqliteConnection, query: &str) -> i64 {
    diesel::sql_query(query)
        .get_result::<CountRow>(connection)
        .expect("SQLite count query should succeed")
        .count
}

fn count_postgres(connection: &mut PgConnection, query: &str) -> i64 {
    diesel::sql_query(query)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count query should succeed")
        .count
}

fn assert_sqlite_client_request_keyset_index(connection: &mut SqliteConnection) {
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'index'
               AND tbl_name = 'request_record'
               AND name = 'idx_request_record_client_request_time'",
        ),
        1,
        "SQLite R4.4 must preserve or backfill the client Request ID keyset index"
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_index_info('idx_request_record_client_request_time')",
        ),
        3,
        "SQLite client Request ID keyset index must expose all three ordered columns"
    );
}

fn assert_postgres_client_request_keyset_index(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count
             FROM pg_class c
             JOIN pg_index i ON i.indexrelid = c.oid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = current_schema()
               AND c.relname = 'idx_request_record_client_request_time'
               AND i.indisvalid AND i.indisready",
        ),
        1,
        "PostgreSQL R4.4 must preserve or backfill the client Request ID keyset index"
    );
}

fn migrate_sqlite_to_before_r44(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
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
    assert_eq!(r71.name().version().to_string(), "20260822090000");
    let r48 = pending.pop().expect("R4.8 SQLite migration should exist");
    assert_eq!(r48.name().version().to_string(), R48_VERSION);
    let r47 = pending.pop().expect("R4.7 SQLite migration should exist");
    assert_eq!(r47.name().version().to_string(), R47_VERSION);
    let r46 = pending.pop().expect("R4.6 SQLite migration should exist");
    assert_eq!(r46.name().version().to_string(), R46_VERSION);
    let r45 = pending.pop().expect("R4.5 SQLite migration should exist");
    assert_eq!(r45.name().version().to_string(), R45_VERSION);
    let r44 = pending.pop().expect("R4.4 SQLite migration should exist");
    assert_eq!(r44.name().version().to_string(), R44_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R4.4 should run");
    r44
}

fn migrate_postgres_to_before_r44(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_migration_versions(connection, POSTGRES_ARCHIVED_UPGRADE_VERSIONS)
        .expect("PostgreSQL archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL pending migrations should load");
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
    assert_eq!(r71.name().version().to_string(), "20260822090000");
    let r48 = pending
        .pop()
        .expect("R4.8 PostgreSQL migration should exist");
    assert_eq!(r48.name().version().to_string(), R48_VERSION);
    let r47 = pending
        .pop()
        .expect("R4.7 PostgreSQL migration should exist");
    assert_eq!(r47.name().version().to_string(), R47_VERSION);
    let r46 = pending
        .pop()
        .expect("R4.6 PostgreSQL migration should exist");
    assert_eq!(r46.name().version().to_string(), R46_VERSION);
    let r45 = pending
        .pop()
        .expect("R4.5 PostgreSQL migration should exist");
    assert_eq!(r45.name().version().to_string(), R45_VERSION);
    let r44 = pending
        .pop()
        .expect("R4.4 PostgreSQL migration should exist");
    assert_eq!(r44.name().version().to_string(), R44_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R4.4 should run");
    r44
}

fn seed_sqlite_r43_state(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&seed_r43_state_sql(
            "X'01'",
            "X'000000000000000000000000000000000000000000000000'",
        ))
        .expect("SQLite R4.3 state should seed");
}

fn seed_postgres_r43_state(connection: &mut PgConnection) {
    connection
        .batch_execute(&seed_r43_state_sql(
            "decode('01', 'hex')",
            "decode('000000000000000000000000000000000000000000000000', 'hex')",
        ))
        .expect("PostgreSQL R4.3 state should seed");
}

fn seed_r43_state_sql(ciphertext: &str, nonce: &str) -> String {
    format!(
        r#"
        INSERT INTO manager_credential (
            manager_id, manager_subject, password_verifier, credential_epoch,
            created_at, updated_at
        ) VALUES (
            0, 'admin', 'preserved-verifier',
            '018fa7d8-6a00-7c9a-8f7e-111111111111', 1, 1
        );
        INSERT INTO manager_auth_instance (
            id, manager_id, manager_subject, current_refresh_jti,
            refresh_generation, session_version, signing_key_id,
            credential_epoch, created_at, last_rotated_at,
            idle_expires_at, absolute_expires_at
        ) VALUES (
            1, 0, 'admin', 'preserved-refresh-jti', 1, 1,
            'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
            '018fa7d8-6a00-7c9a-8f7e-111111111111', 1, 2, 3, 4
        );
        INSERT INTO manager_totp_recovery_code
            (code_id, manager_id, code_verifier, created_at)
        VALUES ('R44A', 0, 'preserved-recovery-verifier', 1);

        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (1, 'r44-api-key-hash', 'cyde', 'last', 'R4.4 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO api_key_rollup_daily VALUES
            (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
        INSERT INTO api_key_rollup_monthly VALUES
            (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);

        INSERT INTO cost_catalogs (id, name, created_at, updated_at)
            VALUES (10, 'R4.4 catalog', 1, 1);
        INSERT INTO cost_catalog_versions (
            id, catalog_id, version, currency, effective_from, first_used_at,
            is_archived, is_enabled, created_at, updated_at
        ) VALUES (11, 10, 'v1', 'USD', 1, 777, FALSE, TRUE, 1, 1);

        INSERT INTO provider (
            id, provider_key, name, is_enabled, created_at, updated_at,
            provider_api_key_mode
        ) VALUES (20, 'r44-provider', 'R4.4 Provider', TRUE, 1, 1, 'QUEUE');
        INSERT INTO provider_api_key (
            id, provider_id, description, key_prefix, key_last4,
            secret_ciphertext, secret_nonce, secret_format_version,
            secret_key_fingerprint, secret_hmac,
            is_enabled, created_at, updated_at
        ) VALUES (
            21, 20, 'preserved credential', 'sk-r44', '0043',
            {ciphertext}, {nonce}, 1,
            'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
            'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
            TRUE, 1, 1
        );
        INSERT INTO upstream_source (
            id, provider_id, profile_type, base_url, use_proxy,
            chat_completions_enabled, embeddings_enabled, rerank_enabled,
            is_enabled, is_default, created_at, updated_at
        ) VALUES (
            22, 20, 'OPENAI_COMPATIBLE', 'https://r44.example/v1', FALSE,
            TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1
        );
        INSERT INTO model (
            id, provider_id, cost_catalog_id, model_name, real_model_name,
            model_kind, source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (23, 20, 10, 'r44-model', 'r44-real', 'CHAT', 'EXPLICIT', TRUE, 1, 1);
        INSERT INTO model_source_binding
            (model_id, source_id, is_default, created_at, updated_at)
        VALUES (23, 22, TRUE, 1, 1);
        INSERT INTO api_key_acl_rule (
            id, api_key_id, effect, scope, provider_id, priority,
            is_enabled, description, created_at, updated_at
        ) VALUES (24, 1, 'ALLOW', 'PROVIDER', 20, 0, TRUE, 'preserved ACL', 1, 1);
        INSERT INTO request_patch_variant (
            id, source_id, model_id, suffix, enabled, expose_in_models,
            created_at, updated_at
        ) VALUES (25, 22, 23, 'safe', TRUE, TRUE, 1, 1);
        INSERT INTO request_patch_rule (
            id, variant_id, placement, target, operation, value_json,
            description, created_at, updated_at
        ) VALUES (26, 25, 'BODY', '/temperature', 'SET', '0.3', 'preserved patch', 1, 1);

        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms
        ) VALUES (
            41, '{REQUEST_ID}', 1, 'R4.4 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 125, 130, 25
        );
        INSERT INTO request_evidence_envelope_receipt
            (request_id, request_record_id, schema_version, content_sha256,
             diagnostic_event_count, persisted_at)
        VALUES ('{REQUEST_ID}', 41, 2, '{DIGEST}', 0, 130);
        INSERT INTO metric_ingested_request_record VALUES (41, 100, 125, 131);
        INSERT INTO metric_request_rollup_minute VALUES (
            0, 'global', 'all', NULL, 1, 1, 0, 0,
            1, 1, 1, 1, 25, 1, 2, 3, 4, 9, 1, 1
        );
        INSERT INTO metric_http_status_rollup_minute VALUES
            (0, 'global', 'all', 200, 1, 1, 1);
        INSERT INTO metric_cost_rollup_minute VALUES
            (0, 'global', 'all', 'USD', 100, 1, 1);
        "#
    )
}

fn insert_record_and_diagnostics(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                42, '{REQUEST_ID}', 1, 'R4.4 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 225, 230, 25
            );

            INSERT INTO request_diagnostic_event VALUES
                (1, '{REQUEST_ID}', 42, 1, 'SOURCE', 'capability', 'SOURCE_SELECTED', 2, 1, 'event', FALSE, 5),
                (2, '{REQUEST_ID}', 42, 2, 'API_KEY_ACL', 'authentication', 'ACL_ALLOWED', 2, 2, 'event', FALSE, 5),
                (3, '{REQUEST_ID}', 42, 3, 'API_KEY_GOVERNANCE', 'governance', 'GOVERNANCE_ADMITTED', 2, 3, 'event', FALSE, 5),
                (4, '{REQUEST_ID}', 42, 4, 'PROVIDER_KEY', 'materialize', 'PROVIDER_KEY_SELECTED', 2, 4, 'event', FALSE, 5),
                (5, '{REQUEST_ID}', 42, 5, 'REQUEST_PATCH', 'patch', 'PATCH_EVALUATED', 2, 5, 'event', FALSE, 5),
                (6, '{REQUEST_ID}', 42, 6, 'REQUEST_PATCH', 'patch', 'PATCH_LAYER', 2, 6, 'event', FALSE, 5),
                (7, '{REQUEST_ID}', 42, 7, 'REQUEST_PATCH', 'patch', 'PATCH_RULE_APPLIED', 2, 7, 'event', FALSE, 5),
                (8, '{REQUEST_ID}', 42, 8, 'REQUEST_PATCH', 'patch', 'PATCH_CONFLICT', 2, 8, 'event', FALSE, 5),
                (9, '{REQUEST_ID}', 42, 9, 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 2, 9, 'event', FALSE, 5),
                (10, '{REQUEST_ID}', 42, 10, 'TRANSFORM', 'transform', 'TRANSFORM_SEGMENT_SUMMARIZED', 2, 10, 'event', FALSE, 5),
                (11, '{REQUEST_ID}', 42, 11, 'EVIDENCE', 'patch', 'COLLECTION_TRUNCATED', 2, 11, 'event', FALSE, 5);

            INSERT INTO request_diagnostic_source VALUES
                (1, TRUE, 'INHERIT_ALL', 'OPENAI', 'PROTOCOL_MATCH', NULL, 22, 1, 1, 1);
            INSERT INTO request_diagnostic_acl VALUES
                (2, TRUE, 'DEFAULT', 'ALLOW', NULL, NULL);
            INSERT INTO request_diagnostic_governance VALUES
                (3, 'ADMITTED', NULL, NULL, NULL, NULL, NULL, NULL);
            INSERT INTO request_diagnostic_provider_key VALUES
                (4, TRUE, 'QUEUE', 1, 21, NULL);
            INSERT INTO request_diagnostic_patch_evaluation VALUES
                (5, 22, 23, NULL, NULL, NULL, TRUE, 1, 1, 0, 1, NULL);
            INSERT INTO request_diagnostic_patch_layer VALUES
                (6, 25, 'MODEL_SUFFIX', 'EFFECTIVE', 1, TRUE, FALSE);
            INSERT INTO request_diagnostic_patch_rule VALUES
                (7, 'APPLIED', 25, 26, 'MODEL_SUFFIX', 'BODY', '/temperature', FALSE, 12, 'SET', 1, NULL);
            INSERT INTO request_diagnostic_patch_conflict VALUES
                (8, 25, 26, 'MODEL_SUFFIX', 25, 27, 'MODEL_SUFFIX', 'BODY',
                 '/a', FALSE, 2, '/a/b', FALSE, 4, 'LOWER_ANCESTOR_OF_HIGHER');
            INSERT INTO request_diagnostic_transform_issue VALUES
                (9, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE',
                 'CONTROLLED_LOSS_MAJOR', 'DROP', 'UNSUPPORTED_CONTENT', 2, 0, NULL);
            INSERT INTO request_diagnostic_transform_segment VALUES
                (10, 'REQUEST', 2, 2, 0, 1, 0, 0, 0, 0, 0,
                 0, 0, 0, 2, 0, 0, 0, 'CONTROLLED_LOSS_MAJOR');
            INSERT INTO request_diagnostic_truncation VALUES
                (11, 128, 11, 10, 1, 1, 0, 0);
            INSERT INTO request_evidence_envelope_receipt
                (request_id, request_record_id, schema_version, content_sha256,
                 diagnostic_event_count, persisted_at)
            VALUES ('{REQUEST_ID}', 42, 3, '{DIGEST}', 11, 230);
            "#
        ))
        .expect("valid RequestRecord, Event V2 details, and receipt v3 should insert");
}

fn insert_r43_shape_evidence(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                43, '{REQUEST_ID}', 1, 'R4.4 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
                'downstream_send', 'headers_committed', 300, 325, 330, 25
            );
            INSERT INTO request_evidence_envelope_receipt
            VALUES ('{REQUEST_ID}', 43, 2, '{DIGEST}', 0, 330);
            "#
        ))
        .expect("down-migrated empty R4.3 evidence shape should accept receipt v2");
}

fn install_late_cutover_failure_fixture(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(
            r#"
            DROP TABLE IF EXISTS request_diagnostic_truncation;
            DROP TABLE IF EXISTS request_diagnostic_patch_conflict;
            DROP TABLE IF EXISTS request_diagnostic_patch_rule;
            DROP TABLE IF EXISTS request_diagnostic_patch_layer;
            DROP TABLE IF EXISTS request_diagnostic_patch_evaluation;
            DROP TABLE IF EXISTS request_diagnostic_provider_key;
            DROP TABLE IF EXISTS request_diagnostic_governance;
            DROP TABLE IF EXISTS request_diagnostic_acl;
            DROP TABLE IF EXISTS request_diagnostic_source;
            DROP TABLE IF EXISTS request_diagnostic_event;
            CREATE INDEX ix_request_diagnostic_event_request_sequence ON api_key(id);
            "#,
        )
        .expect("late-cutover conflict fixture should install");
}

fn assert_configuration_preserved_sqlite(connection: &mut SqliteConnection) {
    for table in [
        "manager_credential",
        "manager_auth_instance",
        "manager_totp_recovery_code",
        "api_key",
        "provider",
        "provider_api_key",
        "upstream_source",
        "model",
        "model_source_binding",
        "api_key_acl_rule",
        "request_patch_variant",
        "request_patch_rule",
        "cost_catalogs",
        "cost_catalog_versions",
    ] {
        assert_eq!(
            count_sqlite(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "SQLite R4.4 migration must preserve {table}"
        );
    }
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM cost_catalog_versions WHERE id = 11 AND first_used_at = 777"
        ),
        1
    );
}

fn assert_configuration_preserved_postgres(connection: &mut PgConnection) {
    for table in [
        "manager_credential",
        "manager_auth_instance",
        "manager_totp_recovery_code",
        "api_key",
        "provider",
        "provider_api_key",
        "upstream_source",
        "model",
        "model_source_binding",
        "api_key_acl_rule",
        "request_patch_variant",
        "request_patch_rule",
        "cost_catalogs",
        "cost_catalog_versions",
    ] {
        assert_eq!(
            count_postgres(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "PostgreSQL R4.4 migration must preserve {table}"
        );
    }
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM cost_catalog_versions WHERE id = 11 AND first_used_at = 777"
        ),
        1
    );
}

fn assert_cleared_sqlite(connection: &mut SqliteConnection) {
    for table in [
        "request_record",
        "request_evidence_envelope_receipt",
        "metric_ingested_request_record",
        "metric_request_rollup_minute",
        "metric_http_status_rollup_minute",
        "metric_cost_rollup_minute",
        "api_key_rollup_daily",
        "api_key_rollup_monthly",
    ] {
        assert_eq!(
            count_sqlite(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "SQLite R4.4 migration must clear {table}"
        );
    }
}

fn assert_cleared_postgres(connection: &mut PgConnection) {
    for table in [
        "request_record",
        "request_evidence_envelope_receipt",
        "metric_ingested_request_record",
        "metric_request_rollup_minute",
        "metric_http_status_rollup_minute",
        "metric_cost_rollup_minute",
        "api_key_rollup_daily",
        "api_key_rollup_monthly",
    ] {
        assert_eq!(
            count_postgres(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "PostgreSQL R4.4 migration must clear {table}"
        );
    }
}

fn assert_sqlite_schema(connection: &mut SqliteConnection) {
    for table in DIAGNOSTIC_TABLES {
        assert_eq!(
            count_sqlite(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = '{table}'"
                )
            ),
            1,
            "missing SQLite table {table}"
        );
    }
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_evidence_envelope_receipt')"
        ),
        6
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'trigger' AND name LIKE 'reject_request_diagnostic_%_update'"
        ),
        12
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'trigger' AND name LIKE 'validate_request_diagnostic_%_kind'"
        ),
        11
    );
}

fn assert_postgres_schema(connection: &mut PgConnection) {
    for table in DIAGNOSTIC_TABLES {
        assert_eq!(
            count_postgres(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.tables
                     WHERE table_schema = current_schema() AND table_name = '{table}'"
                )
            ),
            1,
            "missing PostgreSQL table {table}"
        );
    }
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND table_name = 'request_evidence_envelope_receipt'"
        ),
        6
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM pg_trigger
             WHERE NOT tgisinternal AND tgname LIKE 'reject_request_diagnostic_%_update'"
        ),
        12
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM pg_trigger
             WHERE NOT tgisinternal AND tgname LIKE 'validate_request_diagnostic_%_kind'"
        ),
        11
    );
}

fn assert_negative_contracts(connection: &mut impl SimpleConnection) {
    for invalid in [
        format!(
            "INSERT INTO request_diagnostic_event VALUES
             (20, '{REQUEST_ID}', 42, 0, 'SOURCE', 'capability', 'SOURCE_SELECTED', 2, 0, 'event', FALSE, 5)"
        ),
        format!(
            "INSERT INTO request_diagnostic_event VALUES
             (20, '{REQUEST_ID}', 42, 12, 'SOURCE', 'capability', 'ACL_ALLOWED', 2, 0, 'event', FALSE, 5)"
        ),
        format!(
            "INSERT INTO request_diagnostic_event VALUES
             (20, '{REQUEST_ID}', 42, 1, 'SOURCE', 'capability', 'SOURCE_SELECTED', 2, 0, 'event', FALSE, 5)"
        ),
        "UPDATE request_evidence_envelope_receipt SET schema_version = 2".to_string(),
        "UPDATE request_evidence_envelope_receipt SET diagnostic_event_count = 129".to_string(),
    ] {
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "invalid parent/receipt contract should fail: {invalid}"
        );
    }

    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_diagnostic_event VALUES
                (20, '{REQUEST_ID}', 42, 12, 'SOURCE', 'capability', 'SOURCE_SELECTED', 2, 12, 'event', FALSE, 5),
                (21, '{REQUEST_ID}', 42, 13, 'API_KEY_ACL', 'authentication', 'ACL_ALLOWED', 2, 13, 'event', FALSE, 5),
                (22, '{REQUEST_ID}', 42, 14, 'API_KEY_GOVERNANCE', 'governance', 'GOVERNANCE_ADMITTED', 2, 14, 'event', FALSE, 5),
                (23, '{REQUEST_ID}', 42, 15, 'PROVIDER_KEY', 'materialize', 'PROVIDER_KEY_SELECTION_FAILED', 2, 15, 'event', FALSE, 5),
                (24, '{REQUEST_ID}', 42, 16, 'REQUEST_PATCH', 'patch', 'PATCH_EVALUATED', 2, 16, 'event', FALSE, 5),
                (25, '{REQUEST_ID}', 42, 17, 'REQUEST_PATCH', 'patch', 'PATCH_LAYER', 2, 17, 'event', FALSE, 5),
                (26, '{REQUEST_ID}', 42, 18, 'REQUEST_PATCH', 'patch', 'PATCH_RULE_APPLIED', 2, 18, 'event', FALSE, 5),
                (27, '{REQUEST_ID}', 42, 19, 'REQUEST_PATCH', 'patch', 'PATCH_CONFLICT', 2, 19, 'event', FALSE, 5),
                (28, '{REQUEST_ID}', 42, 20, 'TRANSFORM', 'transform', 'TRANSFORM_SEGMENT_SUMMARIZED', 2, 20, 'event', FALSE, 5),
                (29, '{REQUEST_ID}', 42, 21, 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 2, 21, 'event', FALSE, 5),
                (30, '{REQUEST_ID}', 42, 22, 'EVIDENCE', 'patch', 'COLLECTION_TRUNCATED', 2, 22, 'event', FALSE, 5),
                (31, '{REQUEST_ID}', 42, 23, 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 2, 23, 'event', FALSE, 5),
                (32, '{REQUEST_ID}', 42, 24, 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 2, 24, 'event', FALSE, 5);

            INSERT INTO request_diagnostic_transform_issue VALUES
                (31, 'NON_STREAM_RESPONSE', 'RESPONSE_ENCODE', 'RESPONSE_ENVELOPE',
                 'EXPLICIT_REJECT', 'REJECT', 'TARGET_ENCODE_FAILED', 1, 0,
                 'DOWNSTREAM_INPUT');
            "#
        ))
        .expect("negative-test parents should insert");

    for invalid in [
        "INSERT INTO request_diagnostic_source VALUES (20, TRUE, 'INHERIT_ALL', 'OPENAI', 'PROTOCOL_MATCH', NULL, NULL, 1, 1, 1)",
        "INSERT INTO request_diagnostic_acl VALUES (21, TRUE, 'DEFAULT', 'ALLOW', 1, 'MODEL')",
        "INSERT INTO request_diagnostic_governance VALUES (22, 'ADMITTED', 'RPM', NULL, NULL, NULL, NULL, NULL)",
        "INSERT INTO request_diagnostic_provider_key VALUES (23, FALSE, 'QUEUE', 1, NULL, 'NO_ENABLED_KEY')",
        "INSERT INTO request_diagnostic_patch_evaluation VALUES (24, 22, 23, NULL, NULL, NULL, TRUE, 0, 0, 0, 0, 'CONFLICT')",
        "INSERT INTO request_diagnostic_patch_layer VALUES (25, 25, 'SOURCE_BASE', 'DORMANT', 0, FALSE, FALSE)",
        "INSERT INTO request_diagnostic_patch_rule VALUES (26, 'APPLIED', 25, 26, 'MODEL_SUFFIX', 'BODY', '/x', FALSE, 2, 'SET', NULL, NULL)",
        "INSERT INTO request_diagnostic_patch_conflict VALUES (27, 25, 26, 'MODEL_SUFFIX', 25, 27, 'MODEL_SUFFIX', 'HEADER', '/a', FALSE, 2, '/a/b', FALSE, 4, 'LOWER_ANCESTOR_OF_HIGHER')",
        "INSERT INTO request_diagnostic_transform_segment VALUES (28, 'REQUEST', 1, -1, 2, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 'PASSTHROUGH')",
        "INSERT INTO request_diagnostic_transform_issue VALUES (29, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE', 'CONTROLLED_LOSS_MAJOR', 'DROP', 'UNSUPPORTED_CONTENT', 0, 0, NULL)",
        "INSERT INTO request_diagnostic_transform_issue VALUES (29, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE', 'CONTROLLED_LOSS_MAJOR', 'DROP', 'UNSUPPORTED_CONTENT', 1, 0, NULL)",
        "INSERT INTO request_diagnostic_transform_issue VALUES (28, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE', 'CONTROLLED_LOSS_MAJOR', 'DROP', 'UNSUPPORTED_CONTENT', 1, 0, NULL)",
        "INSERT INTO request_diagnostic_transform_issue VALUES (29, 'REQUEST', 'REQUEST_ENCODE', 'REQUEST_ENVELOPE', 'EXPLICIT_REJECT', 'DROP', 'UNSUPPORTED_CONTENT', 1, 0, 'DOWNSTREAM_INPUT')",
        "INSERT INTO request_diagnostic_transform_issue VALUES (29, 'REQUEST', 'UNKNOWN', 'REQUEST_ENVELOPE', 'CONTROLLED_LOSS_MINOR', 'DROP', 'UNSUPPORTED_CONTENT', 1, 0, NULL)",
        "INSERT INTO request_diagnostic_transform_issue VALUES (32, 'NON_STREAM_RESPONSE', 'RESPONSE_ENCODE', 'USAGE', 'EXPLICIT_REJECT', 'REJECT', 'UNSUPPORTED_CONTENT', 1, 1, 'TARGET_CAPABILITY')",
        "INSERT INTO request_diagnostic_truncation VALUES (30, 128, 8, 8, 0, 0, 0, 0)",
        "INSERT INTO request_diagnostic_source VALUES (21, TRUE, 'INHERIT_ALL', 'OPENAI', 'PROTOCOL_MATCH', NULL, 22, 1, 1, 1)",
    ] {
        assert!(
            connection.batch_execute(invalid).is_err(),
            "invalid detail contract should fail: {invalid}"
        );
    }
}

fn assert_immutable_and_cascade_sqlite(connection: &mut SqliteConnection) {
    for table in DIAGNOSTIC_TABLES {
        assert!(
            connection
                .batch_execute(&format!("UPDATE {table} SET event_id = event_id"))
                .is_err(),
            "SQLite {table} update must be rejected"
        );
    }
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 42")
        .expect("SQLite RequestRecord cascade should succeed");
    for table in DIAGNOSTIC_TABLES {
        assert_eq!(
            count_sqlite(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "SQLite cascade must clear {table}"
        );
    }
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0
    );
}

fn assert_immutable_and_cascade_postgres(connection: &mut PgConnection) {
    for table in DIAGNOSTIC_TABLES {
        assert!(
            connection
                .batch_execute(&format!("UPDATE {table} SET event_id = event_id"))
                .is_err(),
            "PostgreSQL {table} update must be rejected"
        );
    }
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 42")
        .expect("PostgreSQL RequestRecord cascade should succeed");
    for table in DIAGNOSTIC_TABLES {
        assert_eq!(
            count_postgres(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "PostgreSQL cascade must clear {table}"
        );
    }
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0
    );
}

#[test]
fn sqlite_r44_clean_populated_constraints_cascade_and_up_down_up_are_exact() {
    let (_clean_temp, mut clean) = open_test_sqlite_connection("r44-clean.sqlite");
    let r44 = migrate_sqlite_to_before_r44(&mut clean);
    clean
        .run_migration(r44.as_ref())
        .expect("clean SQLite R4.4 chain should run");
    assert_sqlite_schema(&mut clean);
    assert_sqlite_client_request_keyset_index(&mut clean);

    let (_temp_dir, mut connection) = open_test_sqlite_connection("r44-populated.sqlite");
    let r44 = migrate_sqlite_to_before_r44(&mut connection);
    connection
        .batch_execute("DROP INDEX idx_request_record_client_request_time")
        .expect("SQLite fixture should simulate an R4.1 database without the new index");
    seed_sqlite_r43_state(&mut connection);
    connection
        .run_migration(r44.as_ref())
        .expect("R4.4 SQLite migration should run");
    assert_sqlite_schema(&mut connection);
    assert_sqlite_client_request_keyset_index(&mut connection);
    assert_configuration_preserved_sqlite(&mut connection);
    assert_cleared_sqlite(&mut connection);

    insert_record_and_diagnostics(&mut connection);
    assert_negative_contracts(&mut connection);
    assert_immutable_and_cascade_sqlite(&mut connection);

    connection
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R4.4 SQLite down migration should run");
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_evidence_envelope_receipt')"
        ),
        6
    );
    assert_sqlite_client_request_keyset_index(&mut connection);
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record"
        ),
        0,
        "R4.4 down must restore an empty R4.3 evidence shape"
    );
    assert_configuration_preserved_sqlite(&mut connection);
    insert_r43_shape_evidence(&mut connection);
    connection
        .run_migration(r44.as_ref())
        .expect("R4.4 SQLite re-upgrade should run");
    assert_sqlite_schema(&mut connection);
    assert_sqlite_client_request_keyset_index(&mut connection);
    assert_cleared_sqlite(&mut connection);
    assert_configuration_preserved_sqlite(&mut connection);
}

#[test]
fn sqlite_r44_failed_cutover_rolls_back_destructive_deletes_and_v2_receipt_drop() {
    let (_temp_dir, mut connection) = open_test_sqlite_connection("r44-rollback.sqlite");
    let r44 = migrate_sqlite_to_before_r44(&mut connection);
    seed_sqlite_r43_state(&mut connection);
    install_late_cutover_failure_fixture(&mut connection);

    assert!(connection.run_migration(r44.as_ref()).is_err());
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_evidence_envelope_receipt')"
        ),
        6
    );
    assert_configuration_preserved_sqlite(&mut connection);
}

#[test]
fn r44_migrations_use_only_relational_typed_diagnostic_storage() {
    for (name, migration) in [
        (
            "SQLite up",
            include_str!("../migrations/sqlite/2026-08-20-090000_transform_evidence_v2/up.sql"),
        ),
        (
            "PostgreSQL up",
            include_str!("../migrations/postgres/2026-08-20-090000_transform_evidence_v2/up.sql"),
        ),
    ] {
        for forbidden in ["context_json", "details_json", "payload_json", "JSONB"] {
            assert!(
                !migration
                    .to_ascii_uppercase()
                    .contains(&forbidden.to_ascii_uppercase()),
                "{name} contains forbidden storage {forbidden}"
            );
        }
        for table in DIAGNOSTIC_TABLES {
            assert!(
                migration.contains(&format!("CREATE TABLE {table}")),
                "{name} missing {table}"
            );
        }
        let transform_section = migration
            .split("CREATE TABLE request_diagnostic_transform_segment")
            .nth(1)
            .and_then(|section| {
                section
                    .split("CREATE TABLE request_diagnostic_truncation")
                    .next()
            })
            .expect("Transform table section must be bounded");
        for forbidden in [
            "JSON",
            "HEADER_",
            "BODY_",
            "SSE_",
            "PAYLOAD_JSON",
            "PAYLOAD_TEXT",
            "PAYLOAD_BYTES",
            "PAYLOAD_SHA",
            "SAFE_SUMMARY",
            "SHA256",
            "SECRET",
            "BYTE_COUNT",
            "CONTEXT",
        ] {
            assert!(
                !transform_section
                    .to_ascii_uppercase()
                    .contains(&forbidden.to_ascii_uppercase()),
                "{name} Transform detail contains forbidden field class {forbidden}"
            );
        }
    }
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL database"]
fn postgres_r44_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R4.4 database should be reachable");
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
        let r44 = migrate_postgres_to_before_r44(&mut connection);
        connection
            .run_migration(r44.as_ref())
            .expect("clean PostgreSQL baseline plus R4.4 should run");
        assert_postgres_schema(&mut connection);
        assert_postgres_client_request_keyset_index(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r44 = migrate_postgres_to_before_r44(&mut connection);
        connection
            .batch_execute("DROP INDEX idx_request_record_client_request_time")
            .expect("PostgreSQL fixture should simulate an R4.1 database without the new index");
        seed_postgres_r43_state(&mut connection);
        connection
            .run_migration(r44.as_ref())
            .expect("R4.4 PostgreSQL migration should run");
        assert_postgres_schema(&mut connection);
        assert_postgres_client_request_keyset_index(&mut connection);
        assert_configuration_preserved_postgres(&mut connection);
        assert_cleared_postgres(&mut connection);
        insert_record_and_diagnostics(&mut connection);
        assert_negative_contracts(&mut connection);
        assert_immutable_and_cascade_postgres(&mut connection);

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R4.4 PostgreSQL down migration should run");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema()
                   AND table_name = 'request_evidence_envelope_receipt'"
            ),
            6
        );
        assert_postgres_client_request_keyset_index(&mut connection);
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record"
            ),
            0,
            "R4.4 down must restore an empty R4.3 evidence shape"
        );
        assert_configuration_preserved_postgres(&mut connection);
        insert_r43_shape_evidence(&mut connection);
        connection
            .run_migration(r44.as_ref())
            .expect("R4.4 PostgreSQL re-upgrade should run");
        assert_postgres_schema(&mut connection);
        assert_postgres_client_request_keyset_index(&mut connection);
        assert_cleared_postgres(&mut connection);
        assert_configuration_preserved_postgres(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL rollback phase should reset");
        let r44 = migrate_postgres_to_before_r44(&mut connection);
        seed_postgres_r43_state(&mut connection);
        install_late_cutover_failure_fixture(&mut connection);
        assert!(connection.run_migration(r44.as_ref()).is_err());
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record"
            ),
            1
        );
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
            ),
            1
        );
        assert_configuration_preserved_postgres(&mut connection);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
