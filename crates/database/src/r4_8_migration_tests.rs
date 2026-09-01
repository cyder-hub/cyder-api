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

const R48_VERSION: &str = "20260821120000";
const POSTGRES_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
const POSTGRES_DATABASE: &str = "cyder_r1_migration_smoke";
const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
const PROBE_REQUEST_ID: &str = "af1cc9e5-12f7-45eb-a020-71a0b742fefa";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OBJECT_DIGEST: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
const LOCAL_KEY: &str =
    "objects/v1/af/1c/af1cc9e5-12f7-45eb-a020-71a0b742fefa/downstream-request.body.gz";
const S3_KEY: &str =
    "objects/v1/af/1c/af1cc9e5-12f7-45eb-a020-71a0b742fefa/upstream-request.body.gz";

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

fn migrate_sqlite_to_before_r48(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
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
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R4.8 should run");
    r48
}

fn migrate_postgres_to_before_r48(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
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
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R4.8 should run");
    r48
}

fn populated_v3_state_sql() -> String {
    format!(
        r#"
        INSERT INTO manager_credential (
            manager_id, manager_subject, password_verifier, credential_epoch,
            created_at, updated_at
        ) VALUES (
            0, 'admin', 'r48-preserved-verifier',
            '018fa7d8-6a00-7c9a-8f7e-222222222222', 1, 1
        );
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (1, 'r48-api-key-hash', 'cyde', 'last', 'R4.8 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO api_key_rollup_daily VALUES
            (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
        INSERT INTO api_key_rollup_monthly VALUES
            (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);

        INSERT INTO cost_catalogs (id, name, created_at, updated_at)
            VALUES (10, 'R4.8 catalog', 1, 1);
        INSERT INTO cost_catalog_versions (
            id, catalog_id, version, currency, effective_from, first_used_at,
            is_archived, is_enabled, created_at, updated_at
        ) VALUES (11, 10, 'v1', 'USD', 1, 777, FALSE, TRUE, 1, 1);

        INSERT INTO provider (
            id, provider_key, name, is_enabled, created_at, updated_at,
            provider_api_key_mode
        ) VALUES (20, 'r48-provider', 'R4.8 Provider', TRUE, 1, 1, 'QUEUE');
        INSERT INTO upstream_source (
            id, provider_id, profile_type, base_url, use_proxy,
            chat_completions_enabled, embeddings_enabled, rerank_enabled,
            is_enabled, is_default, created_at, updated_at
        ) VALUES (
            22, 20, 'OPENAI_COMPATIBLE', 'https://r48.example/v1', FALSE,
            TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1
        );
        INSERT INTO model (
            id, provider_id, cost_catalog_id, model_name, real_model_name,
            model_kind, source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (23, 20, 10, 'r48-model', 'r48-real', 'CHAT', 'EXPLICIT', TRUE, 1, 1);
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
            received_at, completed_at, persisted_at, total_duration_ms,
            downstream_http_status, actual_response_mode
        ) VALUES (
            71, '{REQUEST_ID}', 1, 'R4.8 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 125, 130, 25,
            200, 'NON_STREAMING'
        );
        INSERT INTO request_diagnostic_event VALUES
            (1, '{REQUEST_ID}', 71, 1, 'SOURCE', 'capability',
             'SOURCE_SELECTED', 2, 1, 'event', FALSE, 5);
        INSERT INTO request_diagnostic_source VALUES
            (1, TRUE, 'INHERIT_ALL', 'OPENAI', 'PROTOCOL_MATCH', NULL, 22, 1, 1, 1);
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
            'objects/v1/9f/1c/{REQUEST_ID}/downstream-request.body.gz',
            'PRESENT', 120, 120, NULL
        );
        INSERT INTO request_evidence_envelope_receipt
            (request_id, request_record_id, schema_version, content_sha256,
             diagnostic_event_count, artifact_count, persisted_at)
        VALUES ('{REQUEST_ID}', 71, 6, '{DIGEST}', 1, 1, 130);
        INSERT INTO metric_ingested_request_record VALUES (71, 100, 125, 131);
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

fn insert_probe_request_sql() -> String {
    format!(
        "INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms,
            downstream_http_status, actual_response_mode
        ) VALUES (
            72, '{PROBE_REQUEST_ID}', 1, 'R4.8 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 200, 225, 230, 25,
            200, 'NON_STREAMING'
        );"
    )
}

fn readable_artifact_sql(kind: &str, backend: &str, key: &str) -> String {
    format!(
        "INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, partial_reason,
            failure_code, body_representation, storage_format, content_type,
            content_encoding, original_size_bytes, stored_size_bytes,
            content_sha256, object_sha256, storage_backend, object_key,
            object_state, captured_at, object_state_updated_at, last_verified_at
        ) VALUES (
            72, '{kind}', 'COMPLETE', NULL, NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
            0, 20, '{DIGEST}', '{OBJECT_DIGEST}', '{backend}', '{key}',
            'PRESENT', 200, 200, NULL
        );"
    )
}

const DERIVED_TABLES: [&str; 11] = [
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_http_status_rollup_minute",
    "metric_cost_rollup_minute",
    "api_key_rollup_daily",
    "api_key_rollup_monthly",
    "request_record",
    "request_diagnostic_event",
    "request_diagnostic_source",
    "request_artifact",
    "request_evidence_envelope_receipt",
];

const PRESERVED_TABLES: [&str; 11] = [
    "manager_credential",
    "api_key",
    "api_key_acl_rule",
    "cost_catalogs",
    "cost_catalog_versions",
    "provider",
    "upstream_source",
    "model",
    "model_source_binding",
    "request_patch_variant",
    "request_patch_rule",
];

fn assert_sqlite_v4_schema(connection: &mut SqliteConnection) {
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')"
        ),
        19
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'index' AND name = 'ix_request_artifact_object_state'"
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
}

fn assert_postgres_v4_schema(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'request_artifact'"
        ),
        19
    );
}

fn assert_sqlite_v4_contracts(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&insert_probe_request_sql())
        .expect("SQLite probe request should insert");
    connection
        .batch_execute(&readable_artifact_sql(
            "DOWNSTREAM_REQUEST",
            "LOCAL",
            LOCAL_KEY,
        ))
        .expect("SQLite LOCAL Artifact should insert");
    connection
        .batch_execute(&readable_artifact_sql("UPSTREAM_REQUEST", "S3", S3_KEY))
        .expect("SQLite S3 Artifact should insert");
    assert!(
        connection
            .batch_execute(&readable_artifact_sql(
                "UPSTREAM_RESPONSE",
                "GCS",
                "objects/v1/af/1c/af1cc9e5-12f7-45eb-a020-71a0b742fefa/upstream-response.body.gz",
            ))
            .is_err()
    );
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET storage_backend = 'LOCAL'
                 WHERE request_record_id = 72 AND artifact_kind = 'UPSTREAM_REQUEST'"
            )
            .is_err(),
        "SQLite backend identity must be immutable"
    );
    connection
        .batch_execute(
            "UPDATE request_artifact
             SET object_state = 'MISSING', object_state_updated_at = 220, last_verified_at = 220
             WHERE request_record_id = 72 AND artifact_kind = 'UPSTREAM_REQUEST'",
        )
        .expect("SQLite S3 lifecycle transition should remain valid");
    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                 ('{PROBE_REQUEST_ID}', 72, 6, '{DIGEST}', 0, 2, 230)"
            ))
            .is_err(),
        "SQLite receipt V6 must be rejected"
    );
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
             ('{PROBE_REQUEST_ID}', 72, 7, '{DIGEST}', 0, 2, 230)"
        ))
        .expect("SQLite receipt V7 should insert");
}

fn assert_postgres_v4_contracts(connection: &mut PgConnection) {
    connection
        .batch_execute(&insert_probe_request_sql())
        .expect("PostgreSQL probe request should insert");
    connection
        .batch_execute(&readable_artifact_sql(
            "DOWNSTREAM_REQUEST",
            "LOCAL",
            LOCAL_KEY,
        ))
        .expect("PostgreSQL LOCAL Artifact should insert");
    connection
        .batch_execute(&readable_artifact_sql("UPSTREAM_REQUEST", "S3", S3_KEY))
        .expect("PostgreSQL S3 Artifact should insert");
    assert!(
        connection
            .batch_execute(&readable_artifact_sql(
                "UPSTREAM_RESPONSE",
                "GCS",
                "objects/v1/af/1c/af1cc9e5-12f7-45eb-a020-71a0b742fefa/upstream-response.body.gz",
            ))
            .is_err()
    );
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET storage_backend = 'LOCAL'
                 WHERE request_record_id = 72 AND artifact_kind = 'UPSTREAM_REQUEST'"
            )
            .is_err(),
        "PostgreSQL backend identity must be immutable"
    );
    connection
        .batch_execute(
            "UPDATE request_artifact
             SET object_state = 'MISSING', object_state_updated_at = 220, last_verified_at = 220
             WHERE request_record_id = 72 AND artifact_kind = 'UPSTREAM_REQUEST'",
        )
        .expect("PostgreSQL S3 lifecycle transition should remain valid");
    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                 ('{PROBE_REQUEST_ID}', 72, 6, '{DIGEST}', 0, 2, 230)"
            ))
            .is_err(),
        "PostgreSQL receipt V6 must be rejected"
    );
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
             ('{PROBE_REQUEST_ID}', 72, 7, '{DIGEST}', 0, 2, 230)"
        ))
        .expect("PostgreSQL receipt V7 should insert");
}

fn assert_sqlite_v3_down_contract(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&insert_probe_request_sql())
        .expect("SQLite down probe request should insert");
    connection
        .batch_execute(&readable_artifact_sql(
            "DOWNSTREAM_REQUEST",
            "LOCAL",
            LOCAL_KEY,
        ))
        .expect("SQLite down LOCAL Artifact should insert");
    assert!(
        connection
            .batch_execute(&readable_artifact_sql("UPSTREAM_REQUEST", "S3", S3_KEY))
            .is_err(),
        "SQLite down must restore Local-only Artifact v3"
    );
    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                 ('{PROBE_REQUEST_ID}', 72, 7, '{DIGEST}', 0, 1, 230)"
            ))
            .is_err()
    );
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
             ('{PROBE_REQUEST_ID}', 72, 6, '{DIGEST}', 0, 1, 230)"
        ))
        .expect("SQLite down receipt V6 should insert");
}

fn assert_postgres_v3_down_contract(connection: &mut PgConnection) {
    connection
        .batch_execute(&insert_probe_request_sql())
        .expect("PostgreSQL down probe request should insert");
    connection
        .batch_execute(&readable_artifact_sql(
            "DOWNSTREAM_REQUEST",
            "LOCAL",
            LOCAL_KEY,
        ))
        .expect("PostgreSQL down LOCAL Artifact should insert");
    assert!(
        connection
            .batch_execute(&readable_artifact_sql("UPSTREAM_REQUEST", "S3", S3_KEY))
            .is_err(),
        "PostgreSQL down must restore Local-only Artifact v3"
    );
    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                 ('{PROBE_REQUEST_ID}', 72, 7, '{DIGEST}', 0, 1, 230)"
            ))
            .is_err()
    );
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
             ('{PROBE_REQUEST_ID}', 72, 6, '{DIGEST}', 0, 1, 230)"
        ))
        .expect("PostgreSQL down receipt V6 should insert");
}

#[test]
fn sqlite_r48_clean_populated_constraints_transaction_cascade_and_up_down_up_are_exact() {
    let (_clean_temp, mut clean) = open_test_sqlite_connection("r48-clean.sqlite");
    let clean_r48 = migrate_sqlite_to_before_r48(&mut clean);
    clean
        .run_migration(clean_r48.as_ref())
        .expect("clean SQLite R4.8 chain should run");
    assert_sqlite_v4_schema(&mut clean);

    let (_temp_dir, mut connection) = open_test_sqlite_connection("r48-populated.sqlite");
    let r48 = migrate_sqlite_to_before_r48(&mut connection);
    connection
        .batch_execute(&populated_v3_state_sql())
        .expect("SQLite populated R4.7 state should seed");
    connection
        .run_migration(r48.as_ref())
        .expect("R4.8 SQLite migration should run");
    assert_sqlite_v4_schema(&mut connection);
    for table in DERIVED_TABLES {
        assert_eq!(
            count_sqlite(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "SQLite R4.8 must clear {table}"
        );
    }
    for table in PRESERVED_TABLES {
        assert_eq!(
            count_sqlite(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "SQLite R4.8 must preserve {table}"
        );
    }
    assert_sqlite_v4_contracts(&mut connection);
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 72")
        .expect("SQLite cascade owner should delete");
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_artifact"
        ),
        0
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0
    );

    connection
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R4.8 SQLite down migration should run");
    assert_sqlite_v3_down_contract(&mut connection);
    connection
        .run_migration(r48.as_ref())
        .expect("R4.8 SQLite re-upgrade should run");
    assert_sqlite_v4_schema(&mut connection);
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record"
        ),
        0
    );
    assert_eq!(
        count_sqlite(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
        1
    );

    let (_rollback_temp, mut rollback) = open_test_sqlite_connection("r48-rollback.sqlite");
    let r48 = migrate_sqlite_to_before_r48(&mut rollback);
    rollback
        .batch_execute(&populated_v3_state_sql())
        .expect("SQLite rollback state should seed");
    rollback
        .batch_execute(
            "CREATE TRIGGER block_r48_request_delete BEFORE DELETE ON request_record
             BEGIN SELECT RAISE(ABORT, 'blocked for rollback test'); END;",
        )
        .expect("SQLite rollback blocker should install");
    assert!(rollback.run_migration(r48.as_ref()).is_err());
    for table in DERIVED_TABLES {
        assert_eq!(
            count_sqlite(
                &mut rollback,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "SQLite failed migration must roll back {table}"
        );
    }
}

#[test]
fn r48_migrations_freeze_v4_v7_destructive_boundary_without_physical_storage_io() {
    for (name, migration) in [
        (
            "SQLite up",
            include_str!("../migrations/sqlite/2026-08-21-120000_s3_artifact_backend/up.sql"),
        ),
        (
            "PostgreSQL up",
            include_str!("../migrations/postgres/2026-08-21-120000_s3_artifact_backend/up.sql"),
        ),
    ] {
        let upper = migration.to_ascii_uppercase();
        for required in [
            "STORAGE_BACKEND IN ('LOCAL', 'S3')",
            "SCHEMA_VERSION = 7",
            "DELETE FROM REQUEST_RECORD",
        ] {
            assert!(upper.contains(required), "{name} is missing {required}");
        }
        for required_clear in DERIVED_TABLES.iter().take(7) {
            assert!(
                upper.contains(&required_clear.to_ascii_uppercase()),
                "{name} does not clear {required_clear}"
            );
        }
        for forbidden in [
            "PRAGMA WRITABLE_SCHEMA",
            "CREATEBUCKET",
            "DELETEBUCKET",
            "LOCALARTIFACTROOT",
            "AWS_SDK",
            "S3 CLIENT",
        ] {
            assert!(!upper.contains(forbidden), "{name} contains {forbidden}");
        }
    }
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL database"]
fn postgres_r48_clean_populated_constraints_transaction_cascade_and_up_down_up_are_exact() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R4.8 database should be reachable");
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
        let clean_r48 = migrate_postgres_to_before_r48(&mut connection);
        connection
            .run_migration(clean_r48.as_ref())
            .expect("clean PostgreSQL R4.8 chain should run");
        assert_postgres_v4_schema(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r48 = migrate_postgres_to_before_r48(&mut connection);
        connection
            .batch_execute(&populated_v3_state_sql())
            .expect("PostgreSQL populated R4.7 state should seed");
        connection
            .run_migration(r48.as_ref())
            .expect("R4.8 PostgreSQL migration should run");
        assert_postgres_v4_schema(&mut connection);
        for table in DERIVED_TABLES {
            assert_eq!(
                count_postgres(
                    &mut connection,
                    &format!("SELECT COUNT(*) AS count FROM {table}")
                ),
                0,
                "PostgreSQL R4.8 must clear {table}"
            );
        }
        for table in PRESERVED_TABLES {
            assert_eq!(
                count_postgres(
                    &mut connection,
                    &format!("SELECT COUNT(*) AS count FROM {table}")
                ),
                1,
                "PostgreSQL R4.8 must preserve {table}"
            );
        }
        assert_postgres_v4_contracts(&mut connection);
        connection
            .batch_execute("DELETE FROM request_record WHERE record_id = 72")
            .expect("PostgreSQL cascade owner should delete");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_artifact"
            ),
            0
        );

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R4.8 PostgreSQL down migration should run");
        assert_postgres_v3_down_contract(&mut connection);
        connection
            .run_migration(r48.as_ref())
            .expect("R4.8 PostgreSQL re-upgrade should run");
        assert_postgres_v4_schema(&mut connection);
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record"
            ),
            0
        );
        assert_eq!(
            count_postgres(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
            1
        );

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL rollback phase should reset");
        let r48 = migrate_postgres_to_before_r48(&mut connection);
        connection
            .batch_execute(&populated_v3_state_sql())
            .expect("PostgreSQL rollback state should seed");
        connection
            .batch_execute(
                "CREATE FUNCTION block_r48_request_delete() RETURNS trigger AS $$
                 BEGIN RAISE EXCEPTION 'blocked for rollback test'; END;
                 $$ LANGUAGE plpgsql;
                 CREATE TRIGGER block_r48_request_delete BEFORE DELETE ON request_record
                 FOR EACH ROW EXECUTE FUNCTION block_r48_request_delete();",
            )
            .expect("PostgreSQL rollback blocker should install");
        assert!(connection.run_migration(r48.as_ref()).is_err());
        for table in DERIVED_TABLES {
            assert_eq!(
                count_postgres(
                    &mut connection,
                    &format!("SELECT COUNT(*) AS count FROM {table}")
                ),
                1,
                "PostgreSQL failed migration must roll back {table}"
            );
        }
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
