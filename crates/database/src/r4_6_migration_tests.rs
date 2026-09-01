use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactInitialManifestV4, ArtifactKindV4,
    ArtifactObjectKeyV1, CompleteArtifactManifestInputV4, RequestRecordId,
};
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

const R46_VERSION: &str = "20260820180000";
const R47_VERSION: &str = "20260821090000";
const R48_VERSION: &str = "20260821120000";
const POSTGRES_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
const POSTGRES_DATABASE: &str = "cyder_r1_migration_smoke";
const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OBJECT_DIGEST: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
const OBJECT_KEY: &str =
    "objects/v1/9f/1c/9f1cc9e5-12f7-45eb-a020-71a0b742fef9/downstream-request.body.gz";
const UPSTREAM_RESPONSE_KEY: &str =
    "objects/v1/9f/1c/9f1cc9e5-12f7-45eb-a020-71a0b742fef9/upstream-response.body.gz";

const PRESERVED_TABLES: [&str; 14] = [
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
];

const CLEARED_TABLES: [&str; 10] = [
    "request_record",
    "request_evidence_envelope_receipt",
    "request_diagnostic_event",
    "request_diagnostic_source",
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_http_status_rollup_minute",
    "metric_cost_rollup_minute",
    "api_key_rollup_daily",
    "api_key_rollup_monthly",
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

fn migrate_sqlite_to_before_r46(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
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
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R4.6 should run");
    r46
}

fn migrate_postgres_to_before_r46(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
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
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R4.6 should run");
    r46
}

fn seed_sqlite_r45_state(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&seed_r45_state_sql(
            "X'01'",
            "X'000000000000000000000000000000000000000000000000'",
        ))
        .expect("SQLite R4.5 state should seed");
}

fn seed_postgres_r45_state(connection: &mut PgConnection) {
    connection
        .batch_execute(&seed_r45_state_sql(
            "decode('01', 'hex')",
            "decode('000000000000000000000000000000000000000000000000', 'hex')",
        ))
        .expect("PostgreSQL R4.5 state should seed");
}

fn seed_r45_state_sql(ciphertext: &str, nonce: &str) -> String {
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
        VALUES ('R46A', 0, 'preserved-recovery-verifier', 1);

        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (1, 'r46-api-key-hash', 'cyde', 'last', 'R4.6 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO api_key_rollup_daily VALUES
            (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
        INSERT INTO api_key_rollup_monthly VALUES
            (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);

        INSERT INTO cost_catalogs (id, name, created_at, updated_at)
            VALUES (10, 'R4.6 catalog', 1, 1);
        INSERT INTO cost_catalog_versions (
            id, catalog_id, version, currency, effective_from, first_used_at,
            is_archived, is_enabled, created_at, updated_at
        ) VALUES (11, 10, 'v1', 'USD', 1, 777, FALSE, TRUE, 1, 1);

        INSERT INTO provider (
            id, provider_key, name, is_enabled, created_at, updated_at,
            provider_api_key_mode
        ) VALUES (20, 'r46-provider', 'R4.6 Provider', TRUE, 1, 1, 'QUEUE');
        INSERT INTO provider_api_key (
            id, provider_id, description, key_prefix, key_last4,
            secret_ciphertext, secret_nonce, secret_format_version,
            secret_key_fingerprint, secret_hmac,
            is_enabled, created_at, updated_at
        ) VALUES (
            21, 20, 'preserved credential', 'sk-r46', '0045',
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
            22, 20, 'OPENAI_COMPATIBLE', 'https://r46.example/v1', FALSE,
            TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1
        );
        INSERT INTO model (
            id, provider_id, cost_catalog_id, model_name, real_model_name,
            model_kind, source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (23, 20, 10, 'r46-model', 'r46-real', 'CHAT', 'EXPLICIT', TRUE, 1, 1);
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
            41, '{REQUEST_ID}', 1, 'R4.6 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 125, 130, 25
        );
        INSERT INTO request_diagnostic_event VALUES
            (1, '{REQUEST_ID}', 41, 1, 'SOURCE', 'capability',
             'SOURCE_SELECTED', 2, 1, 'event', FALSE, 5);
        INSERT INTO request_diagnostic_source VALUES
            (1, TRUE, 'INHERIT_ALL', 'OPENAI', 'PROTOCOL_MATCH', NULL, 22, 1, 1, 1);
        INSERT INTO request_artifact VALUES (
            41, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
            0, 20, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '{OBJECT_KEY}',
            'PRESENT', 120, 120, NULL
        );
        INSERT INTO request_evidence_envelope_receipt
            (request_id, request_record_id, schema_version, content_sha256,
             diagnostic_event_count, artifact_count, persisted_at)
        VALUES ('{REQUEST_ID}', 41, 4, '{DIGEST}', 1, 1, 130);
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

fn insert_v5_request_record(connection: &mut impl SimpleConnection, record_id: i64) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, actual_response_mode, downstream_http_status,
                status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                {record_id}, '{REQUEST_ID}', 1, 'R4.6 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                'NON_STREAMING', 200, 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 225, 230, 25
            );
            "#
        ))
        .expect("RequestRecord fixture should insert");
}

fn insert_v5_artifacts_and_receipt(connection: &mut impl SimpleConnection) {
    insert_v5_request_record(connection, 42);
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_artifact VALUES (
                42, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL,
                'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
                0, 20, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '{OBJECT_KEY}',
                'PRESENT', 200, 200, NULL
            );
            INSERT INTO request_artifact VALUES (
                42, 'UPSTREAM_REQUEST', 'FAILED', 'OBJECT_WRITE_FAILED',
                'EXACT_APPLICATION_BODY_V1', NULL, 'JSON', 'IDENTITY',
                2, NULL, NULL, NULL, NULL, NULL,
                'NOT_CREATED', 201, 201, NULL
            );
            INSERT INTO request_artifact VALUES (
                42, 'UPSTREAM_RESPONSE', 'COMPLETE', NULL,
                'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
                3, 23, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '{UPSTREAM_RESPONSE_KEY}',
                'PRESENT', 202, 202, NULL
            );
            INSERT INTO request_artifact VALUES (
                42, 'DOWNSTREAM_RESPONSE', 'FAILED', 'BODY_BUILD_FAILED',
                'EXACT_APPLICATION_BODY_V1', NULL, 'UNKNOWN', 'IDENTITY',
                NULL, NULL, NULL, NULL, NULL, NULL,
                'NOT_CREATED', 203, 203, NULL
            );
            INSERT INTO request_evidence_envelope_receipt VALUES
                ('{REQUEST_ID}', 42, 5, '{DIGEST}', 0, 4, 230);
            "#
        ))
        .expect("valid four-stage Artifact rows and receipt v5 should insert");
}

fn insert_r45_shape_evidence(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                43, '{REQUEST_ID}', 1, 'R4.6 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 225, 230, 25
            );
            INSERT INTO request_artifact VALUES (
                43, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL,
                'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
                0, 20, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '{OBJECT_KEY}',
                'PRESENT', 200, 200, NULL
            );
            "#,
        ))
        .expect("down-migrated R4.5 RequestRecord and Artifact should insert");
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES \
             ('{REQUEST_ID}', 43, 4, '{DIGEST}', 0, 1, 230)"
        ))
        .expect("down-migrated empty R4.5 receipt shape should accept v4");
}

fn assert_configuration_preserved_sqlite(connection: &mut SqliteConnection) {
    for table in PRESERVED_TABLES {
        assert_eq!(
            count_sqlite(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "SQLite R4.6 migration must preserve {table}"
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
    for table in PRESERVED_TABLES {
        assert_eq!(
            count_postgres(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "PostgreSQL R4.6 migration must preserve {table}"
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
    for table in CLEARED_TABLES {
        assert_eq!(
            count_sqlite(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "SQLite R4.6 migration must clear {table}"
        );
    }
    assert_eq!(
        count_sqlite(connection, "SELECT COUNT(*) AS count FROM request_artifact"),
        0
    );
}

fn assert_cleared_postgres(connection: &mut PgConnection) {
    for table in CLEARED_TABLES {
        assert_eq!(
            count_postgres(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "PostgreSQL R4.6 migration must clear {table}"
        );
    }
    assert_eq!(
        count_postgres(connection, "SELECT COUNT(*) AS count FROM request_artifact"),
        0
    );
}

fn assert_sqlite_schema(connection: &mut SqliteConnection) {
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_record')
             WHERE name IN ('actual_response_mode', 'downstream_http_status')"
        ),
        2
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')"
        ),
        18
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_evidence_envelope_receipt')"
        ),
        7
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')
             WHERE pk > 0"
        ),
        2
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_list('request_artifact')
             WHERE \"table\" = 'request_record' AND \"from\" = 'request_record_id'
               AND on_delete = 'CASCADE' AND on_update = 'RESTRICT'"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'trigger' AND tbl_name = 'request_artifact'"
        ),
        3
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')
             WHERE lower(name) IN ('body', 'body_chunk', 'payload_json', 'manifest_json')
                OR upper(type) LIKE '%JSON%' OR upper(type) LIKE '%BLOB%'"
        ),
        0
    );
}

fn assert_postgres_schema(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'request_record'
               AND column_name IN ('actual_response_mode', 'downstream_http_status')"
        ),
        2
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM pg_type WHERE typname = 'actual_response_mode_enum'"
        ),
        1
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'request_artifact'"
        ),
        18
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND table_name = 'request_evidence_envelope_receipt'"
        ),
        7
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count
             FROM information_schema.table_constraints tc
             JOIN information_schema.key_column_usage kcu
               ON tc.constraint_name = kcu.constraint_name
              AND tc.constraint_schema = kcu.constraint_schema
             WHERE tc.constraint_schema = current_schema()
               AND tc.table_name = 'request_artifact'
               AND tc.constraint_type = 'PRIMARY KEY'"
        ),
        2
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM pg_trigger
             WHERE NOT tgisinternal AND tgname IN (
                'validate_request_artifact_initial_insert',
                'validate_request_artifact_update'
             )"
        ),
        2
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'request_artifact'
               AND (lower(column_name) IN ('body', 'body_chunk', 'payload_json', 'manifest_json')
                    OR data_type IN ('json', 'jsonb', 'bytea'))"
        ),
        0
    );
}

fn assert_artifact_negative_contracts(connection: &mut impl SimpleConnection) {
    let invalid_rows = [
        "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_RESPONSE', 'FAILED', \
             'BODY_BUILD_FAILED', 'EXACT_APPLICATION_BODY_V1', NULL, 'UNKNOWN', 'IDENTITY', \
             NULL, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', 1, 1, NULL)"
            .to_string(),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_RESPONSE', 'FAILED', \
             'OBJECT_WRITE_FAILED', 'EXACT_APPLICATION_BODY_V1', NULL, 'JSON', 'GZIP', \
             1, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', 1, 1, NULL)"
        ),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'PARTIAL', \
             'OBJECT_WRITE_FAILED', 'EXACT_APPLICATION_BODY_V1', NULL, 'JSON', 'IDENTITY', \
             1, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', 1, 1, NULL)"
        ),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'COMPLETE', NULL, \
             'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY', 1, 20, \
             '{DIGEST}', '{OBJECT_DIGEST}', 'S3', '{OBJECT_KEY}', 'PRESENT', 1, 1, NULL)"
        ),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'COMPLETE', NULL, \
             'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY', 1, 20, \
             '{}', '{OBJECT_DIGEST}', 'LOCAL', '{}', 'PRESENT', 1, 1, NULL)",
            "A".repeat(64),
            OBJECT_KEY.replace("downstream-request", "upstream-request")
        ),
        "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'FAILED', \
         'BODY_READ_FAILED', 'EXACT_APPLICATION_BODY_V1', NULL, 'UNKNOWN', 'IDENTITY', \
         1, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', 1, 1, NULL)"
            .to_string(),
        "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'FAILED', \
         'WRITER_UNAVAILABLE', 'EXACT_APPLICATION_BODY_V1', NULL, 'JSON', 'IDENTITY', \
         NULL, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', 1, 1, NULL)"
            .to_string(),
        "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'FAILED', \
         'OBJECT_WRITE_FAILED', 'EXACT_APPLICATION_BODY_V1', NULL, 'JSON', 'IDENTITY', \
         1, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', -1, 1, NULL)"
            .to_string(),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'COMPLETE', NULL, \
             'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY', 1, 20, \
             '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '../outside', 'PRESENT', 1, 1, NULL)"
        ),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'UPSTREAM_REQUEST', 'COMPLETE', NULL, \
             'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY', 1, 20, \
             '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '{}', 'MISSING', 1, 1, NULL)",
            OBJECT_KEY.replace("downstream-request", "upstream-request")
        ),
        format!(
            "INSERT INTO request_artifact VALUES (42, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL, \
             'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY', 0, 20, \
             '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL', '{OBJECT_KEY}', 'PRESENT', 1, 1, NULL)"
        ),
        "INSERT INTO request_artifact VALUES (9999, 'UPSTREAM_REQUEST', 'FAILED', \
         'OBJECT_WRITE_FAILED', 'EXACT_APPLICATION_BODY_V1', NULL, 'JSON', 'IDENTITY', \
         1, NULL, NULL, NULL, NULL, NULL, 'NOT_CREATED', 1, 1, NULL)"
            .to_string(),
    ];
    for invalid in invalid_rows {
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "invalid Artifact row must fail: {invalid}"
        );
    }

    for invalid in [
        format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES \
             ('018f0f52-9f87-7d6b-bc11-493b7a1a4fb2', 42, 4, '{DIGEST}', 0, 0, 1)"
        ),
        format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES \
             ('018f0f52-9f87-7d6b-bc11-493b7a1a4fb3', 42, 5, '{DIGEST}', 0, 5, 1)"
        ),
    ] {
        assert!(connection.batch_execute(&invalid).is_err());
    }
    assert!(
        connection
            .batch_execute("UPDATE request_evidence_envelope_receipt SET schema_version = 4")
            .is_err()
    );
    assert!(
        connection
            .batch_execute("UPDATE request_evidence_envelope_receipt SET artifact_count = 5")
            .is_err()
    );

    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET content_type = 'TEXT' \
                 WHERE request_record_id = 42 AND artifact_kind = 'DOWNSTREAM_REQUEST'"
            )
            .is_err()
    );
    connection
        .batch_execute(
            "UPDATE request_artifact SET object_state = 'MISSING', object_state_updated_at = 201 \
             WHERE request_record_id = 42 AND artifact_kind = 'DOWNSTREAM_REQUEST';
             UPDATE request_artifact SET object_state = 'PRESENT', object_state_updated_at = 202, \
                 last_verified_at = 202 \
             WHERE request_record_id = 42 AND artifact_kind = 'DOWNSTREAM_REQUEST';
             UPDATE request_artifact SET object_state = 'CORRUPT', object_state_updated_at = 203 \
             WHERE request_record_id = 42 AND artifact_kind = 'DOWNSTREAM_REQUEST';",
        )
        .expect("legal PRESENT/MISSING/CORRUPT lifecycle should succeed");
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET object_state = 'PRESENT', object_state_updated_at = 204 \
                 WHERE request_record_id = 42 AND artifact_kind = 'DOWNSTREAM_REQUEST'"
            )
            .is_err()
    );
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET object_state = 'PRESENT', object_state_updated_at = 202 \
                 WHERE request_record_id = 42 AND artifact_kind = 'UPSTREAM_REQUEST'"
            )
            .is_err()
    );
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET last_verified_at = 201 \
                 WHERE request_record_id = 42 AND artifact_kind = 'DOWNSTREAM_REQUEST'"
            )
            .is_err()
    );
}

fn assert_actual_response_contracts(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(
            "INSERT INTO request_record (
                    record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                    api_key_last4, operation, downstream_protocol, stream_mode,
                    downstream_method, actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility, received_at, completed_at,
                    persisted_at, total_duration_ms
                 ) VALUES (
                    44, '4f1cc9e5-12f7-45eb-a020-71a0b742fef4', 1,
                    'R4.6 key', 'cyde', 'last', 'MODELS_LIST', 'OPENAI',
                    'NON_STREAMING', 'GET', 'STREAMING', 200, 'SUCCESS',
                    'downstream_send', 'body_started', 1, 2, 3, 1
                 );
             INSERT INTO request_record (
                    record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                    api_key_last4, operation, downstream_protocol, stream_mode,
                    downstream_method, actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility, error_code, error_http_status,
                    error_summary, error_summary_truncated, error_summary_original_bytes,
                    received_at, completed_at, persisted_at, total_duration_ms
                 ) VALUES (
                    45, '5f1cc9e5-12f7-45eb-a020-71a0b742fef5', 1,
                    'R4.6 key', 'cyde', 'last', 'GENERATION', 'OPENAI',
                    'NON_STREAMING', 'POST', 'NOT_FORMED', NULL, 'ERROR',
                    'connect', 'not_visible', 'upstream_connect_error', 502,
                    'safe', FALSE, 4, 1, 2, 3, 1
                 );",
        )
        .expect("actual-mode visibility and not-formed error combinations should insert");

    for (record_id, request_id, mode, status) in [
        (
            46,
            "6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
            "NOT_FORMED",
            "200",
        ),
        (
            47,
            "7f1cc9e5-12f7-45eb-a020-71a0b742fef7",
            "NON_STREAMING",
            "NULL",
        ),
        (
            48,
            "8f1cc9e5-12f7-45eb-a020-71a0b742fef8",
            "STREAMING",
            "600",
        ),
        (
            49,
            "af1cc9e5-12f7-45eb-a020-71a0b742fefa",
            "UNKNOWN",
            "NULL",
        ),
        (
            50,
            "bf1cc9e5-12f7-45eb-a020-71a0b742fefb",
            "NOT_FORMED",
            "NULL",
        ),
    ] {
        let invalid = format!(
            "INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, actual_response_mode, downstream_http_status,
                status, terminal_stage, visibility, received_at, completed_at,
                persisted_at, total_duration_ms
             ) VALUES (
                {record_id}, '{request_id}', 1, 'R4.6 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', '{mode}', {status},
                'SUCCESS', 'downstream_send', 'headers_committed', 1, 2, 3, 1
             )"
        );
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "invalid actual response combination must fail: {mode}/{status}"
        );
    }

    connection
        .batch_execute("DELETE FROM request_record WHERE record_id IN (44, 45)")
        .expect("actual response fixtures should clean up");
}

fn assert_cascade_sqlite(connection: &mut SqliteConnection) {
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 42")
        .expect("SQLite RequestRecord cascade should succeed");
    assert_eq!(
        count_sqlite(connection, "SELECT COUNT(*) AS count FROM request_artifact"),
        0
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0
    );
}

fn assert_cascade_postgres(connection: &mut PgConnection) {
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 42")
        .expect("PostgreSQL RequestRecord cascade should succeed");
    assert_eq!(
        count_postgres(connection, "SELECT COUNT(*) AS count FROM request_artifact"),
        0
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0
    );
}

fn install_sqlite_late_cutover_failure_fixture(connection: &mut SqliteConnection) {
    connection
        .batch_execute("ALTER TABLE request_record ADD COLUMN downstream_http_status INTEGER")
        .expect("SQLite late cutover conflict should install");
}

fn install_postgres_late_cutover_failure_fixture(connection: &mut PgConnection) {
    connection
        .batch_execute("CREATE TYPE actual_response_mode_enum AS ENUM ('CONFLICT')")
        .expect("PostgreSQL late cutover conflict should install");
}

#[test]
fn sqlite_r46_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact() {
    let (_clean_temp, mut clean) = open_test_sqlite_connection("r46-clean.sqlite");
    let clean_r46 = migrate_sqlite_to_before_r46(&mut clean);
    clean
        .run_migration(clean_r46.as_ref())
        .expect("clean SQLite R4.6 chain should run");
    assert_sqlite_schema(&mut clean);

    let (_temp_dir, mut connection) = open_test_sqlite_connection("r46-populated.sqlite");
    let r46 = migrate_sqlite_to_before_r46(&mut connection);
    seed_sqlite_r45_state(&mut connection);
    connection
        .run_migration(r46.as_ref())
        .expect("R4.6 SQLite migration should run");
    assert_sqlite_schema(&mut connection);
    assert_configuration_preserved_sqlite(&mut connection);
    assert_cleared_sqlite(&mut connection);

    insert_v5_artifacts_and_receipt(&mut connection);
    assert_actual_response_contracts(&mut connection);
    assert_artifact_negative_contracts(&mut connection);
    assert_cascade_sqlite(&mut connection);

    connection
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R4.6 SQLite down migration should run");
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_evidence_envelope_receipt')"
        ),
        7
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')"
        ),
        18
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_record')
             WHERE name IN ('actual_response_mode', 'downstream_http_status')"
        ),
        0
    );
    assert_configuration_preserved_sqlite(&mut connection);
    insert_r45_shape_evidence(&mut connection);
    connection
        .run_migration(r46.as_ref())
        .expect("R4.6 SQLite re-upgrade should run");
    assert_sqlite_schema(&mut connection);
    assert_cleared_sqlite(&mut connection);
    assert_configuration_preserved_sqlite(&mut connection);

    let (_rollback_temp, mut rollback) = open_test_sqlite_connection("r46-rollback.sqlite");
    let r46 = migrate_sqlite_to_before_r46(&mut rollback);
    seed_sqlite_r45_state(&mut rollback);
    install_sqlite_late_cutover_failure_fixture(&mut rollback);
    assert!(rollback.run_migration(r46.as_ref()).is_err());
    assert_eq!(
        count_sqlite(
            &mut rollback,
            "SELECT COUNT(*) AS count FROM request_record"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            &mut rollback,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            &mut rollback,
            "SELECT COUNT(*) AS count FROM request_artifact"
        ),
        1
    );
    for table in CLEARED_TABLES[4..].iter() {
        assert_eq!(
            count_sqlite(
                &mut rollback,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "failed SQLite cutover must roll back {table} deletion"
        );
    }
    assert_configuration_preserved_sqlite(&mut rollback);
}

#[test]
fn r46_migrations_use_only_typed_request_artifact_metadata() {
    for (name, migration) in [
        (
            "SQLite up",
            include_str!(
                "../migrations/sqlite/2026-08-20-180000_non_stream_response_evidence/up.sql"
            ),
        ),
        (
            "PostgreSQL up",
            include_str!(
                "../migrations/postgres/2026-08-20-180000_non_stream_response_evidence/up.sql"
            ),
        ),
    ] {
        let upper = migration.to_ascii_uppercase();
        for required in [
            "CREATE TABLE REQUEST_ARTIFACT",
            "DOWNSTREAM_REQUEST",
            "UPSTREAM_REQUEST",
            "UPSTREAM_RESPONSE",
            "DOWNSTREAM_RESPONSE",
            "BODY_DECODE_FAILED",
            "BODY_BUILD_FAILED",
            "ACTUAL_RESPONSE_MODE",
            "DOWNSTREAM_HTTP_STATUS",
            "SCHEMA_VERSION = 5",
            "COMPLETE",
            "FAILED",
            "GZIP_V1",
            "LOCAL",
            "ARTIFACT_COUNT",
        ] {
            assert!(upper.contains(required), "{name} is missing {required}");
        }
        for forbidden in [
            "JSONB",
            " BYTEA",
            " BLOB",
            "PAYLOAD_JSON",
            "MANIFEST_JSON",
            "PARTIAL",
            "'S3'",
        ] {
            assert!(
                !upper.contains(forbidden),
                "{name} contains forbidden {forbidden}"
            );
        }
    }
}

#[test]
fn request_artifact_row_mapping_is_typed_and_safe() {
    use crate::request_artifact::{NewRequestArtifactRow, RequestArtifactRow};

    let request_id = RequestRecordId::parse(REQUEST_ID).expect("request id should parse");
    let manifest = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        object_key: ArtifactObjectKeyV1::for_request(
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        ),
        request_id,
        artifact_kind: ArtifactKindV4::DownstreamRequest,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: 0,
        stored_size_bytes: 20,
        content_sha256: DIGEST.to_string(),
        object_sha256: OBJECT_DIGEST.to_string(),
        storage_backend: cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
        captured_at: 200,
    })
    .expect("manifest should be valid");
    let new = NewRequestArtifactRow::try_from_manifest(42, &manifest).expect("manifest should map");
    let row = RequestArtifactRow {
        request_record_id: new.request_record_id,
        artifact_kind: new.artifact_kind,
        capture_outcome: new.capture_outcome,
        partial_reason: new.partial_reason,
        failure_code: new.failure_code,
        body_representation: new.body_representation,
        storage_format: new.storage_format,
        content_type: new.content_type,
        content_encoding: new.content_encoding,
        original_size_bytes: new.original_size_bytes,
        stored_size_bytes: new.stored_size_bytes,
        content_sha256: new.content_sha256,
        object_sha256: new.object_sha256,
        storage_backend: new.storage_backend,
        object_key: new.object_key,
        object_state: new.object_state,
        captured_at: new.captured_at,
        object_state_updated_at: new.object_state_updated_at,
        last_verified_at: new.last_verified_at,
    };
    assert_eq!(
        row.try_into_persisted(REQUEST_ID)
            .expect("row should reconstruct")
            .initial_manifest,
        manifest
    );
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL database"]
fn postgres_r46_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R4.6 database should be reachable");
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
        let clean_r46 = migrate_postgres_to_before_r46(&mut connection);
        connection
            .run_migration(clean_r46.as_ref())
            .expect("clean PostgreSQL baseline plus R4.6 should run");
        assert_postgres_schema(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r46 = migrate_postgres_to_before_r46(&mut connection);
        seed_postgres_r45_state(&mut connection);
        connection
            .run_migration(r46.as_ref())
            .expect("R4.6 PostgreSQL migration should run");
        assert_postgres_schema(&mut connection);
        assert_configuration_preserved_postgres(&mut connection);
        assert_cleared_postgres(&mut connection);

        insert_v5_artifacts_and_receipt(&mut connection);
        assert_actual_response_contracts(&mut connection);
        assert_artifact_negative_contracts(&mut connection);
        assert_cascade_postgres(&mut connection);

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R4.6 PostgreSQL down migration should run");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema()
                   AND table_name = 'request_evidence_envelope_receipt'"
            ),
            7
        );
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'request_artifact'"
            ),
            18
        );
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'request_record'
                   AND column_name IN ('actual_response_mode', 'downstream_http_status')"
            ),
            0
        );
        assert_configuration_preserved_postgres(&mut connection);
        insert_r45_shape_evidence(&mut connection);
        connection
            .run_migration(r46.as_ref())
            .expect("R4.6 PostgreSQL re-upgrade should run");
        assert_postgres_schema(&mut connection);
        assert_cleared_postgres(&mut connection);
        assert_configuration_preserved_postgres(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL rollback phase should reset");
        let r46 = migrate_postgres_to_before_r46(&mut connection);
        seed_postgres_r45_state(&mut connection);
        install_postgres_late_cutover_failure_fixture(&mut connection);
        assert!(connection.run_migration(r46.as_ref()).is_err());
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
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_artifact"
            ),
            1
        );
        for table in CLEARED_TABLES[4..].iter() {
            assert_eq!(
                count_postgres(
                    &mut connection,
                    &format!("SELECT COUNT(*) AS count FROM {table}")
                ),
                1,
                "failed PostgreSQL cutover must roll back {table} deletion"
            );
        }
        assert_configuration_preserved_postgres(&mut connection);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
