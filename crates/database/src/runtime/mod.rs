use std::{
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, AtomicUsize},
    },
    time::Duration,
};

use cyder_domain::id::IdGenerator;
use tokio::sync::{Notify, Semaphore};

mod admission;
mod backend;
mod execution;
mod health;
mod lifecycle;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod measurement;
pub mod observation;
pub mod query_read;
pub(crate) mod statement;
#[cfg(any(test, feature = "test-support"))]
pub use measurement::{DatabaseMeasurement, DatabaseMeasurementSnapshot};

pub use lifecycle::DatabaseDrainReport;

pub use admission::DatabaseWorkload;
pub use backend::DatabaseBackendKind;
pub(crate) use backend::RuntimeConnection;
pub use health::DatabaseRuntimeSnapshot;

use backend::RuntimePool;
use health::RuntimeTelemetry;

const RUNTIME_OPEN: u8 = 0;
const RUNTIME_CLOSING: u8 = 1;
const RUNTIME_CLOSED: u8 = 2;

struct DatabaseRuntimeInner {
    #[cfg(any(test, feature = "test-support"))]
    test_measurement: Mutex<Option<DatabaseMeasurement>>,
    #[cfg(any(test, feature = "test-support"))]
    historical_statistics_fixture: std::sync::atomic::AtomicI64,
    #[cfg(any(test, feature = "test-support"))]
    historical_summary_available: std::sync::atomic::AtomicBool,
    id_generator: Arc<IdGenerator>,
    pool: RuntimePool,
    capacity: Arc<Semaphore>,
    waiters: Arc<Semaphore>,
    background_capacity: Arc<Semaphore>,
    background_limit: usize,
    queue_wait_timeout: Duration,
    operation_deadline: Duration,
    state: AtomicU8,
    active: AtomicUsize,
    operation_lifecycle: Mutex<()>,
    waiting: AtomicUsize,
    waiting_foreground: AtomicUsize,
    state_notify: Notify,
    admission_notify: Notify,
    telemetry: RuntimeTelemetry,
}

#[derive(Clone)]
pub struct DatabaseRuntime {
    inner: Arc<DatabaseRuntimeInner>,
}

impl fmt::Debug for DatabaseRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DatabaseRuntime")
            .field("snapshot", &self.snapshot())
            .finish()
    }
}

impl DatabaseRuntime {
    pub fn id_generator(&self) -> &Arc<IdGenerator> {
        &self.inner.id_generator
    }

    pub(crate) fn statistics_summary_enabled(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.inner
                .historical_summary_available
                .load(std::sync::atomic::Ordering::Acquire)
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            true
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_historical_summary_available(&self, available: bool) {
        self.inner
            .historical_summary_available
            .store(available, std::sync::atomic::Ordering::Release);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_historical_statistics_fixture(&self, historical: i64) {
        self.inner
            .historical_statistics_fixture
            .store(historical, std::sync::atomic::Ordering::Release);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn historical_statistics_epoch(&self) -> i64 {
        self.inner
            .historical_statistics_fixture
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

macro_rules! db_execute {
    (
        $connection:ident as $conn:ident,
        models($postgres_models:ident, $sqlite_models:ident),
        $block:block
    ) => {{
        match $connection {
            $crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use _postgres_model::*;
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use $postgres_models::*;
                $block
            }
            $crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use _sqlite_model::*;
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use $sqlite_models::*;
                $block
            }
        }
    }};
    (
        $connection:ident as $conn:ident,
        models($postgres_models:ident, $sqlite_models:ident),
        insert_rows($insert_rows:ident),
        $block:block
    ) => {{
        match $connection {
            $crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use _postgres_model::*;
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use $postgres_models::*;
                macro_rules! $insert_rows {
                    ($insert_connection:expr, $table:expr, $rows:expr) => {{
                        let query = diesel::insert_into($table).values($rows);
                        diesel_async::RunQueryDsl::execute(query, $insert_connection).await?
                    }};
                }
                $block
            }
            $crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use _sqlite_model::*;
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use $sqlite_models::*;
                macro_rules! $insert_rows {
                    ($insert_connection:expr, $table:expr, $rows:expr) => {{
                        let mut inserted = 0_usize;
                        for row in $rows {
                            let query = diesel::insert_into($table).values(row);
                            inserted = inserted.saturating_add(
                                diesel_async::RunQueryDsl::execute(query, $insert_connection)
                                    .await?,
                            );
                        }
                        inserted
                    }};
                }
                $block
            }
        }
    }};
    ($connection:ident as $conn:ident, no_models, write_transaction($error:ty), $body:expr) => {{
        match $connection {
            $crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                #[allow(unused_imports)]
                use $crate::_postgres_schema::*;
                $conn.transaction::<_, $error, _>($body).await
            }
            $crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_sqlite_schema::*;
                $conn.immediate_transaction::<_, $error, _>($body).await
            }
        }
    }};
    ($connection:ident as $conn:ident, no_models, $block:block) => {{
        match $connection {
            $crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_postgres_schema::*;
                $block
            }
            $crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_sqlite_schema::*;
                $block
            }
        }
    }};
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            $crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use _postgres_model::*;
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_postgres_schema::*;
                $block
            }
            $crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use _sqlite_model::*;
                #[allow(unused_imports)]
                use diesel::prelude::*;
                #[allow(unused_imports)]
                use $crate::_sqlite_schema::*;
                $block
            }
        }
    }};
}

pub(crate) use db_execute;

#[cfg(test)]
macro_rules! db_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            $crate::runtime::RuntimeConnection::Postgres($conn) => {
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
            $crate::runtime::RuntimeConnection::Sqlite($conn) => {
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
        }
    }};
}

#[cfg(test)]
use super::error::{DatabaseRuntimeInitError, PersistenceError};
#[cfg(test)]
use admission::ActiveOperationGuard;
#[cfg(test)]
mod tests;
