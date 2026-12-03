use std::fs;

use diesel_migrations::FileBasedMigrations;

use super::*;
use crate::test_support::fresh::{self, Database, OwnedPostgres};

fn assert_registered_legacy_base(db: &mut Database) {
    db.install_registered_base();
    let mut connection = match db {
        Database::Sqlite(conn) => Connection::Sqlite(conn),
        Database::Postgres(conn) => Connection::Postgres(conn),
    };
    assert_eq!(
        catalog::applied_versions(&mut connection, 2).unwrap(),
        [BASE_VERSION]
    );
    assert_eq!(connection.texts(
        "SELECT setting_key || ':' || value_json || ':' || CAST(revision AS TEXT) || ':' || CAST(updated_at AS TEXT) AS value FROM system_setting ORDER BY setting_key",
    ).unwrap(), [
        "diagnostic.consumer_key_id:null:0:1",
        "fx.automatic_enabled:true:0:1",
        "user.default_group_id:null:0:1",
        "user.max_keys_per_user:5:0:1",
    ]);
    assert_eq!(
        connection
            .texts("SELECT CAST(id AS TEXT) AS value FROM fx_rate_fact",)
            .unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn sqlite_legacy_base_has_only_original_registration_and_seeds() {
    let (_directory, connection) = fresh::open_sqlite_file();
    assert_registered_legacy_base(&mut Database::Sqlite(connection));
}

#[test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
fn postgres_legacy_base_has_only_original_registration_and_seeds() {
    let mut owned = OwnedPostgres::new();
    assert_registered_legacy_base(&mut owned.database);
}

// Only the test migration source contains these later versions.
fn check_upgrade<C, DB>(conn: &mut C, wrap: fn(&mut C) -> Connection<'_>, base_sql: &str)
where
    DB: diesel::backend::Backend,
    C: MigrationConnection<Backend = DB> + MigrationHarness<DB>,
{
    let dir = tempfile::tempdir().unwrap();
    let migration = |name: &str, sql: &str| {
        let path = dir.path().join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("up.sql"), sql).unwrap();
    };
    let run = |conn: &mut C| {
        let source = FileBasedMigrations::from_path(dir.path()).unwrap();
        let preset = PresetFxSeed {
            ids: crate::test_support::test_id_generator(),
            now: &|| panic!("the synthetic migrations must not seed an FX fact"),
        };
        conn.transaction(|conn| {
            apply_migrations(conn, source, wrap, &preset, BootstrapFailure::None)
        })
    };
    migration("20261106000000_base", base_sql);
    assert!(run(conn).unwrap());
    wrap(conn).execute("UPDATE system_setting SET value_json='7', revision=1 WHERE setting_key='user.max_keys_per_user'").unwrap();

    migration("20261107000000_add_setting_copy",
        "CREATE TABLE setting_copy(value TEXT NOT NULL);
         INSERT INTO setting_copy SELECT value_json FROM system_setting WHERE setting_key='user.max_keys_per_user'");
    migration(
        "20261108000000_update_copy",
        "UPDATE missing_table SET value='unexpected'",
    );
    assert!(run(conn).is_err());
    let history = "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version";
    assert_eq!(wrap(conn).texts(history).unwrap(), [BASE_VERSION]);

    migration(
        "20261108000000_update_copy",
        "UPDATE setting_copy SET value=value || '-upgraded'",
    );
    assert!(run(conn).unwrap());
    assert!(!run(conn).unwrap());
    assert_eq!(
        wrap(conn).texts(history).unwrap(),
        [BASE_VERSION, "20261107000000", "20261108000000"]
    );
    assert_eq!(
        wrap(conn).text("SELECT value FROM setting_copy").unwrap(),
        "7-upgraded"
    );
    // A known version after a gap must not cause an earlier migration to be replayed.
    wrap(conn)
        .execute("DELETE FROM __diesel_schema_migrations WHERE version='20261107000000'")
        .unwrap();
    assert!(matches!(run(conn), Err(BootstrapError::Registration)));
}

#[test]
fn sqlite_applies_pending_migrations_atomically() {
    let (_dir, mut conn) = fresh::open_sqlite_file();
    check_upgrade(&mut conn, |c| Connection::Sqlite(c), fresh::SQLITE_BASE);
}

#[test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
fn postgres_applies_pending_migrations_atomically() {
    let mut db = OwnedPostgres::new();
    check_upgrade(
        db.connection(),
        |c| Connection::Postgres(c),
        fresh::POSTGRES_BASE,
    );
}
