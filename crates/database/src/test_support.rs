//! Instance-owned current-schema fixtures. No historical installation or upgrade paths.
pub mod fresh;
mod inspection;
pub mod terminal;
pub mod terminal_read;
pub use crate::bootstrap::BootstrapFailure;
pub use inspection::SqliteFixtureConnection;

use crate::{
    DatabaseIoConfig,
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    startup::StartupDatabaseConnection,
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    sql_types::{BigInt, Text},
};
use std::sync::{Arc, OnceLock};
use tempfile::TempDir;
const DEFAULT_TEST_DATABASE_POOL_SIZE: u32 = 5;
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

impl TestDatabase {
    pub async fn new_sqlite(file_name: &str, pool_size: u32, config: DatabaseIoConfig) -> Self {
        let temp_dir = tempfile::tempdir().expect("test database directory should create");
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        drop(
            StartupDatabaseConnection::establish_for_test(&db_url, config.sqlite_busy_timeout())
                .expect("test startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("test database runtime should connect"),
        );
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
        drop(
            StartupDatabaseConnection::establish_for_test(
                &db_url,
                DatabaseIoConfig::default().sqlite_busy_timeout(),
            )
            .expect("existing fixture must match the current base"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("existing SQLite test database should connect"),
        );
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
            StartupDatabaseConnection::establish_for_test(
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

    pub async fn from_existing_postgres(database_url: &str) -> Self {
        drop(
            StartupDatabaseConnection::establish_for_test(
                database_url,
                DatabaseIoConfig::default().sqlite_busy_timeout(),
            )
            .expect("existing fixture must match the current base"),
        );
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

    pub async fn execute_transactional_fixture_batch(
        &self,
        statement: impl Into<String>,
    ) -> crate::DbResult<()> {
        use crate::error::PersistenceError;
        use crate::runtime::db_execute;
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(PersistenceError),
                        async move |conn| {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut *conn, &statement,
                            )
                            .await
                            .map_err(PersistenceError::from)
                        }
                    )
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
        StartupDatabaseConnection::establish_for_test(
            &self.inner.db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .expect("test startup connection should establish")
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

/// Opaque envelope inspection for archived cipher fixtures and Current keys.
/// This helper never supplies a business name, revision, owner, or version ID.
pub async fn load_key_cipher_envelope_for_fixture(
    database: &crate::runtime::DatabaseRuntime,
    id: i64,
) -> crate::DbResult<crate::StoredSecretEnvelope> {
    #[derive(diesel::QueryableByName)]
    struct Envelope {
        #[diesel(sql_type = diesel::sql_types::Binary)]
        secret_ciphertext: Vec<u8>,
        #[diesel(sql_type = diesel::sql_types::Binary)]
        secret_nonce: Vec<u8>,
        #[diesel(sql_type = diesel::sql_types::Text)]
        secret_key_fingerprint: String,
    }
    database.run_db(crate::runtime::DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        match connection {
            crate::runtime::RuntimeConnection::Postgres(conn) => {
            let row = diesel_async::RunQueryDsl::get_result::<Envelope>(diesel::sql_query("SELECT secret_ciphertext,secret_nonce,secret_key_fingerprint FROM api_key_credential WHERE api_key_id=$1 AND revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id), &mut **conn).await.map_err(crate::error::PersistenceError::from)?;
            Ok(crate::StoredSecretEnvelope::new(row.secret_ciphertext, row.secret_nonce, row.secret_key_fingerprint))
            },
            crate::runtime::RuntimeConnection::Sqlite(conn) => {
            let row = diesel_async::RunQueryDsl::get_result::<Envelope>(diesel::sql_query("SELECT secret_ciphertext,secret_nonce,secret_key_fingerprint FROM api_key_credential WHERE api_key_id=$1 AND revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id), &mut **conn).await.map_err(crate::error::PersistenceError::from)?;
            Ok(crate::StoredSecretEnvelope::new(row.secret_ciphertext, row.secret_nonce, row.secret_key_fingerprint))
            },
        }
    })).await
}
