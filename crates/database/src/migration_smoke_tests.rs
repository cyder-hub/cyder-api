use super::{
    TERMINAL_BASELINE_VERSION, TERMINAL_TABLE_NAMES, open_test_sqlite_connection,
    run_postgres_migrations, run_sqlite_migrations,
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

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

fn count(connection: &mut diesel::SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("count query should succeed")
        .count
}

fn insert_receipt(connection: &mut diesel::SqliteConnection) {
    connection
        .batch_execute(
            "INSERT INTO portable_config_import_receipt (
                manifest_id, package_digest, container_version, resource_schema_version,
                exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
             ) VALUES (
                '123e4567-e89b-42d3-a456-426614174099', zeroblob(32), 1, 2,
                1, 2, 1, '{}', zeroblob(32)
             );",
        )
        .expect("receipt fixture should insert");
}

#[test]
fn empty_sqlite_target_installs_only_the_terminal_baseline() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-empty.sqlite");
    run_sqlite_migrations(&mut connection).expect("empty target should initialize");

    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type='table' AND name NOT LIKE 'sqlite_%'
               AND name <> '__diesel_schema_migrations'",
        ),
        i64::try_from(TERMINAL_TABLE_NAMES.len()).unwrap()
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{TERMINAL_BASELINE_VERSION}'"
            ),
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations",
        ),
        1
    );
}

#[test]
fn exact_current_sqlite_schema_restarts_without_changing_business_data() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-restart.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    insert_receipt(&mut connection);

    run_sqlite_migrations(&mut connection).expect("exact current schema should restart");

    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
        ),
        1
    );
}

#[test]
fn old_or_unknown_sqlite_schema_is_rejected_without_writes() {
    for (name, sql) in [
        (
            "old",
            "CREATE TABLE provider (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             INSERT INTO provider VALUES (7, 'preserve-old');",
        ),
        (
            "unknown",
            "CREATE TABLE mystery (marker TEXT NOT NULL);
             INSERT INTO mystery VALUES ('preserve-unknown');",
        ),
    ] {
        let (_temp, mut connection) = open_test_sqlite_connection(&format!("r99-{name}.sqlite"));
        connection.batch_execute(sql).unwrap();

        let error = run_sqlite_migrations(&mut connection)
            .expect_err("existing non-current schema must be rejected");
        assert!(
            error
                .to_string()
                .contains("old, unknown, or partial schema")
        );
        assert_eq!(
            count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM {name_table}",
                    name_table = if name == "old" { "provider" } else { "mystery" }
                ),
            ),
            1
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM sqlite_master
                 WHERE type='table' AND name='__diesel_schema_migrations'",
            ),
            0,
            "rejection must happen before Diesel writes its migration table"
        );
    }
}

#[test]
fn unknown_migration_registration_on_an_empty_target_is_rejected_unchanged() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-version.sqlite");
    connection
        .batch_execute(
            "CREATE TABLE __diesel_schema_migrations (
                version VARCHAR(50) PRIMARY KEY NOT NULL,
                run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             INSERT INTO __diesel_schema_migrations (version) VALUES ('20260101000000');",
        )
        .unwrap();

    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
             WHERE version='20260101000000'",
        ),
        1
    );
}

#[test]
fn partial_current_sqlite_schema_is_rejected_without_touching_surviving_rows() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-partial.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    insert_receipt(&mut connection);
    connection
        .batch_execute("DROP TABLE metric_http_status_rollup_minute;")
        .unwrap();

    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version='{TERMINAL_BASELINE_VERSION}'"
            ),
        ),
        1
    );
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated cyder_schema_test"]
fn postgres_empty_restart_and_partial_rejection_preserve_data() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL test database");
    let mut connection = PgConnection::establish(&database_url).unwrap();
    let database = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value;
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value
        .parse::<i64>()
        .unwrap();
    assert_eq!(database, "cyder_schema_test");
    assert_eq!(version / 10_000, 17);

    let schema = format!("r99_task5_startup_{}", std::process::id());
    connection
        .batch_execute(&format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE;
             CREATE SCHEMA {schema};
             SET search_path TO {schema};"
        ))
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_postgres_migrations(&mut connection)
            .expect("empty PostgreSQL schema should initialize");
        connection
            .batch_execute(
                "INSERT INTO portable_config_import_receipt (
                    manifest_id, package_digest, container_version, resource_schema_version,
                    exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
                 ) VALUES (
                    '123e4567-e89b-42d3-a456-426614174098', decode(repeat('00',32),'hex'),
                    1, 2, 1, 2, 1, '{}', decode(repeat('00',32),'hex')
                 );",
            )
            .unwrap();
        run_postgres_migrations(&mut connection).expect("current PostgreSQL schema should restart");
        connection
            .batch_execute("DROP TABLE metric_http_status_rollup_minute;")
            .unwrap();
        assert!(run_postgres_migrations(&mut connection).is_err());
        assert_eq!(
            diesel::sql_query("SELECT COUNT(*) AS count FROM portable_config_import_receipt",)
                .get_result::<CountRow>(&mut connection)
                .unwrap()
                .count,
            1
        );
    }));
    connection
        .batch_execute(&format!(
            "SET search_path TO public; DROP SCHEMA IF EXISTS {schema} CASCADE;"
        ))
        .unwrap();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}
