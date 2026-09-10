use std::time::Duration;

use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

use crate::DatabaseInitError;

use super::StartupDatabaseConnection;

#[derive(QueryableByName)]
struct TextValue {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct IntegerValue {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[test]
fn sqlite_startup_connection_applies_migrations_and_fixed_pragmas() {
    let temp_dir = tempfile::tempdir().expect("sqlite startup temp dir should create");
    let db_url = temp_dir.path().join("startup.sqlite");
    let mut startup = StartupDatabaseConnection::establish(
        db_url.to_str().expect("sqlite path should be UTF-8"),
        Duration::from_secs(5),
    )
    .expect("sqlite startup connection should establish");
    let connection = startup
        .sqlite_connection()
        .expect("startup backend should be sqlite");

    let busy_timeout = diesel::sql_query("SELECT timeout AS value FROM pragma_busy_timeout")
        .get_result::<IntegerValue>(connection)
        .expect("busy timeout should query")
        .value;
    let migration_count =
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(connection)
            .expect("migration count should query")
            .value;
    let journal_mode = diesel::sql_query("SELECT journal_mode AS value FROM pragma_journal_mode")
        .get_result::<TextValue>(connection)
        .expect("journal mode should query")
        .value;
    let foreign_keys = diesel::sql_query("SELECT foreign_keys AS value FROM pragma_foreign_keys")
        .get_result::<IntegerValue>(connection)
        .expect("foreign key mode should query")
        .value;
    let foreign_key_violations =
        diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
            .get_result::<IntegerValue>(connection)
            .expect("foreign key check should query")
            .value;
    let synchronous = diesel::sql_query("SELECT synchronous AS value FROM pragma_synchronous")
        .get_result::<IntegerValue>(connection)
        .expect("synchronous mode should query")
        .value;

    assert_eq!(busy_timeout, 5_000);
    assert_eq!(journal_mode, "wal");
    assert_eq!(foreign_keys, 1);
    assert_eq!(foreign_key_violations, 0);
    assert_eq!(synchronous, 2, "startup must retain SQLite FULL default");
    assert!(migration_count > 0);
}

#[test]
fn sqlite_startup_rejects_a_partial_current_schema_before_writing() {
    let temp_dir = tempfile::tempdir().expect("sqlite startup temp dir should create");
    let db_url = temp_dir.path().join("invalid-foreign-key.sqlite");
    let db_url = db_url.to_str().expect("sqlite path should be UTF-8");
    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("initial sqlite startup should establish"),
    );

    let mut fixture = SqliteConnection::establish(db_url).expect("sqlite fixture should connect");
    fixture
        .batch_execute("DROP TABLE metric_http_status_rollup_minute;")
        .expect("partial schema fixture should apply");
    drop(fixture);

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("startup must reject the partial schema");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));

    let mut fixture = SqliteConnection::establish(db_url).expect("sqlite fixture should reconnect");
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master
             WHERE type='table' AND name='metric_http_status_rollup_minute'",
        )
        .get_result::<IntegerValue>(&mut fixture)
        .unwrap()
        .value,
        0,
        "rejected startup must not repair or rewrite the partial database"
    );
}
