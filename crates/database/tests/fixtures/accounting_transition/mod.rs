//! Frozen thirteen-step schema and the production accounting increment.

use cyder_database::{DatabaseIoConfig, TestDatabase, runtime::DatabaseBackendKind};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

pub const VERSION: &str = "20260924120000";
pub const POSTGRES_DATABASE: &str = "cyder_accounting_migration_test";
pub const SQLITE_SQL: &str =
    include_str!("../../../migrations/sqlite_r102/2026-09-24-120000_home_usage_accounting/up.sql");
pub const POSTGRES_SQL: &str = include_str!(
    "../../../migrations/postgres_r102/2026-09-24-120000_home_usage_accounting/up.sql"
);

const SQLITE_PREFIX: &[(&str, &str)] = &[
    (
        "20260916090000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-16-090000_r101_channel_baseline/up.sql"
        ),
    ),
    (
        "20260918090000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-18-090000_r103_channel_policy/up.sql"
        ),
    ),
    (
        "20260919090000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-19-090000_r102_image_capability/up.sql"
        ),
    ),
    (
        "20260920090000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-20-090000_rate_card_root_binding/up.sql"
        ),
    ),
    (
        "20260920100000",
        include_str!("../../../migrations/sqlite_r102/2026-09-20-100000_r106_r108_channels/up.sql"),
    ),
    (
        "20260921090000",
        include_str!("../../../migrations/sqlite_r102/2026-09-21-090000_r104_r107_channels/up.sql"),
    ),
    (
        "20260921100000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-21-100000_model_billing_profile_defaults/up.sql"
        ),
    ),
    (
        "20260921110000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-21-110000_request_channel_snapshot_invariants/up.sql"
        ),
    ),
    (
        "20260922090000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-22-090000_diagnostic_settings/up.sql"
        ),
    ),
    (
        "20260922100000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-22-100000_request_diagnostic_context/up.sql"
        ),
    ),
    (
        "20260923100000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-23-100000_diagnostic_template_v2/up.sql"
        ),
    ),
    (
        "20260923110000",
        include_str!("../../../migrations/sqlite_r102/2026-09-23-110000_r105_r109_channels/up.sql"),
    ),
    (
        "20260923120000",
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-23-120000_periodic_pricing_transition/up.sql"
        ),
    ),
];

const POSTGRES_PREFIX: &[(&str, &str)] = &[
    (
        "20260916090000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-16-090000_r101_channel_baseline/up.sql"
        ),
    ),
    (
        "20260918090000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-18-090000_r103_channel_policy/up.sql"
        ),
    ),
    (
        "20260919090000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-19-090000_r102_image_capability/up.sql"
        ),
    ),
    (
        "20260920090000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-20-090000_rate_card_root_binding/up.sql"
        ),
    ),
    (
        "20260920100000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-20-100000_r106_r108_channels/up.sql"
        ),
    ),
    (
        "20260921090000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-21-090000_r104_r107_channels/up.sql"
        ),
    ),
    (
        "20260921100000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-21-100000_model_billing_profile_defaults/up.sql"
        ),
    ),
    (
        "20260921110000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-21-110000_request_channel_snapshot_invariants/up.sql"
        ),
    ),
    (
        "20260922090000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-22-090000_diagnostic_settings/up.sql"
        ),
    ),
    (
        "20260922100000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-22-100000_request_diagnostic_context/up.sql"
        ),
    ),
    (
        "20260923100000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-23-100000_diagnostic_template_v2/up.sql"
        ),
    ),
    (
        "20260923110000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-23-110000_r105_r109_channels/up.sql"
        ),
    ),
    (
        "20260923120000",
        include_str!(
            "../../../migrations/postgres_r102/2026-09-23-120000_periodic_pricing_transition/up.sql"
        ),
    ),
];

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
#[derive(QueryableByName)]
struct MarkerRow {
    #[diesel(sql_type=Text)]
    version: String,
}

pub async fn sqlite_database(name: &str) -> TestDatabase {
    let temp = tempfile::tempdir().unwrap();
    let url = temp.path().join(name).to_string_lossy().into_owned();
    {
        let mut conn = SqliteConnection::establish(&url).unwrap();
        conn.batch_execute("PRAGMA foreign_keys=OFF; BEGIN; CREATE TABLE __diesel_schema_migrations(version VARCHAR(50) PRIMARY KEY NOT NULL,run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);").unwrap();
        for (version, sql) in SQLITE_PREFIX {
            conn.batch_execute(sql).unwrap();
            conn.batch_execute(&format!(
                "INSERT INTO __diesel_schema_migrations(version) VALUES('{version}');"
            ))
            .unwrap();
        }
        conn.batch_execute("COMMIT; PRAGMA foreign_keys=ON;")
            .unwrap();
        assert_eq!(
            diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
                .get_result::<CountRow>(&mut conn)
                .unwrap()
                .value,
            0
        );
    }
    TestDatabase::from_existing_sqlite(temp, url, 5, DatabaseIoConfig::default()).await
}

pub async fn postgres_database(url: &str) -> TestDatabase {
    TestDatabase::reset_dedicated_postgres17_schema(url, POSTGRES_DATABASE, "postgres");
    {
        let mut conn = PgConnection::establish(url).unwrap();
        conn.batch_execute("BEGIN; CREATE TABLE __diesel_schema_migrations(version VARCHAR(50) PRIMARY KEY NOT NULL,run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);").unwrap();
        for (version, sql) in POSTGRES_PREFIX {
            conn.batch_execute(sql).unwrap();
            conn.batch_execute(&format!(
                "INSERT INTO __diesel_schema_migrations(version) VALUES('{version}');"
            ))
            .unwrap();
        }
        conn.batch_execute("COMMIT;").unwrap();
    }
    TestDatabase::from_existing_postgres(url).await
}

/// Mirrors the production migration transaction ownership, but does not add the
/// candidate to embedded migrations. The marker proves idempotent application.
pub fn apply(database: &TestDatabase, fail_after_sql: bool) -> Result<bool, String> {
    let marker = format!("INSERT INTO __diesel_schema_migrations(version) VALUES('{VERSION}');");
    match database.backend() {
        DatabaseBackendKind::Sqlite => {
            let mut conn = SqliteConnection::establish(database.database_url()).unwrap();
            let markers = diesel::sql_query("SELECT version FROM __diesel_schema_migrations")
                .load::<MarkerRow>(&mut conn)
                .unwrap();
            if markers.iter().any(|row| row.version == VERSION) {
                return Ok(false);
            }
            conn.batch_execute("PRAGMA foreign_keys=OFF;")
                .map_err(|error| error.to_string())?;
            let result = conn.transaction::<_, diesel::result::Error, _>(|conn| {
                conn.batch_execute(SQLITE_SQL)?;
                if fail_after_sql {
                    conn.batch_execute("INSERT INTO nonexistent_accounting_failure VALUES(1);")?;
                }
                if diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
                    .get_result::<CountRow>(conn)?
                    .value
                    != 0
                {
                    return Err(diesel::result::Error::RollbackTransaction);
                }
                conn.batch_execute(&marker)?;
                Ok(true)
            });
            conn.batch_execute("PRAGMA foreign_keys=ON;")
                .map_err(|error| error.to_string())?;
            result.map_err(|error| error.to_string())
        }
        DatabaseBackendKind::Postgres => {
            let mut conn = PgConnection::establish(database.database_url()).unwrap();
            let markers = diesel::sql_query("SELECT version FROM __diesel_schema_migrations")
                .load::<MarkerRow>(&mut conn)
                .unwrap();
            if markers.iter().any(|row| row.version == VERSION) {
                return Ok(false);
            }
            conn.transaction::<_, diesel::result::Error, _>(|conn| {
                conn.batch_execute(POSTGRES_SQL)?;
                if fail_after_sql {
                    conn.batch_execute("INSERT INTO nonexistent_accounting_failure VALUES(1);")?;
                }
                conn.batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")?;
                conn.batch_execute(&marker)?;
                Ok(true)
            })
            .map_err(|error| error.to_string())
        }
    }
}
