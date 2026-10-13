use std::{fmt, time::Duration};

use diesel::{ConnectionError, SqliteConnection};
use diesel_async::{
    AsyncConnection, AsyncPgConnection, SimpleAsyncConnection,
    pooled_connection::{AsyncDieselConnectionManager, ManagerConfig, bb8::Pool},
    sync_connection_wrapper::SyncConnectionWrapper,
};
use futures::FutureExt;

use crate::error::{DatabaseRuntimeInitError, PersistenceError};

use super::DatabaseRuntime;

type PgPool = Pool<AsyncPgConnection>;
type SqlitePool = Pool<SyncConnectionWrapper<SqliteConnection>>;
type PgPooledConnection =
    diesel_async::pooled_connection::bb8::PooledConnection<'static, AsyncPgConnection>;
type SqlitePooledConnection = diesel_async::pooled_connection::bb8::PooledConnection<
    'static,
    SyncConnectionWrapper<SqliteConnection>,
>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseBackendKind {
    Postgres,
    Sqlite,
}

impl fmt::Display for DatabaseBackendKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Postgres => "postgres",
            Self::Sqlite => "sqlite",
        })
    }
}

pub(crate) enum RuntimeConnection {
    Postgres(PgPooledConnection),
    Sqlite(SqlitePooledConnection),
}

impl RuntimeConnection {
    #[cfg(test)]
    pub(crate) const fn backend(&self) -> DatabaseBackendKind {
        match self {
            Self::Postgres(_) => DatabaseBackendKind::Postgres,
            Self::Sqlite(_) => DatabaseBackendKind::Sqlite,
        }
    }
}

pub(super) enum RuntimePool {
    Postgres(PgPool),
    Sqlite(SqlitePool),
}

impl RuntimePool {
    pub(super) async fn get_owned_scoped(
        &self,
        scope: Option<&super::query_read::QueryReadScope>,
        database: &DatabaseRuntime,
    ) -> Result<RuntimeConnection, PersistenceError> {
        let Some(scope) = scope else {
            return self.get_owned().await;
        };
        loop {
            scope.check(database)?;
            let attempt = async {
                use diesel_async::pooled_connection::bb8::RunError;
                let result = match self {
                    Self::Postgres(pool) => pool.get_owned().await.map(RuntimeConnection::Postgres),
                    Self::Sqlite(pool) => pool.get_owned().await.map(RuntimeConnection::Sqlite),
                };
                match result {
                    Ok(connection) => Ok(Some(connection)),
                    Err(RunError::TimedOut) => Ok(None),
                    Err(_) => Err(PersistenceError::PoolAcquire {
                        backend: self.backend(),
                    }),
                }
            };
            let result = tokio::select! {
                biased;
                ()=scope.cancelled()=>return Err(PersistenceError::OperationDeadlineExceeded{backend:self.backend(),workload:super::DatabaseWorkload::Foreground}),
                result=attempt=>result?,
            };
            if let Some(connection) = result {
                return Ok(connection);
            }
        }
    }

    pub(super) const fn backend(&self) -> DatabaseBackendKind {
        match self {
            Self::Postgres(_) => DatabaseBackendKind::Postgres,
            Self::Sqlite(_) => DatabaseBackendKind::Sqlite,
        }
    }

    pub(super) async fn get_owned(&self) -> Result<RuntimeConnection, PersistenceError> {
        match self {
            Self::Postgres(pool) => pool
                .get_owned()
                .await
                .map(RuntimeConnection::Postgres)
                .map_err(|_| PersistenceError::PoolAcquire {
                    backend: DatabaseBackendKind::Postgres,
                }),
            Self::Sqlite(pool) => pool
                .get_owned()
                .await
                .map(RuntimeConnection::Sqlite)
                .map_err(|_| PersistenceError::PoolAcquire {
                    backend: DatabaseBackendKind::Sqlite,
                }),
        }
    }
}

impl DatabaseRuntime {
    pub fn backend(&self) -> DatabaseBackendKind {
        self.inner.pool.backend()
    }
}

pub(super) async fn build_postgres_pool(
    db_url: &str,
    pool_size: u32,
    connection_timeout: Duration,
    operation_deadline: Duration,
) -> Result<PgPool, DatabaseRuntimeInitError> {
    let statement_timeout_ms = operation_deadline.as_millis();
    let mut manager_config = ManagerConfig::default();
    manager_config.custom_setup = Box::new(move |url| {
        let url = url.to_string();
        async move {
            let mut connection = AsyncPgConnection::establish(&url).await?;
            connection
                .batch_execute(&format!(
                    "SET statement_timeout = {statement_timeout_ms}; \
                         SET idle_in_transaction_session_timeout = {statement_timeout_ms};"
                ))
                .await
                .map_err(|error| ConnectionError::BadConnection(error.to_string()))?;
            Ok(connection)
        }
        .boxed()
    });
    let manager = AsyncDieselConnectionManager::new_with_config(db_url, manager_config);
    Pool::builder()
        .max_size(pool_size)
        .min_idle(Some(1))
        .connection_timeout(connection_timeout)
        .retry_connection(false)
        .build(manager)
        .await
        .map_err(|_| DatabaseRuntimeInitError::Pool {
            backend: DatabaseBackendKind::Postgres,
        })
}

pub(super) async fn build_sqlite_pool(
    db_url: &str,
    pool_size: u32,
    connection_timeout: Duration,
    busy_timeout: Duration,
) -> Result<SqlitePool, DatabaseRuntimeInitError> {
    let busy_timeout_ms = u64::try_from(busy_timeout.as_millis()).unwrap_or(u64::MAX);
    let mut manager_config = ManagerConfig::default();
    manager_config.custom_setup = Box::new(move |url| {
        let url = url.to_string();
        async move {
            let mut connection = SyncConnectionWrapper::<SqliteConnection>::establish(&url).await?;
            connection
                .batch_execute(&format!(
                    "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; \
                         PRAGMA busy_timeout = {busy_timeout_ms};"
                ))
                .await
                .map_err(|error| ConnectionError::BadConnection(error.to_string()))?;
            Ok(connection)
        }
        .boxed()
    });
    let manager = AsyncDieselConnectionManager::new_with_config(db_url, manager_config);
    Pool::builder()
        .max_size(pool_size)
        .min_idle(Some(1))
        .connection_timeout(connection_timeout)
        .retry_connection(false)
        .build(manager)
        .await
        .map_err(|_| DatabaseRuntimeInitError::Pool {
            backend: DatabaseBackendKind::Sqlite,
        })
}
