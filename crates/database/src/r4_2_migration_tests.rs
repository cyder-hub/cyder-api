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
};

const R42_VERSION: &str = "20260819090000";
const R43_VERSION: &str = "20260819120000";
const R44_VERSION: &str = "20260820090000";
const R45_VERSION: &str = "20260820120000";
const R46_VERSION: &str = "20260820180000";
const R47_VERSION: &str = "20260821090000";
const R48_VERSION: &str = "20260821120000";
const POSTGRES_URL_ENV: &str = "CYDER_R42_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r42_migration_test";
const REQUEST_ID_1: &str = "7f1cc9e5-12f7-45eb-a020-71a0b742fef7";
const REQUEST_ID_2: &str = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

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

fn migrate_sqlite_to_before_r42(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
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
    let r43 = pending.pop().expect("R4.3 SQLite migration should exist");
    assert_eq!(r43.name().version().to_string(), R43_VERSION);
    let r42 = pending.pop().expect("R4.2 SQLite migration should exist");
    assert_eq!(r42.name().version().to_string(), R42_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R4.2 should run");
    r42
}

fn migrate_postgres_to_before_r42(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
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
    let r43 = pending
        .pop()
        .expect("R4.3 PostgreSQL migration should exist");
    assert_eq!(r43.name().version().to_string(), R43_VERSION);
    let r42 = pending
        .pop()
        .expect("R4.2 PostgreSQL migration should exist");
    assert_eq!(r42.name().version().to_string(), R42_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R4.2 should run");
    r42
}

fn seed_sqlite_r41_state(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&format!(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
             ) VALUES (1, 'r42-hash', 'cyde', 'last', 'R4.2 key', 'ALLOW', 1, 1, 1);
             INSERT INTO api_key_rollup_daily VALUES
                (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
             INSERT INTO api_key_rollup_monthly VALUES
                (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
             INSERT INTO cost_catalogs (id, name, created_at, updated_at)
                VALUES (10, 'R4.2 catalog', 1, 1);
             INSERT INTO cost_catalog_versions (
                id, catalog_id, version, currency, effective_from, first_used_at,
                is_archived, is_enabled, created_at, updated_at
             ) VALUES (11, 10, 'v1', 'USD', 1, 777, 0, 1, 1, 1);
             INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, downstream_request_url,
                downstream_request_url_truncated,
                downstream_request_url_original_bytes, status, terminal_stage,
                visibility, received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                41, '{REQUEST_ID_1}', 1, 'R4.2 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                '/ai/openai/v1/models', 0, 20, 'SUCCESS', 'downstream_send',
                'headers_committed', 100, 125, 130, 25
             );
             INSERT INTO metric_ingested_request_record VALUES (41, 100, 125, 131);
             INSERT INTO metric_request_rollup_minute VALUES (
                0, 'global', 'all', NULL, 1, 1, 0, 0,
                1, 1, 1, 1, 25, 1, 2, 3, 4, 9, 1, 1
             );
             INSERT INTO metric_http_status_rollup_minute VALUES
                (0, 'global', 'all', 200, 1, 1, 1);
             INSERT INTO metric_cost_rollup_minute VALUES
                (0, 'global', 'all', 'USD', 100, 1, 1);"
        ))
        .expect("SQLite R4.1 state should seed");
}

fn seed_postgres_r41_state(connection: &mut PgConnection) {
    connection
        .batch_execute(&format!(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
             ) VALUES (1, 'r42-hash', 'cyde', 'last', 'R4.2 key', 'ALLOW', TRUE, 1, 1);
             INSERT INTO api_key_rollup_daily VALUES
                (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
             INSERT INTO api_key_rollup_monthly VALUES
                (1, 0, 'USD', 1, 2, 3, 4, 9, 100, 25, 1, 1);
             INSERT INTO cost_catalogs (id, name, created_at, updated_at)
                VALUES (10, 'R4.2 catalog', 1, 1);
             INSERT INTO cost_catalog_versions (
                id, catalog_id, version, currency, effective_from, first_used_at,
                is_archived, is_enabled, created_at, updated_at
             ) VALUES (11, 10, 'v1', 'USD', 1, 777, FALSE, TRUE, 1, 1);
             INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, downstream_request_url,
                downstream_request_url_truncated,
                downstream_request_url_original_bytes, status, terminal_stage,
                visibility, received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                41, '{REQUEST_ID_1}', 1, 'R4.2 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                '/ai/openai/v1/models', FALSE, 20, 'SUCCESS', 'downstream_send',
                'headers_committed', 100, 125, 130, 25
             );
             INSERT INTO metric_ingested_request_record VALUES (41, 100, 125, 131);
             INSERT INTO metric_request_rollup_minute VALUES (
                0, 'global', 'all', NULL, 1, 1, 0, 0,
                1, 1, 1, 1, 25, 1, 2, 3, 4, 9, 1, 1
             );
             INSERT INTO metric_http_status_rollup_minute VALUES
                (0, 'global', 'all', 200, 1, 1, 1);
             INSERT INTO metric_cost_rollup_minute VALUES
                (0, 'global', 'all', 'USD', 100, 1, 1);"
        ))
        .expect("PostgreSQL R4.1 state should seed");
}

fn insert_sqlite_second_record(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&format!(
            "INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                42, '{REQUEST_ID_2}', 1, 'R4.2 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 225, 230, 25
             );"
        ))
        .expect("second SQLite RequestRecord should insert");
}

fn insert_postgres_second_record(connection: &mut PgConnection) {
    connection
        .batch_execute(&format!(
            "INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                42, '{REQUEST_ID_2}', 1, 'R4.2 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 225, 230, 25
             );"
        ))
        .expect("second PostgreSQL RequestRecord should insert");
}

fn assert_sqlite_receipt_schema(connection: &mut SqliteConnection) {
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count
             FROM pragma_table_info('request_evidence_envelope_receipt')
             WHERE name IN (
                'request_id', 'request_record_id', 'schema_version',
                'content_sha256', 'persisted_at'
             )"
        ),
        5
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'index' AND name = 'uq_request_record_request_id_record_id'"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count
             FROM pragma_foreign_key_list('request_evidence_envelope_receipt')
             WHERE \"table\" = 'request_record'
               AND on_delete = 'CASCADE' AND on_update = 'RESTRICT'"
        ),
        2,
        "composite receipt identity must have two cascading FK columns"
    );
}

fn assert_postgres_receipt_schema(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND table_name = 'request_evidence_envelope_receipt'
               AND column_name IN (
                   'request_id', 'request_record_id', 'schema_version',
                   'content_sha256', 'persisted_at'
               )"
        ),
        5
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM pg_indexes
             WHERE schemaname = current_schema()
               AND indexname = 'uq_request_record_request_id_record_id'"
        ),
        1
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM pg_constraint
             WHERE conname = 'fk_request_evidence_receipt_record_identity'
               AND confdeltype = 'c' AND confupdtype = 'r'
               AND cardinality(conkey) = 2"
        ),
        1
    );
}

fn assert_preserved_sqlite_state(connection: &mut SqliteConnection) {
    for (table, expected) in [
        ("request_record", 1),
        ("metric_ingested_request_record", 1),
        ("metric_request_rollup_minute", 1),
        ("metric_http_status_rollup_minute", 1),
        ("metric_cost_rollup_minute", 1),
        ("api_key_rollup_daily", 1),
        ("api_key_rollup_monthly", 1),
    ] {
        assert_eq!(
            count_sqlite(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            expected,
            "SQLite R4.2 migration changed {table}"
        );
    }
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM cost_catalog_versions
             WHERE id = 11 AND first_used_at = 777"
        ),
        1
    );
}

fn assert_preserved_postgres_state(connection: &mut PgConnection) {
    for (table, expected) in [
        ("request_record", 1),
        ("metric_ingested_request_record", 1),
        ("metric_request_rollup_minute", 1),
        ("metric_http_status_rollup_minute", 1),
        ("metric_cost_rollup_minute", 1),
        ("api_key_rollup_daily", 1),
        ("api_key_rollup_monthly", 1),
    ] {
        assert_eq!(
            count_postgres(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            expected,
            "PostgreSQL R4.2 migration changed {table}"
        );
    }
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM cost_catalog_versions
             WHERE id = 11 AND first_used_at = 777"
        ),
        1
    );
}

#[test]
fn sqlite_r42_populated_upgrade_constraints_cascade_and_up_down_up_are_exact() {
    let (_temp_dir, mut connection) = open_test_sqlite_connection("r42-receipt.sqlite");
    let r42 = migrate_sqlite_to_before_r42(&mut connection);
    seed_sqlite_r41_state(&mut connection);

    connection
        .run_migration(r42.as_ref())
        .expect("R4.2 SQLite migration should run");
    assert_sqlite_receipt_schema(&mut connection);
    assert_preserved_sqlite_state(&mut connection);
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0,
        "legacy R4.1 RequestRecord must not be backfilled"
    );

    insert_sqlite_second_record(&mut connection);
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
                ('{REQUEST_ID_1}', 41, 1, '{DIGEST}', 131);"
        ))
        .expect("valid SQLite receipt should insert");
    for invalid in [
        format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_2}', 42, 2, '{DIGEST}', 1);"
        ),
        format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_2}', 42, 1, '{}', 1);",
            "A".repeat(64)
        ),
        format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_2}', 42, 1, '{DIGEST}', -1);"
        ),
        format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_1}', 42, 1, '{DIGEST}', 1);"
        ),
    ] {
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "invalid SQLite receipt should be rejected: {invalid}"
        );
    }
    connection
        .batch_execute(&format!(
            "INSERT INTO request_evidence_envelope_receipt VALUES
                ('{REQUEST_ID_2}', 42, 1, '{DIGEST}', 231);
             DELETE FROM request_record WHERE record_id = 42;"
        ))
        .expect("SQLite receipt cascade should execute");
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
             WHERE request_record_id = 42"
        ),
        0
    );
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );

    connection
        .batch_execute(include_str!(
            "../migrations/sqlite/2026-08-19-090000_reliable_evidence_writer/down.sql"
        ))
        .expect("R4.2 SQLite down migration should run");
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'table' AND name = 'request_evidence_envelope_receipt'"
        ),
        0
    );
    assert_preserved_sqlite_state(&mut connection);
    connection
        .batch_execute(include_str!(
            "../migrations/sqlite/2026-08-19-090000_reliable_evidence_writer/up.sql"
        ))
        .expect("R4.2 SQLite up migration should rerun");
    assert_sqlite_receipt_schema(&mut connection);
    assert_eq!(
        count_sqlite(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
        ),
        0,
        "re-upgrade must not guess discarded or legacy receipts"
    );
}

#[test]
fn r42_migrations_never_mutate_existing_business_tables() {
    for (name, migration) in [
        (
            "SQLite up",
            include_str!("../migrations/sqlite/2026-08-19-090000_reliable_evidence_writer/up.sql"),
        ),
        (
            "SQLite down",
            include_str!(
                "../migrations/sqlite/2026-08-19-090000_reliable_evidence_writer/down.sql"
            ),
        ),
        (
            "PostgreSQL up",
            include_str!(
                "../migrations/postgres/2026-08-19-090000_reliable_evidence_writer/up.sql"
            ),
        ),
        (
            "PostgreSQL down",
            include_str!(
                "../migrations/postgres/2026-08-19-090000_reliable_evidence_writer/down.sql"
            ),
        ),
    ] {
        for forbidden in ["DELETE FROM", "TRUNCATE", "UPDATE ", "ALTER TABLE"] {
            assert!(
                !migration.lines().any(|line| {
                    line.trim_start()
                        .to_ascii_uppercase()
                        .starts_with(forbidden)
                }),
                "{name} must not use {forbidden} on existing business data"
            );
        }
    }
}

#[test]
#[ignore = "requires dedicated PostgreSQL 17 database in CYDER_R42_POSTGRES_URL"]
fn postgres_r42_populated_upgrade_constraints_cascade_and_up_down_up_are_exact() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R4.2 database should be reachable");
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
        run_postgres_migrations(&mut connection)
            .expect("clean PostgreSQL baseline plus all upgrades should run");
        assert_postgres_receipt_schema(&mut connection);
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
            ),
            0
        );
        assert!(
            !connection
                .has_pending_migration(POSTGRES_UPGRADE_MIGRATIONS)
                .expect("PostgreSQL migration state should query")
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated-upgrade phase should reset");

        let r42 = migrate_postgres_to_before_r42(&mut connection);
        seed_postgres_r41_state(&mut connection);
        connection
            .run_migration(r42.as_ref())
            .expect("R4.2 PostgreSQL migration should run");
        assert_postgres_receipt_schema(&mut connection);
        assert_preserved_postgres_state(&mut connection);
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
            ),
            0
        );

        insert_postgres_second_record(&mut connection);
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                    ('{REQUEST_ID_1}', 41, 1, '{DIGEST}', 131);"
            ))
            .expect("valid PostgreSQL receipt should insert");
        for invalid in [
            format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_2}', 42, 2, '{DIGEST}', 1);"
            ),
            format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_2}', 42, 1, '{}', 1);",
                "A".repeat(64)
            ),
            format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_2}', 42, 1, '{DIGEST}', -1);"
            ),
            format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES ('{REQUEST_ID_1}', 42, 1, '{DIGEST}', 1);"
            ),
        ] {
            assert!(
                connection.batch_execute(&invalid).is_err(),
                "invalid PostgreSQL receipt should be rejected: {invalid}"
            );
        }
        connection
            .batch_execute(&format!(
                "INSERT INTO request_evidence_envelope_receipt VALUES
                    ('{REQUEST_ID_2}', 42, 1, '{DIGEST}', 231);
                 DELETE FROM request_record WHERE record_id = 42;"
            ))
            .expect("PostgreSQL receipt cascade should execute");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
                 WHERE request_record_id = 42"
            ),
            0
        );

        connection
            .batch_execute(include_str!(
                "../migrations/postgres/2026-08-19-090000_reliable_evidence_writer/down.sql"
            ))
            .expect("R4.2 PostgreSQL down migration should run");
        assert_preserved_postgres_state(&mut connection);
        connection
            .batch_execute(include_str!(
                "../migrations/postgres/2026-08-19-090000_reliable_evidence_writer/up.sql"
            ))
            .expect("R4.2 PostgreSQL up migration should rerun");
        assert_postgres_receipt_schema(&mut connection);
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt"
            ),
            0
        );
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
