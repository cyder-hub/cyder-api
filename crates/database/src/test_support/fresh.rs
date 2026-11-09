//! Fresh-base SQL fixtures; no historical bootstrap, schema or statistics boundary.

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::Text,
};

pub fn initialize_sqlite(
    conn: &mut SqliteConnection,
    fault: super::BootstrapFailure,
) -> Result<bool, String> {
    crate::bootstrap::initialize_sqlite(conn, std::time::Duration::from_secs(10), fault)
        .map_err(|error| error.to_string())
}

pub fn initialize_postgres(
    conn: &mut PgConnection,
    fault: super::BootstrapFailure,
) -> Result<bool, String> {
    crate::bootstrap::initialize_postgres(conn, fault).map_err(|error| error.to_string())
}

pub const SQLITE_BASE: &str = include_str!("../../migrations/sqlite/2026-11-06-000000_base/up.sql");
pub const POSTGRES_BASE: &str =
    include_str!("../../migrations/postgres/2026-11-06-000000_base/up.sql");

pub enum Database {
    Sqlite(SqliteConnection),
    Postgres(PgConnection),
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

/// A new private file and connection; the caller owns its lifetime and schema.
pub fn open_sqlite_file() -> (tempfile::TempDir, SqliteConnection) {
    let directory = tempfile::Builder::new()
        .prefix("cyder-test-db-")
        .tempdir()
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut connection =
        SqliteConnection::establish(directory.path().join("test.sqlite").to_str().unwrap())
            .unwrap();
    connection.batch_execute("PRAGMA foreign_keys=ON").unwrap();
    (directory, connection)
}

impl Database {
    pub fn sqlite() -> Self {
        let mut db = Self::Sqlite(SqliteConnection::establish(":memory:").unwrap());
        db.execute("PRAGMA foreign_keys=ON; BEGIN IMMEDIATE");
        db.execute(SQLITE_BASE);
        db
    }

    pub fn postgres() -> Self {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("selected PostgreSQL contracts require CYDER_TEST_POSTGRES_URL");
        assert!(
            isolated_postgres_url(&url),
            "requires a loopback cyder_rebase_test database and role"
        );
        let conn = PgConnection::establish(&url).expect("connect to isolated PostgreSQL resource");
        let mut db = Self::Postgres(conn);
        assert_eq!(
            db.text("SELECT current_database() || ':' || current_user AS value"),
            url.rsplit('/').next().unwrap().to_owned() + ":cyder_rebase_test"
        );
        assert_eq!(db.text("SELECT COALESCE(shobj_description(oid,'pg_database'),'') AS value FROM pg_database WHERE datname=current_database()"),
            "cyder task 1.0-rebase test resource");
        db.execute(
            "BEGIN; SET LOCAL lock_timeout='10s'; SELECT pg_advisory_xact_lock(731702201,0)",
        );
        assert_eq!(db.text("SELECT (SELECT count(*) FROM pg_class WHERE relnamespace='public'::regnamespace)::text || ':' || (SELECT count(*) FROM pg_proc WHERE pronamespace='public'::regnamespace)::text AS value"), "0:0",
            "DDL contracts require an empty public namespace; existing objects are never reset");
        db.execute(POSTGRES_BASE);
        db
    }

    pub fn execute(&mut self, sql: &str) {
        self.try_execute(sql)
            .unwrap_or_else(|e| panic!("SQL failed: {e}\n{sql}"));
    }

    pub fn try_execute(&mut self, sql: &str) -> diesel::QueryResult<()> {
        match self {
            Self::Sqlite(conn) => conn.batch_execute(sql),
            Self::Postgres(conn) => conn.batch_execute(sql),
        }
    }

    pub fn rejects(&mut self, sql: &str) {
        self.execute("SAVEPOINT invalid_case");
        let result = self.try_execute(sql);
        self.execute("ROLLBACK TO SAVEPOINT invalid_case; RELEASE SAVEPOINT invalid_case");
        assert!(result.is_err(), "invalid SQL unexpectedly accepted: {sql}");
    }

    pub fn text(&mut self, sql: &str) -> String {
        match self {
            Self::Sqlite(conn) => diesel::sql_query(sql).get_result::<TextRow>(conn),
            Self::Postgres(conn) => diesel::sql_query(sql).get_result::<TextRow>(conn),
        }
        .unwrap_or_else(|e| panic!("query failed: {e}\n{sql}"))
        .value
    }

    pub fn is_postgres(&self) -> bool {
        matches!(self, Self::Postgres(_))
    }

    pub fn bytes(&self, size: usize) -> String {
        if self.is_postgres() {
            format!("decode(repeat('61',{size}),'hex')")
        } else {
            format!("zeroblob({size})")
        }
    }

    pub fn check_foreign_keys(&mut self) {
        if self.is_postgres() {
            self.execute("SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED");
        } else {
            assert_eq!(
                self.text("SELECT CAST(count(*) AS TEXT) AS value FROM pragma_foreign_key_check"),
                "0"
            );
        }
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // Roll back DDL and fixtures even after an assertion or SQL failure.
        let _ = self.try_execute("ROLLBACK");
    }
}

pub fn isolated_postgres_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))
    else {
        return false;
    };
    let Some((authority, database)) = rest.rsplit_once('/') else {
        return false;
    };
    let Some((credentials, host)) = authority.rsplit_once('@') else {
        return false;
    };
    let Some((user, _password)) = credentials.split_once(':') else {
        return false;
    };
    let valid_database = database == "cyder_rebase_test"
        || database
            .strip_prefix("cyder_rebase_test_")
            .is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            });
    let port = host
        .strip_prefix("127.0.0.1:")
        .or_else(|| host.strip_prefix("localhost:"))
        .or_else(|| host.strip_prefix("[::1]:"));
    user == "cyder_rebase_test"
        && valid_database
        && port.is_some_and(|p| p.parse::<u16>().is_ok_and(|n| n > 0))
}

/// A claimed empty namespace for tests which need real commits and connections.
pub struct OwnedPostgres {
    url: String,
    pub database: Database,
}
impl OwnedPostgres {
    pub fn new() -> Self {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("selected PostgreSQL tests require an owned resource");
        assert!(isolated_postgres_url(&url));
        let mut database = Database::Postgres(PgConnection::establish(&url).unwrap());
        assert_eq!(
            database.text("SELECT current_database() || ':' || current_user AS value"),
            url.rsplit('/').next().unwrap().to_owned() + ":cyder_rebase_test"
        );
        assert_eq!(database.text("SELECT COALESCE(shobj_description(oid,'pg_database'),'') AS value FROM pg_database WHERE datname=current_database()"),"cyder task 1.0-rebase test resource");
        assert_eq!(database.text("SELECT ((SELECT count(*) FROM pg_class WHERE relnamespace='public'::regnamespace)+(SELECT count(*) FROM pg_proc WHERE pronamespace='public'::regnamespace)+(SELECT count(*) FROM pg_type WHERE typnamespace='public'::regnamespace))::text AS value"),"0","never claim or reset a nonempty resource");
        Self { url, database }
    }
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn connection(&mut self) -> &mut PgConnection {
        let Database::Postgres(connection) = &mut self.database else {
            unreachable!()
        };
        connection
    }
}
impl Drop for OwnedPostgres {
    fn drop(&mut self) {
        let result = self.database.try_execute(
            "SET lock_timeout='10s'; DROP SCHEMA public CASCADE; CREATE SCHEMA public",
        );
        if !std::thread::panicking() {
            result.unwrap();
        }
    }
}

// Shared by native repository and service contracts; values are exact, unordered row sets.
use crate::{TestDatabase, runtime::DatabaseBackendKind};
use std::collections::BTreeMap;

pub fn rows(database: &TestDatabase, query: &str) -> Vec<String> {
    use diesel::{Connection, QueryableByName, RunQueryDsl};
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type=diesel::sql_types::Text)]
        value: String,
    }
    let result = if database.database_url().starts_with("postgres") {
        assert!(isolated_postgres_url(database.database_url()));
        let mut connection = diesel::PgConnection::establish(database.database_url()).unwrap();
        diesel::sql_query(query).load::<Row>(&mut connection)
    } else {
        let mut connection = diesel::SqliteConnection::establish(database.database_url()).unwrap();
        diesel::sql_query(query).load::<Row>(&mut connection)
    };
    result.unwrap().into_iter().map(|row| row.value).collect()
}

/// Reopen a current test database through the normal startup verifier.
pub fn verify_sqlite_restart(database: &TestDatabase) {
    assert_eq!(database.backend(), DatabaseBackendKind::Sqlite);
    let mut connection = SqliteConnection::establish(database.database_url()).unwrap();
    connection.batch_execute("PRAGMA foreign_keys=ON").unwrap();
    assert!(!initialize_sqlite(&mut connection, super::BootstrapFailure::None).unwrap());
}

pub fn snapshot(database: &TestDatabase) -> BTreeMap<String, (Vec<String>, Vec<String>)> {
    let tables_sql = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations' ORDER BY name"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT table_name AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name<>'__diesel_schema_migrations' ORDER BY table_name"
        }
    };
    rows(database, tables_sql)
        .into_iter()
        .map(|table| {
            assert!(table.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'));
            let columns_sql = match database.backend() {
                DatabaseBackendKind::Sqlite => format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"),
                DatabaseBackendKind::Postgres => format!("SELECT column_name AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='{table}' ORDER BY ordinal_position"),
            };
            let columns = rows(database, &columns_sql);
            assert!(!columns.is_empty(), "{table}");
            let encoded = columns.iter().map(|column| {
                assert!(column.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'));
                let quoted = match database.backend() {
                    DatabaseBackendKind::Sqlite => format!("quote(\"{column}\")"),
                    DatabaseBackendKind::Postgres => format!("quote_nullable(\"{column}\"::text)"),
                };
                format!("length({quoted}) || ':' || {quoted}")
            }).collect::<Vec<_>>();
            let mut values = rows(database, &format!("SELECT {} AS value FROM \"{table}\"", encoded.join(" || ")));
            values.sort();
            (table, (columns, values))
        })
        .collect()
}
