use super::{
    SQLITE_ARCHIVED_UPGRADE_VERSIONS, SQLITE_CLEAN_BASELINE_MIGRATIONS, SQLITE_UPGRADE_MIGRATIONS,
    open_test_sqlite_connection, record_sqlite_migration_versions,
};
use diesel::{
    QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::MigrationHarness;

const R93_VERSION: &str = "20260903090000";
const SQLITE_UP: &str =
    include_str!("../migrations/sqlite/2026-09-03-090000_r93_gateway_shutdown_cancellation/up.sql");
const SQLITE_DOWN: &str = include_str!(
    "../migrations/sqlite/2026-09-03-090000_r93_gateway_shutdown_cancellation/down.sql"
);
const POSTGRES_UP: &str = include_str!(
    "../migrations/postgres/2026-09-03-090000_r93_gateway_shutdown_cancellation/up.sql"
);
const POSTGRES_DOWN: &str = include_str!(
    "../migrations/postgres/2026-09-03-090000_r93_gateway_shutdown_cancellation/down.sql"
);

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

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("R9.3 SQLite count query should succeed")
        .count
}

fn sqlite_text(connection: &mut SqliteConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("R9.3 SQLite text query should succeed")
        .value
}

fn migrate_sqlite_to_before_r93(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
    let index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R93_VERSION)
        .expect("R9.3 SQLite migration should exist");
    let r93 = pending.remove(index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R93_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R9.3 should run");
    r93
}

fn insert_cancelled(
    connection: &mut SqliteConnection,
    record_id: i64,
    request_id: &str,
    error_code: &str,
) -> diesel::QueryResult<()> {
    connection.batch_execute(&format!(
        "INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, upstream_outcome, actual_response_mode, status,
            terminal_stage, visibility, error_code, error_http_status,
            error_summary, error_summary_truncated, error_summary_original_bytes,
            received_at, completed_at, persisted_at, total_duration_ms
         ) VALUES (
            {record_id}, '{request_id}', 93, 'R9.3 Key', 'cyder-r93', 'r093',
            'GENERATION', 'OPENAI', 'UNKNOWN', 'POST', 'NOT_DISPATCHED',
            'NOT_FORMED', 'CANCELLED', 'parse', 'not_visible', '{error_code}',
            503, 'cancelled', FALSE, 9, 1000, 1010, 1011, 10
         );"
    ))
}

fn assert_sqlite_shape(connection: &mut SqliteConnection, gateway_allowed: bool) {
    let table_sql = sqlite_text(
        connection,
        "SELECT sql AS value FROM sqlite_master
         WHERE type = 'table' AND name = 'request_record'",
    );
    assert_eq!(
        table_sql.contains("gateway_shutdown_error"),
        gateway_allowed
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'index' AND tbl_name = 'request_record'
               AND name NOT LIKE 'sqlite_autoindex_%'"
        ),
        14,
        "all RequestRecord indexes, including R8.4, must survive the rebuild"
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'trigger'
               AND name IN (
                   'request_record_reject_update',
                   'request_record_url_snapshot_reject_update',
                   'request_record_url_snapshot_validate_source'
               )"
        ),
        3
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );
}

#[test]
fn r9_3_migration_sql_changes_only_the_named_outcome_constraint_contract() {
    for (backend, up, down) in [
        ("SQLite", SQLITE_UP, SQLITE_DOWN),
        ("PostgreSQL", POSTGRES_UP, POSTGRES_DOWN),
    ] {
        assert!(
            up.contains("error_code NOT IN ('client_cancelled_error', 'gateway_shutdown_error')"),
            "{backend} ERROR branch must reject both cancellation codes"
        );
        assert!(
            up.contains("error_code IN ('client_cancelled_error', 'gateway_shutdown_error')"),
            "{backend} CANCELLED branch must accept both cancellation codes"
        );
        assert!(
            !down.contains("error_code IN ('client_cancelled_error', 'gateway_shutdown_error')"),
            "{backend} down must restore the legacy cancellation constraint"
        );
        assert!(
            down.contains("error_code = 'client_cancelled_error'"),
            "{backend} down must restore the client-only CANCELLED branch"
        );
    }

    for forbidden in [
        "CREATE TABLE",
        "DROP TABLE",
        "CREATE INDEX",
        "DROP INDEX",
        "CREATE TRIGGER",
        "DROP TRIGGER",
        "INSERT INTO",
        "UPDATE ",
        "DELETE FROM",
    ] {
        assert!(
            !POSTGRES_UP.contains(forbidden),
            "PostgreSQL up contains unexpected {forbidden}"
        );
        assert!(
            !POSTGRES_DOWN.contains(forbidden),
            "PostgreSQL down contains unexpected {forbidden}"
        );
    }
}

#[test]
fn r9_3_sqlite_populated_up_down_up_is_lossless_and_constraint_strict() {
    let (_temp_dir, mut connection) =
        open_test_sqlite_connection("r93-gateway-shutdown-cancellation.sqlite");
    let r93 = migrate_sqlite_to_before_r93(&mut connection);
    insert_cancelled(
        &mut connection,
        9301,
        "93010000-0000-4000-8000-000000000001",
        "client_cancelled_error",
    )
    .expect("legacy client cancellation should insert before R9.3");
    connection
        .batch_execute(
            "INSERT INTO request_record_url_snapshot (
                request_record_id, downstream_request_url,
                downstream_request_url_truncated,
                downstream_request_url_original_bytes
             ) VALUES (9301, '/v1/chat/completions', FALSE, 20);",
        )
        .expect("legacy URL snapshot should insert before R9.3");

    connection
        .run_migration(r93.as_ref())
        .expect("R9.3 SQLite migration should run");
    assert_sqlite_shape(&mut connection, true);
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record WHERE record_id = 9301"
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record_url_snapshot
             WHERE request_record_id = 9301"
        ),
        1
    );
    assert!(
        connection
            .batch_execute(
                "UPDATE request_record SET error_summary = 'changed' WHERE record_id = 9301"
            )
            .is_err(),
        "RequestRecord immutability trigger must survive the rebuild"
    );
    insert_cancelled(
        &mut connection,
        9302,
        "93020000-0000-4000-8000-000000000002",
        "gateway_shutdown_error",
    )
    .expect("gateway shutdown cancellation should insert after R9.3");
    assert!(
        connection
            .batch_execute(
                "INSERT INTO request_record (
                    record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                    api_key_last4, operation, downstream_protocol, stream_mode,
                    downstream_method, upstream_outcome, actual_response_mode, status,
                    terminal_stage, visibility, error_code, error_http_status,
                    error_summary, error_summary_truncated, error_summary_original_bytes,
                    received_at, completed_at, persisted_at, total_duration_ms
                 ) VALUES (
                    9303, '93030000-0000-4000-8000-000000000003', 93, 'R9.3 Key',
                    'cyder-r93', 'r093', 'GENERATION', 'OPENAI', 'UNKNOWN', 'POST',
                    'NOT_DISPATCHED', 'NOT_FORMED', 'ERROR', 'parse', 'not_visible',
                    'gateway_shutdown_error', 503, 'wrong status', FALSE, 12,
                    1000, 1010, 1011, 10
                 );"
            )
            .is_err(),
        "ERROR plus a cancellation code must remain invalid"
    );

    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 9302;")
        .expect("test-only gateway row should be removed before downgrade");
    connection
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R9.3 SQLite migration should revert without gateway rows");
    assert_sqlite_shape(&mut connection, false);
    assert!(
        insert_cancelled(
            &mut connection,
            9302,
            "93020000-0000-4000-8000-000000000002",
            "gateway_shutdown_error",
        )
        .is_err(),
        "legacy constraint must reject gateway shutdown cancellation"
    );

    connection
        .run_migration(r93.as_ref())
        .expect("R9.3 SQLite migration should run again");
    assert_sqlite_shape(&mut connection, true);
    insert_cancelled(
        &mut connection,
        9302,
        "93020000-0000-4000-8000-000000000002",
        "gateway_shutdown_error",
    )
    .expect("gateway shutdown cancellation should insert after the second upgrade");
}
