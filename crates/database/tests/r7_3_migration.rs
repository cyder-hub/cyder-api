use std::env;

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    pg::Pg,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use tempfile::TempDir;

const SQLITE_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/sqlite");
const SQLITE_BASELINE: EmbeddedMigrations = embed_migrations!("migrations/sqlite_clean");
const POSTGRES_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/postgres");
const POSTGRES_BASELINE: EmbeddedMigrations = embed_migrations!("migrations/postgres_clean");
const R73_VERSION: &str = "20260823180000";
const R74_VERSION: &str = "20260824090000";
const R75_VERSION: &str = "20260825090000";
const R76_VERSION: &str = "20260825180000";
const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
const REQUEST_ID: &str = "73a30000-0000-4000-8000-000000000073";
const SQLITE_ARCHIVED: &[&str] = &[
    "20250320062357",
    "20250702140210",
    "20260128233111",
    "20260203230221",
    "20260408090000",
    "20260410120000",
    "20260414090000",
    "20260417100000",
    "20260417120000",
    "20260417130000",
    "20260420120000",
    "20260421090000",
    "20260422120000",
    "20260423120000",
];
const POSTGRES_ARCHIVED: &[&str] = &[
    "20250320062357",
    "20250702140210",
    "20250710221420",
    "20250923220412",
    "20260128233111",
    "20260203230221",
    "20260408083622",
    "20260410120000",
    "20260414090000",
    "20260417100000",
    "20260417120000",
    "20260417130000",
    "20260420120000",
    "20260421090000",
    "20260422120000",
    "20260423120000",
];
const RATE_CARD_TABLES: &[&str] = &[
    "rate_card",
    "rate_card_version",
    "rate_card_price_band",
    "rate_card_price_item",
    "rate_card_tou_window",
    "model_rate_card_binding",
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

fn open_sqlite(file_name: &str) -> (TempDir, SqliteConnection) {
    let directory = tempfile::tempdir().expect("temporary directory should create");
    let path = directory.path().join(file_name);
    let mut connection = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    connection
        .batch_execute("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
        .unwrap();
    (directory, connection)
}

fn record_sqlite_versions(connection: &mut SqliteConnection) {
    for version in SQLITE_ARCHIVED {
        diesel::sql_query("INSERT OR IGNORE INTO __diesel_schema_migrations (version) VALUES (?)")
            .bind::<Text, _>(*version)
            .execute(connection)
            .unwrap();
    }
}

fn record_postgres_versions(connection: &mut PgConnection) {
    for version in POSTGRES_ARCHIVED {
        diesel::sql_query(
            "INSERT INTO __diesel_schema_migrations (version) VALUES ($1)
             ON CONFLICT (version) DO NOTHING",
        )
        .bind::<Text, _>(*version)
        .execute(connection)
        .unwrap();
    }
}

fn sqlite_to_r72(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection.run_pending_migrations(SQLITE_BASELINE).unwrap();
    record_sqlite_versions(connection);
    let mut pending = connection.pending_migrations(SQLITE_MIGRATIONS).unwrap();
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 SQLite migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 SQLite migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    let r75 = pending.pop().expect("R7.5 SQLite migration should exist");
    assert_eq!(r75.name().version().to_string(), R75_VERSION);
    let r74 = pending.pop().expect("R7.4 SQLite migration should exist");
    assert_eq!(r74.name().version().to_string(), R74_VERSION);
    let r73 = pending.pop().expect("R7.3 SQLite migration should exist");
    assert_eq!(r73.name().version().to_string(), R73_VERSION);
    connection.run_migrations(&pending).unwrap();
    r73
}

fn postgres_to_r72(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .unwrap();
    record_postgres_versions(connection);
    let mut pending = connection.pending_migrations(POSTGRES_MIGRATIONS).unwrap();
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending
        .pop()
        .expect("R5.2 PostgreSQL migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending
        .pop()
        .expect("R5.1 PostgreSQL migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending
        .pop()
        .expect("R7.6 PostgreSQL migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    let r75 = pending
        .pop()
        .expect("R7.5 PostgreSQL migration should exist");
    assert_eq!(r75.name().version().to_string(), R75_VERSION);
    let r74 = pending
        .pop()
        .expect("R7.4 PostgreSQL migration should exist");
    assert_eq!(r74.name().version().to_string(), R74_VERSION);
    let r73 = pending
        .pop()
        .expect("R7.3 PostgreSQL migration should exist");
    assert_eq!(r73.name().version().to_string(), R73_VERSION);
    connection.run_migrations(&pending).unwrap();
    r73
}

fn run_sqlite_through_r73(connection: &mut SqliteConnection) {
    let mut pending = connection.pending_migrations(SQLITE_MIGRATIONS).unwrap();
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 SQLite migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 SQLite migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    let r75 = pending.pop().expect("R7.5 SQLite migration should exist");
    assert_eq!(r75.name().version().to_string(), R75_VERSION);
    let r74 = pending.pop().expect("R7.4 SQLite migration should exist");
    assert_eq!(r74.name().version().to_string(), R74_VERSION);
    connection.run_migrations(&pending).unwrap();
}

fn run_postgres_through_r73(connection: &mut PgConnection) {
    let mut pending = connection.pending_migrations(POSTGRES_MIGRATIONS).unwrap();
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending
        .pop()
        .expect("R5.2 PostgreSQL migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending
        .pop()
        .expect("R5.1 PostgreSQL migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending
        .pop()
        .expect("R7.6 PostgreSQL migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    let r75 = pending
        .pop()
        .expect("R7.5 PostgreSQL migration should exist");
    assert_eq!(r75.name().version().to_string(), R75_VERSION);
    let r74 = pending
        .pop()
        .expect("R7.4 PostgreSQL migration should exist");
    assert_eq!(r74.name().version().to_string(), R74_VERSION);
    connection.run_migrations(&pending).unwrap();
}

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn seed_r72_business_rows_sqlite(connection: &mut SqliteConnection) {
    connection.batch_execute(&seed_r72_business_sql()).unwrap();
}

fn seed_r72_business_rows_postgres(connection: &mut PgConnection) {
    connection.batch_execute(&seed_r72_business_sql()).unwrap();
}

fn seed_r72_business_sql() -> String {
    format!(
        r#"
        INSERT INTO provider (
            id, provider_key, name, provider_api_key_mode,
            is_enabled, created_at, updated_at
        ) VALUES (73, 'r73-provider', 'R7.3 Provider', 'QUEUE', TRUE, 1, 1);
        INSERT INTO model (
            id, provider_id, model_name, real_model_name, model_kind,
            source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (73, 73, 'r73-model', 'r73-real-model', 'CHAT',
                  'INHERIT_ALL', TRUE, 1, 1);
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (73, 'r73-hash', 'cyde', 'last', 'R7.3 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, upstream_outcome, actual_response_mode,
            downstream_http_status, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms
        ) VALUES (
            73, '{REQUEST_ID}', 73, 'R7.3 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
            'NOT_DISPATCHED', 'NON_STREAMING', 200, 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 101, 102, 1
        );
        INSERT INTO usage_fact (
            request_record_id, schema_version, billability, completeness, finality,
            request_count_quantity, request_count_source
        ) VALUES (73, 1, 1, 1, 1, 1, 2);
        "#
    )
}

fn assert_sqlite_new_schema(connection: &mut SqliteConnection) {
    for table in RATE_CARD_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master
                     WHERE type = 'table' AND name = '{table}'"
                ),
            ),
            1,
            "missing SQLite table {table}"
        );
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            0,
            "new SQLite table {table} must begin empty"
        );
    }
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check",
        ),
        0
    );
}

fn assert_postgres_new_schema(connection: &mut PgConnection) {
    for table in RATE_CARD_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.tables
                     WHERE table_schema = current_schema() AND table_name = '{table}'"
                ),
            ),
            1,
            "missing PostgreSQL table {table}"
        );
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            0,
            "new PostgreSQL table {table} must begin empty"
        );
    }
}

fn assert_preserved_sqlite_rows(connection: &mut SqliteConnection) {
    for table in [
        "provider",
        "model",
        "api_key",
        "request_record",
        "usage_fact",
    ] {
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            1,
            "R7.3 must preserve SQLite {table} rows"
        );
    }
}

fn assert_preserved_postgres_rows(connection: &mut PgConnection) {
    for table in [
        "provider",
        "model",
        "api_key",
        "request_record",
        "usage_fact",
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}"),
            ),
            1,
            "R7.3 must preserve PostgreSQL {table} rows"
        );
    }
}

fn valid_rate_card_fixture() -> &'static str {
    "INSERT INTO rate_card VALUES
        (1, 'Shared Chat', 'shared chat', NULL, 'CHAT', 'USD', 'ACTIVE', 0, 1, 1);
     INSERT INTO rate_card_version VALUES
        (10, 1, 1, 'DRAFT', 0, NULL, 1, 1),
        (11, 1, 2, 'PUBLISHED', 0, 100, 1, 1),
        (12, 1, 3, 'CANCELLED', 0, 200, 1, 1);
     INSERT INTO rate_card_price_band VALUES (20, 11, 0, 1, 1);
     INSERT INTO rate_card_price_item VALUES
        (30, 20, 'token.uncached_input', 0, 1000000, NULL, 1, 1),
        (31, 20, 'request.count', 5, 1, 'UPSTREAM_SUCCESS', 1, 1);
     INSERT INTO rate_card_tou_window VALUES
        (40, 11, 1, 0, 60, 1000000, 1, 1);
     INSERT INTO model_rate_card_binding VALUES (73, 1, 0, 1, 1);"
}

#[test]
fn sqlite_r7_3_clean_and_populated_upgrade_preserve_existing_rows() {
    let (_clean_dir, mut clean) = open_sqlite("r73-clean.sqlite");
    clean.run_pending_migrations(SQLITE_BASELINE).unwrap();
    record_sqlite_versions(&mut clean);
    run_sqlite_through_r73(&mut clean);
    assert_sqlite_new_schema(&mut clean);

    let (_populated_dir, mut populated) = open_sqlite("r73-populated.sqlite");
    let r73 = sqlite_to_r72(&mut populated);
    seed_r72_business_rows_sqlite(&mut populated);
    populated.run_migration(r73.as_ref()).unwrap();
    assert_preserved_sqlite_rows(&mut populated);
    assert_sqlite_new_schema(&mut populated);
}

#[test]
fn sqlite_r7_3_constraints_cover_unique_ranges_triggers_and_foreign_keys() {
    let (_dir, mut connection) = open_sqlite("r73-constraints.sqlite");
    connection.run_pending_migrations(SQLITE_BASELINE).unwrap();
    record_sqlite_versions(&mut connection);
    run_sqlite_through_r73(&mut connection);
    seed_r72_business_rows_sqlite(&mut connection);
    connection.batch_execute(valid_rate_card_fixture()).unwrap();
    let unicode_name = "İ".repeat(120);
    let unicode_name_key = unicode_name.to_lowercase();
    assert!(unicode_name_key.chars().count() > 120);
    connection
        .batch_execute(&format!(
            "INSERT INTO rate_card VALUES
                (2, '{unicode_name}', '{unicode_name_key}', NULL,
                 'CHAT', 'USD', 'ACTIVE', 0, 1, 1);"
        ))
        .expect("SQLite must accept a valid name whose lowercase key expands");

    for invalid in [
        "INSERT INTO rate_card VALUES
            (3, 'Duplicate', 'shared chat', NULL, 'CHAT', 'USD', 'ACTIVE', 0, 1, 1)",
        "INSERT INTO rate_card VALUES
            (3, 'Bad revision', 'bad revision', NULL, 'CHAT', 'USD', 'ACTIVE', -1, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 4, 'DRAFT', 0, NULL, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 2, 'CANCELLED', 0, 300, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 4, 'PUBLISHED', 0, 100, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 4, 'PUBLISHED', 0, NULL, 1, 1)",
        "INSERT INTO rate_card_price_band VALUES (21, 11, 0, 1, 1)",
        "INSERT INTO rate_card_price_band VALUES (21, 11, -1, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'reasoning_output_tokens', 1, 1, NULL, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'image.input_count', -1, 1, NULL, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'image.input_count', 1, 0, NULL, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'image.input_count', 1, 1, 'UPSTREAM_SUCCESS', 1, 1)",
        "INSERT INTO rate_card_tou_window VALUES
            (41, 11, 0, 60, 120, 1000000, 1, 1)",
        "INSERT INTO rate_card_tou_window VALUES
            (41, 11, 1, 120, 60, 1000000, 1, 1)",
        "INSERT INTO rate_card_tou_window VALUES
            (41, 11, 1, 60, 120, 10000001, 1, 1)",
        "INSERT INTO model_rate_card_binding VALUES (73, 1, 1, 1, 1)",
        "INSERT INTO model_rate_card_binding VALUES (999, 1, 0, 1, 1)",
    ] {
        assert!(
            connection.batch_execute(invalid).is_err(),
            "SQLite accepted invalid R7.3 row: {invalid}"
        );
    }

    connection
        .batch_execute(
            "INSERT INTO rate_card_version VALUES
                (13, 1, 4, 'CANCELLED', 0, 100, 1, 1);",
        )
        .expect("cancelled effective time may reuse a published timestamp");
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check",
        ),
        0
    );
}

#[test]
fn r7_3_migration_is_additive_and_has_equivalent_table_contracts() {
    let sqlite = include_str!("../migrations/sqlite/2026-08-23-180000_r73_rate_card/up.sql")
        .to_ascii_uppercase();
    let postgres = include_str!("../migrations/postgres/2026-08-23-180000_r73_rate_card/up.sql")
        .to_ascii_uppercase();
    for table in RATE_CARD_TABLES {
        let table = table.to_ascii_uppercase();
        assert!(sqlite.contains(&format!("CREATE TABLE {table}")));
        assert!(postgres.contains(&format!("CREATE TABLE {table}")));
    }
    for forbidden in [
        "DROP TABLE PROVIDER",
        "DROP TABLE MODEL",
        "DROP TABLE API_KEY",
        "DROP TABLE REQUEST_RECORD",
        "DROP TABLE USAGE_FACT",
        "TRUNCATE",
        "DELETE FROM",
        "COST_FACT",
        "PROMOTION",
    ] {
        assert!(!sqlite.contains(forbidden), "SQLite contains {forbidden}");
        assert!(
            !postgres.contains(forbidden),
            "PostgreSQL contains {forbidden}"
        );
    }
    for required in [
        "UQ_RATE_CARD_VERSION_ONE_DRAFT",
        "UQ_RATE_CARD_VERSION_ACTIVE_EFFECTIVE",
        "UQ_RATE_CARD_PRICE_BAND_THRESHOLD",
        "UQ_RATE_CARD_PRICE_ITEM_METER",
        "IDX_MODEL_RATE_CARD_BINDING_CARD",
    ] {
        assert!(sqlite.contains(required), "SQLite misses {required}");
        assert!(postgres.contains(required), "PostgreSQL misses {required}");
    }
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r7_3_clean_and_populated_upgrade_preserve_existing_rows() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url).unwrap();
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(database_name, POSTGRES_DATABASE);
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value
        .parse::<u32>()
        .unwrap();
    assert!((170_000..180_000).contains(&version));

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .unwrap();
    record_postgres_versions(&mut connection);
    run_postgres_through_r73(&mut connection);
    assert_postgres_new_schema(&mut connection);

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    let r73 = postgres_to_r72(&mut connection);
    seed_r72_business_rows_postgres(&mut connection);
    connection.run_migration(r73.as_ref()).unwrap();
    assert_preserved_postgres_rows(&mut connection);
    assert_postgres_new_schema(&mut connection);
    connection.batch_execute(valid_rate_card_fixture()).unwrap();
    let unicode_name = "İ".repeat(120);
    let unicode_name_key = unicode_name.to_lowercase();
    assert!(unicode_name_key.chars().count() > 120);
    connection
        .batch_execute(&format!(
            "INSERT INTO rate_card VALUES
                (2, '{unicode_name}', '{unicode_name_key}', NULL,
                 'CHAT', 'USD', 'ACTIVE', 0, 1, 1);"
        ))
        .expect("PostgreSQL must accept a valid name whose lowercase key expands");

    for invalid in [
        "INSERT INTO rate_card VALUES
            (3, 'Duplicate', 'shared chat', NULL, 'CHAT', 'USD', 'ACTIVE', 0, 1, 1)",
        "INSERT INTO rate_card VALUES
            (3, 'Bad revision', 'bad revision', NULL, 'CHAT', 'USD', 'ACTIVE', -1, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 4, 'DRAFT', 0, NULL, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 2, 'CANCELLED', 0, 300, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 4, 'PUBLISHED', 0, 100, 1, 1)",
        "INSERT INTO rate_card_version VALUES (13, 1, 4, 'PUBLISHED', 0, NULL, 1, 1)",
        "INSERT INTO rate_card_price_band VALUES (21, 11, 0, 1, 1)",
        "INSERT INTO rate_card_price_band VALUES (21, 11, -1, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'reasoning_output_tokens', 1, 1, NULL, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'image.input_count', -1, 1, NULL, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'image.input_count', 1, 0, NULL, 1, 1)",
        "INSERT INTO rate_card_price_item VALUES
            (32, 20, 'image.input_count', 1, 1, 'UPSTREAM_SUCCESS', 1, 1)",
        "INSERT INTO rate_card_tou_window VALUES
            (41, 11, 0, 60, 120, 1000000, 1, 1)",
        "INSERT INTO rate_card_tou_window VALUES
            (41, 11, 1, 120, 60, 1000000, 1, 1)",
        "INSERT INTO rate_card_tou_window VALUES
            (41, 11, 1, 60, 120, 10000001, 1, 1)",
        "INSERT INTO model_rate_card_binding VALUES (73, 1, 1, 1, 1)",
        "INSERT INTO model_rate_card_binding VALUES (999, 1, 0, 1, 1)",
    ] {
        assert!(
            connection
                .transaction::<(), diesel::result::Error, _>(|connection| {
                    connection.batch_execute(invalid)?;
                    Ok(())
                })
                .is_err(),
            "PostgreSQL accepted invalid R7.3 row: {invalid}"
        );
    }

    connection
        .batch_execute(
            "INSERT INTO rate_card_version VALUES
                (13, 1, 4, 'CANCELLED', 0, 100, 1, 1);",
        )
        .expect("cancelled effective time may reuse a published timestamp");

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
}
