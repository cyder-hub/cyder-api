//! Instance-bound absolute budget for explicitly scoped interactive reads.
//! Cancellation stops queued/new work. Accepted backend futures remain owned
//! until their SQL and connection cleanup finish.
#[cfg(test)]
mod tests;
use super::{DatabaseRuntime, DatabaseRuntimeInner, DatabaseWorkload, RuntimeConnection};
use crate::error::PersistenceError;
use diesel::{QueryableByName, sql_types::Text};
use diesel_async::{AsyncConnection, RunQueryDsl, TransactionManager};
use futures::{FutureExt, future::BoxFuture};
use std::{
    future::Future,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

tokio::task_local! {static CURRENT_READ:QueryReadScope;}
#[derive(Clone)]
pub struct QueryReadScope {
    owner: Weak<DatabaseRuntimeInner>,
    state: Arc<ReadState>,
}
struct ReadState {
    deadline: Instant,
    cancelled: AtomicBool,
    notify: Notify,
    owner_guard: OnceLock<Arc<dyn Send + Sync>>,
}
impl QueryReadScope {
    pub fn new(database: &DatabaseRuntime, timeout: Duration) -> Result<Self, PersistenceError> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .filter(|_| !timeout.is_zero())
            .ok_or(PersistenceError::ParamInvalid(Some(
                "invalid query read deadline".into(),
            )))?;
        Ok(Self {
            owner: Arc::downgrade(&database.inner),
            state: Arc::new(ReadState {
                deadline,
                cancelled: AtomicBool::new(false),
                notify: Notify::new(),
                owner_guard: OnceLock::new(),
            }),
        })
    }
    pub fn deadline(&self) -> Instant {
        self.state.deadline
    }
    /// Retains the outer read permit in every accepted backend scope, including
    /// force cancellation of its service task during the absolute shutdown.
    pub fn retain_owner(&self, guard: Arc<dyn Send + Sync>) {
        assert!(
            self.state.owner_guard.set(guard).is_ok(),
            "query read owner is already installed"
        );
    }
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::Release);
        self.state.notify.notify_waiters();
    }
    pub fn is_cancelled(&self) -> bool {
        AtomicBool::load(&self.state.cancelled, Ordering::Acquire)
    }
    pub async fn cancelled(&self) {
        loop {
            let notified = self.state.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
    pub fn check(&self, database: &DatabaseRuntime) -> Result<(), PersistenceError> {
        if self.is_cancelled() || Instant::now() >= self.deadline() {
            Err(PersistenceError::OperationDeadlineExceeded {
                backend: database.backend(),
                workload: DatabaseWorkload::Foreground,
            })
        } else {
            Ok(())
        }
    }
    pub(super) fn remaining(
        &self,
        database: &DatabaseRuntime,
    ) -> Result<Duration, PersistenceError> {
        self.check(database)?;
        Ok(self.deadline().saturating_duration_since(Instant::now()))
    }
    pub async fn scope<F: Future>(&self, future: F) -> F::Output {
        CURRENT_READ.scope(self.clone(), future).await
    }
    pub(super) fn current(database: &DatabaseRuntime, workload: DatabaseWorkload) -> Option<Self> {
        if workload != DatabaseWorkload::Foreground {
            return None;
        }
        CURRENT_READ
            .try_with(|scope| {
                scope
                    .owner
                    .upgrade()
                    .filter(|owner| Arc::ptr_eq(owner, &database.inner))
                    .map(|_| scope.clone())
            })
            .ok()
            .flatten()
    }
    /// Cooperative checks between bounded SQL pages and domain aggregation.
    pub fn check_current(database: &DatabaseRuntime) -> Result<(), PersistenceError> {
        Self::current(database, DatabaseWorkload::Foreground)
            .map_or(Ok(()), |scope| scope.check(database))
    }
}

/// An accepted scoped operation already owns this connection and task-local
/// scope. Refresh each subsequent PG statement's transaction-local deadline;
/// a later statement cannot restart the original full timeout.
pub(crate) async fn before_statement<C>(connection: &mut C) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<Text>,
    String: diesel::serialize::ToSql<Text, C::Backend>,
{
    if std::any::TypeId::of::<C::Backend>() != std::any::TypeId::of::<diesel::pg::Pg>() {
        return Ok(());
    }
    let Some(scope) = CURRENT_READ.try_with(Clone::clone).ok() else {
        return Ok(());
    };
    if scope.is_cancelled() {
        return Err(PersistenceError::OperationDeadlineExceeded {
            backend: super::DatabaseBackendKind::Postgres,
            workload: DatabaseWorkload::Foreground,
        });
    }
    let remaining = scope
        .deadline()
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(PersistenceError::OperationDeadlineExceeded {
            backend: super::DatabaseBackendKind::Postgres,
            workload: DatabaseWorkload::Foreground,
        })?;
    let milliseconds = remaining
        .as_millis()
        .saturating_add(u128::from(remaining.subsec_nanos() % 1_000_000 != 0))
        .min(i32::MAX as u128)
        .max(1)
        .to_string();
    diesel_async::RunQueryDsl::execute(diesel::sql_query("SELECT set_config('statement_timeout',$1,true),set_config('idle_in_transaction_session_timeout',$1,true)")
        .bind::<Text,_>(milliseconds), &mut *connection).await.map_err(PersistenceError::from)?;
    Ok(())
}

#[derive(QueryableByName)]
struct Settings {
    #[diesel(sql_type=Text)]
    statement: String,
    #[diesel(sql_type=Text)]
    idle: String,
}
fn discard_postgres(connection: &mut diesel_async::AsyncPgConnection) {
    *<diesel_async::AsyncPgConnection as AsyncConnection>::TransactionManager::transaction_manager_status_mut(connection)
        =diesel::connection::TransactionManagerStatus::InError;
}
pub(super) async fn execute<R, E, F>(
    database: &DatabaseRuntime,
    connection: &mut RuntimeConnection,
    scope: Option<QueryReadScope>,
    operation: F,
) -> Result<Result<R, E>, PersistenceError>
where
    F: for<'a> FnOnce(&'a mut RuntimeConnection) -> BoxFuture<'a, Result<R, E>>,
{
    let Some(scope) = scope else {
        return Ok(operation(connection).await);
    };
    scope.check(database)?;
    let settings = if let RuntimeConnection::Postgres(pg) = connection {
        let settings=diesel::sql_query("SELECT current_setting('statement_timeout') AS statement,current_setting('idle_in_transaction_session_timeout') AS idle")
            .get_result::<Settings>(&mut **pg).await.map_err(PersistenceError::from)?;
        let millis = scope
            .remaining(database)?
            .as_nanos()
            .div_ceil(1_000_000)
            .max(1);
        // PostgreSQL's GUC is an i32 millisecond count. Long scopes use its
        // supported per-statement ceiling; the absolute owner deadline remains.
        let value = millis.min(i32::MAX as u128).to_string();
        if let Err(error)=diesel::sql_query("SELECT set_config('statement_timeout',$1,false),set_config('idle_in_transaction_session_timeout',$1,false)")
            .bind::<Text,_>(value).execute(&mut **pg).await {
            discard_postgres(pg);return Err(PersistenceError::from(error));
        }
        Some(settings)
    } else {
        None
    };
    let result = scope
        .scope(std::panic::AssertUnwindSafe(async { operation(connection).await }).catch_unwind())
        .await;
    if let (RuntimeConnection::Postgres(pg), Some(settings)) = (connection, settings) {
        if let Err(error)=diesel::sql_query("SELECT set_config('statement_timeout',$1,false),set_config('idle_in_transaction_session_timeout',$2,false)")
            .bind::<Text,_>(settings.statement).bind::<Text,_>(settings.idle).execute(&mut **pg).await {
            discard_postgres(pg);return Err(PersistenceError::from(error));
        }
    }
    scope.check(database)?;
    result.map_err(|_| {
        PersistenceError::InternalServerError(Some("query read backend panicked".into()))
    })
}
