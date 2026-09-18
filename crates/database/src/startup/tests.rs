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
        .batch_execute(
            "DROP TABLE metric_http_status_rollup_minute;
             PRAGMA wal_checkpoint(TRUNCATE);
             PRAGMA journal_mode=DELETE;",
        )
        .expect("partial schema fixture should apply");
    drop(fixture);

    let original_bytes = std::fs::read(db_url).expect("partial fixture should read");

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
    assert_eq!(
        std::fs::read(db_url).expect("rejected fixture should read"),
        original_bytes,
        "schema rejection must not change even the journal-mode header"
    );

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

#[test]
fn sqlite_startup_rejects_unknown_schema_without_enabling_wal_or_creating_marker() {
    let temp_dir = tempfile::tempdir().expect("unknown schema temp dir should create");
    let path = temp_dir.path().join("unknown.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture
        .batch_execute(
            "PRAGMA journal_mode=DELETE;
             CREATE TABLE unrelated_data (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO unrelated_data VALUES (1, 'preserve-me');",
        )
        .expect("unknown schema fixture should apply");
    drop(fixture);
    let original_bytes = std::fs::read(&path).expect("fixture should read");

    // A rejected startup remains rejected on retry; it must not leave behind
    // migration bookkeeping that makes the next attempt appear supported.
    for _ in 0..2 {
        let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .err()
            .expect("unknown schema must be rejected");
        assert!(matches!(
            error,
            DatabaseInitError::Migration {
                backend: "sqlite",
                ..
            }
        ));
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
        assert!(!path.with_file_name("unknown.sqlite-wal").exists());
        assert!(!path.with_file_name("unknown.sqlite-shm").exists());
    }

    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should reconnect");
    assert_eq!(
        diesel::sql_query("SELECT journal_mode AS value FROM pragma_journal_mode")
            .get_result::<TextValue>(&mut fixture)
            .unwrap()
            .value,
        "delete"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master
             WHERE name='__diesel_schema_migrations'",
        )
        .get_result::<IntegerValue>(&mut fixture)
        .unwrap()
        .value,
        0
    );
    assert_eq!(
        diesel::sql_query("SELECT value FROM unrelated_data WHERE id=1")
            .get_result::<TextValue>(&mut fixture)
            .unwrap()
            .value,
        "preserve-me"
    );
}

#[test]
fn sqlite_startup_does_not_treat_a_view_only_schema_as_empty() {
    let temp_dir = tempfile::tempdir().expect("view schema temp dir should create");
    let path = temp_dir.path().join("view-only.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture
        .batch_execute("CREATE VIEW unexpected_view AS SELECT 1 AS id;")
        .expect("view fixture should apply");
    drop(fixture);
    let original_bytes = std::fs::read(&path).expect("fixture should read");

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("view-only schema must not be initialized as an empty target");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original_bytes);

    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should reconnect");
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master
             WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%'",
        )
        .get_result::<IntegerValue>(&mut fixture)
        .unwrap()
        .value,
        1,
        "only the original view may remain after rejection"
    );
}

#[test]
fn sqlite_startup_does_not_ignore_a_table_with_a_sqlite_prefix_lookalike() {
    let temp_dir = tempfile::tempdir().expect("prefix fixture temp dir should create");
    let path = temp_dir.path().join("prefix-lookalike.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    // In LIKE 'sqlite_%', '_' is a wildcard. Only the literal 'sqlite_'
    // prefix is reserved by SQLite; sqlitex_* is ordinary user-owned data.
    fixture
        .batch_execute("CREATE TABLE sqlitex_user_data (id INTEGER PRIMARY KEY);")
        .expect("lookalike table fixture should install");
    drop(fixture);
    let original_bytes = std::fs::read(&path).unwrap();

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("a user-owned prefix lookalike is not an empty schema");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
}

#[test]
fn sqlite_startup_does_not_ignore_a_view_named_like_migration_bookkeeping() {
    let temp_dir = tempfile::tempdir().expect("marker view temp dir should create");
    let path = temp_dir.path().join("marker-view.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture
        .batch_execute("CREATE VIEW __diesel_schema_migrations AS SELECT 'unknown' AS version;")
        .expect("marker view fixture should install");
    drop(fixture);
    let original_bytes = std::fs::read(&path).unwrap();

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("a bookkeeping-named view is still an unsupported user relation");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
}
