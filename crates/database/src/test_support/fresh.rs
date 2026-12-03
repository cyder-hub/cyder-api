//! Test connections for immutable base DDL and the current startup path.

use diesel::migration::MigrationConnection;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::Text,
};

pub fn initialize_sqlite(
    conn: &mut SqliteConnection,
    fault: super::BootstrapFailure,
) -> Result<bool, String> {
    initialize_sqlite_with_clock(conn, fault, || chrono::Utc::now().timestamp_millis())
}

pub fn initialize_sqlite_with_clock(
    conn: &mut SqliteConnection,
    fault: super::BootstrapFailure,
    now: impl Fn() -> i64,
) -> Result<bool, String> {
    crate::bootstrap::initialize_sqlite(
        conn,
        std::time::Duration::from_secs(10),
        &crate::bootstrap::PresetFxSeed {
            ids: super::test_id_generator(),
            now: &now,
        },
        fault,
    )
    .map_err(|error| error.to_string())
}

pub fn initialize_postgres(
    conn: &mut PgConnection,
    fault: super::BootstrapFailure,
) -> Result<bool, String> {
    initialize_postgres_with_clock(conn, fault, || chrono::Utc::now().timestamp_millis())
}

pub fn initialize_postgres_with_clock(
    conn: &mut PgConnection,
    fault: super::BootstrapFailure,
    now: impl Fn() -> i64,
) -> Result<bool, String> {
    crate::bootstrap::initialize_postgres(
        conn,
        &crate::bootstrap::PresetFxSeed {
            ids: super::test_id_generator(),
            now: &now,
        },
        fault,
    )
    .map_err(|error| error.to_string())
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
    pub fn sqlite_base_ddl() -> Self {
        let mut db = Self::Sqlite(SqliteConnection::establish(":memory:").unwrap());
        db.execute("PRAGMA foreign_keys=ON; BEGIN IMMEDIATE");
        db.execute(SQLITE_BASE);
        db
    }

    pub fn postgres_base_ddl() -> Self {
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

    fn rows(&mut self, sql: &str) -> Vec<String> {
        let result = match self {
            Self::Sqlite(conn) => diesel::sql_query(sql).load::<TextRow>(conn),
            Self::Postgres(conn) => diesel::sql_query(sql).load::<TextRow>(conn),
        };
        result
            .unwrap_or_else(|e| panic!("query failed: {e}\n{sql}"))
            .into_iter()
            .map(|row| row.value)
            .collect()
    }

    /// Install exactly the original registered schema on an owned, empty database.
    pub fn install_registered_base(&mut self) {
        self.execute(if self.is_postgres() {
            "BEGIN"
        } else {
            "BEGIN IMMEDIATE"
        });
        match self {
            Self::Sqlite(conn) => conn.setup().unwrap(),
            Self::Postgres(conn) => conn.setup().unwrap(),
        };
        self.execute(if self.is_postgres() {
            POSTGRES_BASE
        } else {
            SQLITE_BASE
        });
        self.execute(
            "INSERT INTO __diesel_schema_migrations(version,run_on)
               VALUES('20261106000000','2026-11-06 00:00:00');
             INSERT INTO system_setting(setting_key,value_json,revision,updated_at) VALUES
               ('user.max_keys_per_user','5',0,1),('user.default_group_id','null',0,1),
               ('fx.automatic_enabled','true',0,1),('diagnostic.consumer_key_id','null',0,1);
             COMMIT",
        );
    }

    pub fn snapshot(&mut self) -> BusinessSnapshot {
        snapshot_rows(self.is_postgres(), |sql| self.rows(sql))
    }

    /// Base-version evidence, including a committed nonzero debit and no-debit cost.
    pub fn seed_legacy_diagnostics(&mut self) {
        let binary = |digits: String| {
            if self.is_postgres() {
                format!("decode('{digits}','hex')")
            } else {
                format!("X'{digits}'")
            }
        };
        let evidence = include_str!("legacy_diagnostics.sql")
            .replace("FIXTURE_CIPHERTEXT", &binary("11".repeat(32)))
            .replace("FIXTURE_NONCE", &binary("22".repeat(24)));
        self.execute("BEGIN");
        self.execute(&evidence);
        self.execute(
            "UPDATE system_setting SET value_json='50',revision=2,updated_at=71
              WHERE setting_key='diagnostic.consumer_key_id';
             UPDATE system_setting SET value_json='8',revision=1,updated_at=70
              WHERE setting_key='user.max_keys_per_user';
             UPDATE system_setting SET value_json='false',revision=3,updated_at=73
              WHERE setting_key='fx.automatic_enabled';
             COMMIT",
        );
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

pub type BusinessSnapshot = BTreeMap<String, (Vec<String>, Vec<String>)>;

pub fn snapshot(database: &TestDatabase) -> BusinessSnapshot {
    snapshot_rows(database.backend() == DatabaseBackendKind::Postgres, |sql| {
        rows(database, sql)
    })
}

fn snapshot_rows(postgres: bool, mut rows: impl FnMut(&str) -> Vec<String>) -> BusinessSnapshot {
    let tables_sql = if postgres {
        "SELECT table_name AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name<>'__diesel_schema_migrations' ORDER BY table_name"
    } else {
        "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations' ORDER BY name"
    };
    rows(tables_sql)
        .into_iter()
        .map(|table| {
            assert!(table.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'));
            let columns_sql = if postgres {
                format!("SELECT column_name AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='{table}' ORDER BY ordinal_position")
            } else {
                format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid")
            };
            let columns = rows(&columns_sql);
            assert!(!columns.is_empty(), "{table}");
            let encoded = columns.iter().map(|column| {
                assert!(column.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'));
                let quoted = if postgres {
                    format!("quote_nullable(\"{column}\"::text)")
                } else {
                    format!("quote(\"{column}\")")
                };
                format!("length({quoted}) || ':' || {quoted}")
            }).collect::<Vec<_>>();
            let mut values = rows(&format!("SELECT {} AS value FROM \"{table}\"", encoded.join(" || ")));
            values.sort();
            (table, (columns, values))
        })
        .collect()
}
