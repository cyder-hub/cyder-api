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

const R47_VERSION: &str = "20260821090000";
const R48_VERSION: &str = "20260821120000";
const POSTGRES_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
const POSTGRES_DATABASE: &str = "cyder_r1_migration_smoke";
const REQUEST_ID: &str = "7f1cc9e5-12f7-45eb-a020-71a0b742fef7";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OBJECT_DIGEST: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
const DOWNSTREAM_REQUEST_KEY: &str =
    "objects/v1/7f/1c/7f1cc9e5-12f7-45eb-a020-71a0b742fef7/downstream-request.body.gz";
const UPSTREAM_RESPONSE_KEY: &str =
    "objects/v1/7f/1c/7f1cc9e5-12f7-45eb-a020-71a0b742fef7/upstream-response.body.gz";
const DOWNSTREAM_RESPONSE_KEY: &str =
    "objects/v1/7f/1c/7f1cc9e5-12f7-45eb-a020-71a0b742fef7/downstream-response.body.gz";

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

fn migrate_sqlite_to_before_r47(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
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
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R4.7 should run");
    r47
}

fn migrate_postgres_to_before_r47(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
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
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R4.7 should run");
    r47
}

fn insert_provider_sql() -> &'static str {
    "INSERT INTO provider (
        id, provider_key, name, is_enabled, created_at, updated_at,
        provider_api_key_mode
    ) VALUES (70, 'r47-provider', 'R4.7 Provider', TRUE, 1, 1, 'QUEUE');"
}

fn insert_request_sql() -> String {
    format!(
        "INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms,
            downstream_http_status, actual_response_mode
        ) VALUES (
            71, '{REQUEST_ID}', 1, 'R4.7 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 125, 130, 25,
            200, 'NON_STREAMING'
        );"
    )
}

fn insert_receipt_version_probe_request_sql() -> &'static str {
    "INSERT INTO request_record (
        record_id, request_id, api_key_id, api_key_name, api_key_prefix,
        api_key_last4, operation, downstream_protocol, stream_mode,
        downstream_method, status, terminal_stage, visibility,
        received_at, completed_at, persisted_at, total_duration_ms,
        downstream_http_status, actual_response_mode
    ) VALUES (
        72, '8f1cc9e5-12f7-45eb-a020-71a0b742fef8',
        1, 'R4.7 key', 'cyde', 'last', 'MODELS_LIST', 'OPENAI',
        'NON_STREAMING', 'GET', 'SUCCESS', 'downstream_send',
        'headers_committed', 100, 125, 130, 25, 200, 'NON_STREAMING'
    );"
}

fn insert_v2_evidence_sql() -> String {
    format!(
        "{}
        INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, failure_code,
            body_representation, storage_format, content_type, content_encoding,
            original_size_bytes, stored_size_bytes, content_sha256, object_sha256,
            storage_backend, object_key, object_state, captured_at,
            object_state_updated_at, last_verified_at
        ) VALUES (
            71, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
            2, 22, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL',
            '{DOWNSTREAM_REQUEST_KEY}', 'PRESENT', 100, 100, NULL
        );
        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, persisted_at
        ) VALUES ('{REQUEST_ID}', 71, 5, '{DIGEST}', 0, 1, 130);",
        insert_request_sql()
    )
}

fn insert_v3_partial_and_receipt_sql() -> String {
    format!(
        "{}
        INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, partial_reason,
            failure_code, body_representation, storage_format, content_type,
            content_encoding, original_size_bytes, stored_size_bytes,
            content_sha256, object_sha256, storage_backend, object_key,
            object_state, captured_at, object_state_updated_at, last_verified_at
        ) VALUES (
            71, 'UPSTREAM_RESPONSE', 'PARTIAL', 'TIMEOUT', NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'TEXT', 'IDENTITY',
            0, 20, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL',
            '{UPSTREAM_RESPONSE_KEY}', 'PRESENT', 100, 100, NULL
        );
        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, persisted_at
        ) VALUES ('{REQUEST_ID}', 71, 6, '{DIGEST}', 0, 1, 130);",
        insert_request_sql()
    )
}

fn invalid_readable_artifact_sql(
    outcome: &str,
    partial_reason: &str,
    failure_code: &str,
) -> String {
    format!(
        "INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, partial_reason,
            failure_code, body_representation, storage_format, content_type,
            content_encoding, original_size_bytes, stored_size_bytes,
            content_sha256, object_sha256, storage_backend, object_key,
            object_state, captured_at, object_state_updated_at, last_verified_at
        ) VALUES (
            71, 'DOWNSTREAM_RESPONSE', '{outcome}', {partial_reason}, {failure_code},
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'TEXT', 'IDENTITY',
            1, 21, '{DIGEST}', '{OBJECT_DIGEST}', 'LOCAL',
            '{DOWNSTREAM_RESPONSE_KEY}', 'PRESENT', 101, 101, NULL
        );"
    )
}

fn assert_sqlite_v3_schema(connection: &mut SqliteConnection) {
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
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')
             WHERE name = 'partial_reason'"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_evidence_envelope_receipt')"
        ),
        7
    );
}

fn assert_postgres_v3_schema(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'request_artifact'"
        ),
        19
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'request_artifact'
               AND column_name = 'partial_reason'"
        ),
        1
    );
}

fn assert_sqlite_v3_contracts(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&insert_v3_partial_and_receipt_sql())
        .expect("SQLite PARTIAL and V6 receipt should insert");
    for invalid in [
        invalid_readable_artifact_sql("PARTIAL", "NULL", "NULL"),
        invalid_readable_artifact_sql("COMPLETE", "'TIMEOUT'", "NULL"),
        invalid_readable_artifact_sql("PARTIAL", "'UNKNOWN'", "NULL"),
        invalid_readable_artifact_sql("PARTIAL", "'TIMEOUT'", "'WRITER_UNAVAILABLE'"),
    ] {
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "SQLite must reject invalid v3 manifest: {invalid}"
        );
    }
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET partial_reason = 'CLIENT_CANCELLED'
                 WHERE request_record_id = 71 AND artifact_kind = 'UPSTREAM_RESPONSE'"
            )
            .is_err(),
        "SQLite partial reason must be immutable"
    );
    connection
        .batch_execute(
            "UPDATE request_artifact
             SET object_state = 'MISSING', object_state_updated_at = 120, last_verified_at = 120
             WHERE request_record_id = 71 AND artifact_kind = 'UPSTREAM_RESPONSE'",
        )
        .expect("SQLite PARTIAL lifecycle transition should remain valid");
    connection
        .batch_execute(insert_receipt_version_probe_request_sql())
        .expect("SQLite receipt-version probe parent should insert");
    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                 ('8f1cc9e5-12f7-45eb-a020-71a0b742fef8', 72, 5, '{DIGEST}', 0, 0, 1)"
            ))
            .is_err(),
        "SQLite receipt V5 must be rejected"
    );
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
             ('8f1cc9e5-12f7-45eb-a020-71a0b742fef8', 72, 6, '{DIGEST}', 0, 0, 1)"
        ))
        .expect("SQLite receipt V6 must insert for the same valid parent");
}

fn assert_postgres_v3_contracts(connection: &mut PgConnection) {
    connection
        .batch_execute(&insert_v3_partial_and_receipt_sql())
        .expect("PostgreSQL PARTIAL and V6 receipt should insert");
    for invalid in [
        invalid_readable_artifact_sql("PARTIAL", "NULL", "NULL"),
        invalid_readable_artifact_sql("COMPLETE", "'TIMEOUT'", "NULL"),
        invalid_readable_artifact_sql("PARTIAL", "'UNKNOWN'", "NULL"),
        invalid_readable_artifact_sql("PARTIAL", "'TIMEOUT'", "'WRITER_UNAVAILABLE'"),
    ] {
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "PostgreSQL must reject invalid v3 manifest: {invalid}"
        );
    }
    assert!(
        connection
            .batch_execute(
                "UPDATE request_artifact SET partial_reason = 'CLIENT_CANCELLED'
                 WHERE request_record_id = 71 AND artifact_kind = 'UPSTREAM_RESPONSE'"
            )
            .is_err(),
        "PostgreSQL partial reason must be immutable"
    );
    connection
        .batch_execute(
            "UPDATE request_artifact
             SET object_state = 'MISSING', object_state_updated_at = 120, last_verified_at = 120
             WHERE request_record_id = 71 AND artifact_kind = 'UPSTREAM_RESPONSE'",
        )
        .expect("PostgreSQL PARTIAL lifecycle transition should remain valid");
    connection
        .batch_execute(insert_receipt_version_probe_request_sql())
        .expect("PostgreSQL receipt-version probe parent should insert");
    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                 ('8f1cc9e5-12f7-45eb-a020-71a0b742fef8', 72, 5, '{DIGEST}', 0, 0, 1)"
            ))
            .is_err(),
        "PostgreSQL receipt V5 must be rejected"
    );
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
             ('8f1cc9e5-12f7-45eb-a020-71a0b742fef8', 72, 6, '{DIGEST}', 0, 0, 1)"
        ))
        .expect("PostgreSQL receipt V6 must insert for the same valid parent");
}

#[test]
fn sqlite_r47_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact() {
    let (_clean_temp, mut clean) = open_test_sqlite_connection("r47-clean.sqlite");
    let clean_r47 = migrate_sqlite_to_before_r47(&mut clean);
    clean
        .run_migration(clean_r47.as_ref())
        .expect("clean SQLite R4.7 chain should run");
    assert_sqlite_v3_schema(&mut clean);

    let (_temp_dir, mut connection) = open_test_sqlite_connection("r47-populated.sqlite");
    let r47 = migrate_sqlite_to_before_r47(&mut connection);
    connection
        .batch_execute(insert_provider_sql())
        .expect("SQLite governance fixture should seed");
    connection
        .batch_execute(&insert_v2_evidence_sql())
        .expect("SQLite R4.6 evidence should seed");
    connection
        .run_migration(r47.as_ref())
        .expect("R4.7 SQLite migration should run");
    assert_sqlite_v3_schema(&mut connection);
    assert_eq!(
        count_sqlite(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
        1
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record"
        ),
        0
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_artifact"
        ),
        0
    );
    assert_sqlite_v3_contracts(&mut connection);
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 71")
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
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
             WHERE request_record_id = 71"
        ),
        0
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
             WHERE request_record_id = 72"
        ),
        1
    );

    connection
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R4.7 SQLite down migration should run");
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
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_artifact')
             WHERE name = 'partial_reason'"
        ),
        0
    );
    connection
        .batch_execute(&insert_v2_evidence_sql())
        .expect("SQLite R4.6 shape should insert after Down");
    connection
        .run_migration(r47.as_ref())
        .expect("R4.7 SQLite re-upgrade should run");
    assert_sqlite_v3_schema(&mut connection);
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

    let (_rollback_temp, mut rollback) = open_test_sqlite_connection("r47-rollback.sqlite");
    let r47 = migrate_sqlite_to_before_r47(&mut rollback);
    rollback
        .batch_execute(&insert_v2_evidence_sql())
        .expect("SQLite rollback fixture should seed");
    rollback
        .batch_execute("ALTER TABLE request_artifact ADD COLUMN partial_reason TEXT")
        .expect("SQLite late cutover conflict should install");
    assert!(rollback.run_migration(r47.as_ref()).is_err());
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
            "SELECT COUNT(*) AS count FROM request_artifact"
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
}

#[test]
fn r47_migrations_freeze_v3_v6_and_exclude_body_storage() {
    for (name, migration) in [
        (
            "SQLite up",
            include_str!("../migrations/sqlite/2026-08-21-090000_stream_response_evidence/up.sql"),
        ),
        (
            "PostgreSQL up",
            include_str!(
                "../migrations/postgres/2026-08-21-090000_stream_response_evidence/up.sql"
            ),
        ),
    ] {
        let upper = migration.to_ascii_uppercase();
        for required in [
            "PARTIAL_REASON",
            "PARTIAL",
            "EXECUTION_INTERRUPTED",
            "CLIENT_CANCELLED",
            "CAPTURE_CAPACITY_EXHAUSTED",
            "CAPTURE_STORAGE_INTERRUPTED",
            "SHUTDOWN_INTERRUPTED",
            "SCHEMA_VERSION = 6",
            "DELETE FROM REQUEST_RECORD",
        ] {
            assert!(upper.contains(required), "{name} is missing {required}");
        }
        for required_clear in [
            "METRIC_INGESTED_REQUEST_RECORD",
            "METRIC_REQUEST_ROLLUP_MINUTE",
            "METRIC_HTTP_STATUS_ROLLUP_MINUTE",
            "METRIC_COST_ROLLUP_MINUTE",
            "API_KEY_ROLLUP_DAILY",
            "API_KEY_ROLLUP_MONTHLY",
        ] {
            assert!(
                upper.contains(required_clear),
                "{name} does not clear {required_clear}"
            );
        }
        for forbidden in ["JSONB", " BYTEA", " BLOB", "PAYLOAD_JSON", "MANIFEST_JSON"] {
            assert!(!upper.contains(forbidden), "{name} contains {forbidden}");
        }
    }
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL database"]
fn postgres_r47_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R4.7 database should be reachable");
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
        let clean_r47 = migrate_postgres_to_before_r47(&mut connection);
        connection
            .run_migration(clean_r47.as_ref())
            .expect("clean PostgreSQL R4.7 chain should run");
        assert_postgres_v3_schema(&mut connection);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r47 = migrate_postgres_to_before_r47(&mut connection);
        connection
            .batch_execute(insert_provider_sql())
            .expect("PostgreSQL governance fixture should seed");
        connection
            .batch_execute(&insert_v2_evidence_sql())
            .expect("PostgreSQL R4.6 evidence should seed");
        connection
            .run_migration(r47.as_ref())
            .expect("R4.7 PostgreSQL migration should run");
        assert_postgres_v3_schema(&mut connection);
        assert_eq!(
            count_postgres(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
            1
        );
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record"
            ),
            0
        );
        assert_postgres_v3_contracts(&mut connection);
        connection
            .batch_execute("DELETE FROM request_record WHERE record_id = 71")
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
            .expect("R4.7 PostgreSQL down migration should run");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'request_artifact'"
            ),
            18
        );
        connection
            .batch_execute(&insert_v2_evidence_sql())
            .expect("PostgreSQL R4.6 shape should insert after Down");
        connection
            .run_migration(r47.as_ref())
            .expect("R4.7 PostgreSQL re-upgrade should run");
        assert_postgres_v3_schema(&mut connection);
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
        let r47 = migrate_postgres_to_before_r47(&mut connection);
        connection
            .batch_execute(&insert_v2_evidence_sql())
            .expect("PostgreSQL rollback fixture should seed");
        connection
            .batch_execute("ALTER TABLE request_artifact ADD COLUMN partial_reason TEXT")
            .expect("PostgreSQL late cutover conflict should install");
        assert!(connection.run_migration(r47.as_ref()).is_err());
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
                "SELECT COUNT(*) AS count FROM request_artifact"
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
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
