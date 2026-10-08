//! Explicit source-schema and existing-schema fixtures. Production startup
//! always advances to the current schema; historical fixtures deliberately do not.

mod inspection;
pub use inspection::SqliteFixtureConnection;

use std::sync::{Arc, OnceLock};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use tempfile::TempDir;

use crate::{
    DatabaseIoConfig,
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    startup::StartupDatabaseConnection,
};

const DEFAULT_TEST_DATABASE_POOL_SIZE: u32 = 5;

fn historical_statistics_boundary(runtime: &DatabaseRuntime, url: &str) {
    #[derive(QueryableByName)]
    struct Version {
        #[diesel(sql_type = diesel::sql_types::Nullable<Text>)]
        value: Option<String>,
    }
    let query = "SELECT MAX(version) AS value FROM __diesel_schema_migrations";
    let version = if url.starts_with("postgres") {
        diesel::sql_query(query).get_result::<Version>(&mut PgConnection::establish(url).unwrap())
    } else {
        diesel::sql_query(query)
            .get_result::<Version>(&mut SqliteConnection::establish(url).unwrap())
    };
    let version = version
        .expect("test fixture migration boundary should be readable")
        .value;
    let historical = match version.as_deref() {
        Some(v) if v < crate::bootstrap::SELF_STATISTICS_VERSION => 1,
        Some(v) if v < crate::bootstrap::OPERATIONS_STATISTICS_VERSION => 2,
        _ => crate::statistics::STATISTICS_SCHEMA_EPOCH,
    };
    runtime.set_historical_statistics_fixture(historical);
}

pub(crate) fn test_id_generator() -> &'static Arc<cyder_domain::id::IdGenerator> {
    static GENERATOR: OnceLock<Arc<cyder_domain::id::IdGenerator>> = OnceLock::new();
    GENERATOR.get_or_init(|| Arc::new(cyder_domain::id::IdGenerator::new(0)))
}

pub fn process_peak_resident_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

struct TestDatabaseInner {
    _temp_dir: Option<TempDir>,
    db_url: String,
    runtime: Arc<DatabaseRuntime>,
}

#[derive(Clone)]
pub struct TestDatabase {
    inner: Arc<TestDatabaseInner>,
}

#[derive(QueryableByName)]
struct PostgresIdentityRow {
    #[diesel(sql_type = Text)]
    database_name: String,
    #[diesel(sql_type = Text)]
    user_name: String,
    #[diesel(sql_type = Text)]
    server_version_num: String,
}

impl TestDatabase {
    pub fn apply_candidate_user_login(
        &self,
        currency: cyder_domain::credit::AccountCurrency,
        now_ms: i64,
        failure: crate::CandidateFailure,
    ) -> Result<bool, String> {
        crate::bootstrap::user_login::apply(
            &self.inner.db_url,
            self.backend(),
            currency,
            now_ms,
            self.inner.runtime.id_generator().as_ref(),
            failure,
        )
    }

    /// Installs a deliberately pre-current SQLite fixture without running the
    /// startup migration chain. Cross-layer migration acceptance tests use
    /// this boundary instead of opening a raw Diesel connection themselves.
    pub fn install_unmigrated_sqlite_fixture(db_url: &str, statements: &[&str]) {
        let mut connection =
            SqliteConnection::establish(db_url).expect("unmigrated SQLite fixture should connect");
        connection
            .batch_execute("PRAGMA foreign_keys=ON;")
            .expect("unmigrated SQLite fixture foreign keys should enable");
        for statement in statements {
            connection
                .batch_execute(statement)
                .expect("unmigrated SQLite fixture statement should install");
        }
    }

    pub fn reset_dedicated_postgres_schema(database_url: &str, expected_database_name: &str) {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated PostgreSQL boundary database should be reachable");
        let identity = diesel::sql_query(
            "SELECT current_database()::text AS database_name, current_user::text AS user_name, current_setting('server_version_num')::text AS server_version_num",
        )
        .get_result::<PostgresIdentityRow>(&mut connection)
        .expect("dedicated PostgreSQL identity should query");
        assert_eq!(identity.database_name, expected_database_name);
        assert_eq!(
            identity.server_version_num.parse::<u32>().unwrap() / 10_000,
            17
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL schema should reset");
    }

    pub fn reset_dedicated_postgres17_schema(
        database_url: &str,
        expected_database_name: &str,
        expected_user_name: &str,
    ) -> String {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated PostgreSQL 17 boundary database should be reachable");
        let identity = diesel::sql_query(
            "SELECT current_database()::text AS database_name, current_user::text AS user_name, current_setting('server_version_num')::text AS server_version_num",
        )
        .get_result::<PostgresIdentityRow>(&mut connection)
        .expect("dedicated PostgreSQL identity should query");
        assert_eq!(identity.database_name, expected_database_name);
        assert_eq!(identity.user_name, expected_user_name);
        assert_eq!(
            identity.server_version_num.parse::<u32>().unwrap() / 10_000,
            17
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL schema should reset");
        identity.server_version_num
    }

    pub async fn new_sqlite(file_name: &str, pool_size: u32, config: DatabaseIoConfig) -> Self {
        let temp_dir = tempfile::tempdir().expect("test database directory should create");
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        drop(
            StartupDatabaseConnection::establish_source_for_test(
                &db_url,
                config.sqlite_busy_timeout(),
            )
            .expect("test startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("test database runtime should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), &db_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
            }),
        }
    }

    pub async fn new_sqlite_default(file_name: &str) -> Self {
        Self::new_sqlite(
            file_name,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    pub async fn from_existing_sqlite(
        temp_dir: TempDir,
        db_url: String,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("existing SQLite test database should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), &db_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
            }),
        }
    }

    pub async fn new_postgres_with_config(
        database_url: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        drop(
            StartupDatabaseConnection::establish_source_for_test(
                database_url,
                config.sqlite_busy_timeout(),
            )
            .expect("test PostgreSQL startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(
                database_url,
                pool_size,
                config,
                Arc::clone(test_id_generator()),
            )
            .await
            .expect("test PostgreSQL runtime should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), database_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_string(),
                runtime,
            }),
        }
    }

    pub async fn new_postgres(database_url: &str) -> Self {
        Self::new_postgres_with_config(
            database_url,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    /// Migration fixtures can open a deliberately older, explicitly installed
    /// prefix without letting startup advance it before retained data is seeded.
    pub async fn from_existing_postgres(database_url: &str) -> Self {
        let runtime = Arc::new(
            DatabaseRuntime::connect(
                database_url,
                DEFAULT_TEST_DATABASE_POOL_SIZE,
                DatabaseIoConfig::default(),
                Arc::clone(test_id_generator()),
            )
            .await
            .expect("existing PostgreSQL test database should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), database_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_owned(),
                runtime,
            }),
        }
    }

    pub fn runtime(&self) -> Arc<DatabaseRuntime> {
        Arc::clone(&self.inner.runtime)
    }

    pub fn database_url(&self) -> &str {
        &self.inner.db_url
    }

    /// Historical source fixtures deliberately keep their original statistics
    /// contract. A freshly opened current-schema fixture uses the product epoch.
    pub fn statistics_schema_epoch(&self) -> i64 {
        crate::statistics::statistics_epoch(self.inner.runtime.as_ref())
    }

    /// Explicit migration fixtures call this after advancing their installed
    /// prefix. It never changes Schema, markers, or persistent projection data.
    pub fn refresh_statistics_schema_boundary(&self) {
        historical_statistics_boundary(self.inner.runtime.as_ref(), &self.inner.db_url);
    }

    /// Explicit adjunct fixtures may install current projection DDL while
    /// retaining a frozen authentication source prefix. Use its persisted
    /// epoch without fabricating migration markers or upgrading source tables.
    pub fn use_installed_statistics_epoch_for_test(&self) {
        #[derive(QueryableByName)]
        struct Epoch {
            #[diesel(sql_type = BigInt)]
            value: i64,
        }
        let sql = "SELECT schema_epoch AS value FROM statistics_rebuild_state WHERE id=1";
        let epoch = if self.database_url().starts_with("postgres") {
            diesel::sql_query(sql)
                .get_result::<Epoch>(&mut PgConnection::establish(self.database_url()).unwrap())
        } else {
            diesel::sql_query(sql)
                .get_result::<Epoch>(&mut SqliteConnection::establish(self.database_url()).unwrap())
        }
        .expect("installed statistics projection fixture")
        .value;
        assert_eq!(epoch, crate::statistics::STATISTICS_SCHEMA_EPOCH);
        self.inner.runtime.set_historical_statistics_fixture(epoch);
    }

    pub async fn execute_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    match connection {
                        RuntimeConnection::Postgres(connection) => {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut **connection,
                                &statement,
                            )
                            .await
                            .map_err(crate::error::PersistenceError::from)
                        }
                        RuntimeConnection::Sqlite(connection) => {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut **connection,
                                &statement,
                            )
                            .await
                            .map_err(crate::error::PersistenceError::from)
                        }
                    }
                })
            })
            .await
    }

    pub async fn execute_unbounded_fixture_batch(
        &self,
        statement: impl Into<String>,
    ) -> crate::DbResult<()> {
        self.execute_batch(statement).await
    }

    pub fn startup_connection(&self) -> StartupDatabaseConnection {
        StartupDatabaseConnection::establish_source_for_test(
            &self.inner.db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .expect("test startup connection should establish")
    }

    pub async fn seed_terminal_evidence_identity_fixture(&self) {
        // R10.2 terminal tests create their explicit versioned catalog and key
        // identities. The shared hook remains as the stable setup boundary.
    }

    pub fn postgres_public_schema_size_bytes(&self) -> u64 {
        #[derive(QueryableByName)]
        struct SizeRow {
            #[diesel(sql_type = BigInt)]
            size_bytes: i64,
        }
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL size connection should establish");
        diesel::sql_query("SELECT pg_total_relation_size(c.oid)::bigint AS size_bytes FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public'")
            .load::<SizeRow>(&mut connection)
            .expect("PostgreSQL schema size should query")
            .into_iter()
            .map(|row| row.size_bytes)
            .sum::<i64>()
            .try_into()
            .expect("PostgreSQL public schema size should be non-negative")
    }

    pub async fn execute_sqlite_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        if self.inner.runtime.backend() != crate::runtime::DatabaseBackendKind::Sqlite {
            return Err(crate::error::PersistenceError::ParamInvalid(Some(
                "SQLite fixture used with a non-SQLite runtime".to_string(),
            )));
        }
        self.execute_batch(statement).await
    }

    pub fn sqlite_query_plan(&self, query: &str) -> Vec<String> {
        #[derive(QueryableByName)]
        struct PlanRow {
            #[diesel(sql_type = diesel::sql_types::Integer)]
            #[diesel(column_name = id)]
            _id: i32,
            #[diesel(sql_type = diesel::sql_types::Integer)]
            #[diesel(column_name = parent)]
            _parent: i32,
            #[diesel(sql_type = diesel::sql_types::Integer)]
            #[diesel(column_name = notused)]
            _not_used: i32,
            #[diesel(sql_type = Text)]
            detail: String,
        }
        let mut connection = SqliteConnection::establish(&self.inner.db_url).unwrap();
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {query}"))
            .load::<PlanRow>(&mut connection)
            .unwrap()
            .into_iter()
            .map(|row| row.detail)
            .collect()
    }
}

impl std::ops::Deref for TestDatabase {
    type Target = DatabaseRuntime;

    fn deref(&self) -> &Self::Target {
        self.inner.runtime.as_ref()
    }
}
