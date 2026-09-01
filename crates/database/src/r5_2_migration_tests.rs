use super::{
    POSTGRES_ARCHIVED_UPGRADE_VERSIONS, POSTGRES_CLEAN_BASELINE_MIGRATIONS,
    POSTGRES_UPGRADE_MIGRATIONS, SQLITE_ARCHIVED_UPGRADE_VERSIONS,
    SQLITE_CLEAN_BASELINE_MIGRATIONS, SQLITE_UPGRADE_MIGRATIONS, open_test_sqlite_connection,
    record_postgres_migration_versions, record_sqlite_migration_versions, run_postgres_migrations,
    run_sqlite_migrations,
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

const R52_VERSION: &str = "20260830120000";
const POSTGRES_URL_ENV: &str = "CYDER_R52_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r52_migration_test";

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

fn count_sqlite(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("SQLite count query should succeed")
        .count
}

fn count_postgres(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count query should succeed")
        .count
}

fn migrate_sqlite_to_before_r52(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
    super::retain_pending_migrations_through(&mut pending, R52_VERSION);
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), R52_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R5.2 should run");
    r52
}

fn migrate_postgres_to_before_r52(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_migration_versions(connection, POSTGRES_ARCHIVED_UPGRADE_VERSIONS)
        .expect("PostgreSQL archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL pending migrations should load");
    super::retain_pending_migrations_through(&mut pending, R52_VERSION);
    let r52 = pending
        .pop()
        .expect("R5.2 PostgreSQL migration should exist");
    assert_eq!(r52.name().version().to_string(), R52_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R5.2 should run");
    r52
}

fn seed_pre_r52(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, created_at, updated_at
             ) VALUES (5201, 'r52-provider', 'R5.2 Provider', 'QUEUE', TRUE, 10, 10);
             INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, billing_mode, is_enabled, created_at, updated_at
             ) VALUES (
                5202, 5201, 'r52-model', 'r52-real', 'CHAT',
                'INHERIT_ALL', 'METERED', TRUE, 11, 12
             );",
        )
        .expect("pre-R5.2 Model fixture should seed");
}

fn assert_sqlite_direct_default(connection: &mut SqliteConnection) {
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM model
             WHERE id = 5202 AND is_direct_access_enabled = 1
               AND model_name = 'r52-model' AND real_model_name = 'r52-real'
               AND model_kind = 'CHAT' AND billing_mode = 'METERED'
               AND is_enabled = 1 AND created_at = 11 AND updated_at = 12"
        ),
        1
    );
    assert!(
        connection
            .batch_execute("UPDATE model SET is_direct_access_enabled = 2 WHERE id = 5202;")
            .is_err(),
        "SQLite direct-access check must reject non-boolean values"
    );
    assert!(
        connection
            .batch_execute("UPDATE model SET is_direct_access_enabled = NULL WHERE id = 5202;")
            .is_err(),
        "SQLite direct-access column must reject NULL"
    );
}

fn assert_postgres_direct_default(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM model
             WHERE id = 5202 AND is_direct_access_enabled = TRUE
               AND model_name = 'r52-model' AND real_model_name = 'r52-real'
               AND model_kind = 'CHAT' AND billing_mode = 'METERED'
               AND is_enabled = TRUE AND created_at = 11 AND updated_at = 12"
        ),
        1
    );
    assert!(
        connection
            .batch_execute("UPDATE model SET is_direct_access_enabled = NULL WHERE id = 5202;")
            .is_err(),
        "PostgreSQL direct-access column must reject NULL"
    );
}

#[test]
fn sqlite_r52_clean_populated_and_up_down_up_preserve_model_facts() {
    let (_clean_dir, mut clean) = open_test_sqlite_connection("r52-clean.sqlite");
    run_sqlite_migrations(&mut clean).expect("clean SQLite R5.2 chain should run");
    clean
        .batch_execute(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, created_at, updated_at
             ) VALUES (5201, 'r52-provider', 'R5.2 Provider', 'QUEUE', TRUE, 10, 10);
             INSERT INTO model (
                id, provider_id, model_name, model_kind, source_selection_mode,
                billing_mode, is_enabled, created_at, updated_at
             ) VALUES (
                5202, 5201, 'r52-model', 'CHAT', 'INHERIT_ALL',
                'FREE', TRUE, 11, 11
             );",
        )
        .expect("clean SQLite post-R5.2 default fixture should insert");
    assert_eq!(
        count_sqlite(
            &mut clean,
            "SELECT COUNT(*) AS count FROM model
             WHERE id = 5202 AND is_direct_access_enabled = 1"
        ),
        1
    );

    let (_upgrade_dir, mut upgrade) = open_test_sqlite_connection("r52-upgrade.sqlite");
    let r52 = migrate_sqlite_to_before_r52(&mut upgrade);
    seed_pre_r52(&mut upgrade);
    upgrade
        .run_migration(r52.as_ref())
        .expect("R5.2 SQLite migration should run");
    assert_sqlite_direct_default(&mut upgrade);
    upgrade
        .batch_execute("UPDATE model SET is_direct_access_enabled = 0 WHERE id = 5202;")
        .expect("SQLite direct access should update to false");
    assert_eq!(
        count_sqlite(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM model
             WHERE id = 5202 AND is_direct_access_enabled = 0"
        ),
        1
    );

    upgrade
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R5.2 SQLite migration should revert");
    assert_eq!(
        count_sqlite(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM pragma_table_info('model')
             WHERE name = 'is_direct_access_enabled'"
        ),
        0
    );
    assert_eq!(
        count_sqlite(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM model
             WHERE id = 5202 AND model_name = 'r52-model' AND updated_at = 12"
        ),
        1
    );
    upgrade
        .run_migration(r52.as_ref())
        .expect("R5.2 SQLite migration should run again");
    assert_sqlite_direct_default(&mut upgrade);
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R52_POSTGRES_URL database"]
fn postgres_r52_clean_populated_and_up_down_up_preserve_model_facts() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R5.2 database should be reachable");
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
        run_postgres_migrations(&mut connection).expect("clean PostgreSQL R5.2 chain should run");
        connection
            .batch_execute(
                "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES (5201, 'r52-provider', 'R5.2 Provider', 'QUEUE', TRUE, 10, 10);
                 INSERT INTO model (
                    id, provider_id, model_name, model_kind, source_selection_mode,
                    billing_mode, is_enabled, created_at, updated_at
                 ) VALUES (
                    5202, 5201, 'r52-model', 'CHAT', 'INHERIT_ALL',
                    'FREE', TRUE, 11, 11
                 );",
            )
            .expect("clean PostgreSQL post-R5.2 default fixture should insert");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM model
                 WHERE id = 5202 AND is_direct_access_enabled = TRUE"
            ),
            1
        );

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r52 = migrate_postgres_to_before_r52(&mut connection);
        seed_pre_r52(&mut connection);
        connection
            .run_migration(r52.as_ref())
            .expect("R5.2 PostgreSQL migration should run");
        assert_postgres_direct_default(&mut connection);
        connection
            .batch_execute("UPDATE model SET is_direct_access_enabled = FALSE WHERE id = 5202;")
            .expect("PostgreSQL direct access should update to false");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM model
                 WHERE id = 5202 AND is_direct_access_enabled = FALSE"
            ),
            1
        );

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R5.2 PostgreSQL migration should revert");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'model'
                   AND column_name = 'is_direct_access_enabled'"
            ),
            0
        );
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM model
                 WHERE id = 5202 AND model_name = 'r52-model' AND updated_at = 12"
            ),
            1
        );
        connection
            .run_migration(r52.as_ref())
            .expect("R5.2 PostgreSQL migration should run again");
        assert_postgres_direct_default(&mut connection);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
