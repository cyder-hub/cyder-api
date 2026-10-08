//! An absolute read budget shared by every page in one evaluation tick.
//! DatabaseRuntime retains admitted work; SQLite checks the deadline inside
//! SQL and PostgreSQL uses transaction-local server statement timeouts.
use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
};
use diesel::{
    QueryableByName,
    serialize::{Output, ToSql},
    sql_types::{Bool, Integer},
    sqlite::Sqlite,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct OperationsReadBudget {
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    stop_flag: Option<Arc<AtomicBool>>,
    active_reads: Arc<AtomicUsize>,
}
impl OperationsReadBudget {
    pub fn new(duration: Duration) -> Self {
        Self {
            deadline: Instant::now()
                + duration.min(Duration::from_millis(
                    cyder_domain::operations::EVALUATION_BUDGET_MS as u64,
                )),
            cancelled: Arc::new(AtomicBool::new(false)),
            stop_flag: None,
            active_reads: Arc::new(AtomicUsize::new(0)),
        }
    }
    /// Automatic operations work stops inside SQL when DRAINING begins.
    pub fn with_stop_flag(mut self, flag: Arc<AtomicBool>) -> Self {
        self.stop_flag = Some(flag);
        self
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn expired(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
            || self
                .stop_flag
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Acquire))
            || self.deadline_reached()
    }
    pub fn deadline_reached(&self) -> bool {
        Instant::now() >= self.deadline
    }
    /// Includes admitted/queued work after its caller stops waiting. The
    /// runtime closure owns the guard until backend cleanup actually finishes.
    pub fn has_active_reads(&self) -> bool {
        self.active_reads.load(Ordering::Acquire) != 0
    }
    pub(super) fn owner_guard(&self) -> ReadOwnerGuard {
        self.active_reads.fetch_add(1, Ordering::AcqRel);
        ReadOwnerGuard(Arc::clone(&self.active_reads))
    }
    pub(super) fn remaining_ms(
        &self,
        backend: DatabaseBackendKind,
    ) -> Result<u64, PersistenceError> {
        self.check(backend)?;
        Ok(u64::try_from(
            self.deadline
                .saturating_duration_since(Instant::now())
                .as_millis(),
        )
        .unwrap_or(u64::MAX)
        .max(1))
    }
    pub fn check(&self, backend: DatabaseBackendKind) -> Result<(), PersistenceError> {
        if self.expired() {
            Err(PersistenceError::OperationDeadlineExceeded {
                backend,
                workload: DatabaseWorkload::Background,
            })
        } else {
            Ok(())
        }
    }
    pub(super) fn caller_guard(&self) -> CallerGuard {
        CallerGuard(Some(self.clone()))
    }
}
pub(super) struct ReadOwnerGuard(Arc<AtomicUsize>);
impl Drop for ReadOwnerGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Default for OperationsReadBudget {
    fn default() -> Self {
        Self::new(Duration::from_millis(
            cyder_domain::operations::EVALUATION_BUDGET_MS as u64,
        ))
    }
}
pub(super) struct CallerGuard(Option<OperationsReadBudget>);
impl CallerGuard {
    pub(super) fn disarm(&mut self) {
        self.0 = None;
    }
}
impl Drop for CallerGuard {
    fn drop(&mut self) {
        if let Some(budget) = &self.0 {
            budget.cancel();
        }
    }
}

#[derive(Debug)]
struct SqliteDeadlineResult(bool);
impl ToSql<Bool, Sqlite> for SqliteDeadlineResult {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> diesel::serialize::Result {
        if self.0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "operations read budget expired",
            )
            .into());
        }
        out.set_value(1_i32);
        Ok(diesel::serialize::IsNull::No)
    }
}
#[derive(QueryableByName)]
struct BusyTimeout {
    #[diesel(sql_type=Integer)]
    timeout: i32,
}
pub(super) struct ReadLease {
    sqlite_busy_timeout: Option<i32>,
}
pub(super) async fn prepare(
    connection: &mut RuntimeConnection,
    budget: &OperationsReadBudget,
) -> Result<ReadLease, PersistenceError> {
    match connection {
        RuntimeConnection::Postgres(_) => {
            budget.check(DatabaseBackendKind::Postgres)?;
            Ok(ReadLease {
                sqlite_busy_timeout: None,
            })
        }
        RuntimeConnection::Sqlite(connection) => {
            let milliseconds = budget.remaining_ms(DatabaseBackendKind::Sqlite)?;
            let probe = budget.clone();
            let old = connection
                .spawn_blocking(move |connection| {
                    use diesel::connection::SimpleConnection;
                    let old = diesel::RunQueryDsl::get_result::<BusyTimeout>(
                        diesel::sql_query("PRAGMA busy_timeout"),
                        connection,
                    )?
                    .timeout;
                    connection.register_noarg_sql_function::<Bool, SqliteDeadlineResult, _>(
                        "cyder_ops_read_budget",
                        false,
                        move || SqliteDeadlineResult(probe.expired()),
                    )?;
                    connection.batch_execute(&format!(
                        "PRAGMA busy_timeout={};",
                        milliseconds.min(old.max(0) as u64)
                    ))?;
                    Ok::<_, diesel::result::Error>(old)
                })
                .await
                .map_err(PersistenceError::from)?;
            Ok(ReadLease {
                sqlite_busy_timeout: Some(old),
            })
        }
    }
}
pub(super) async fn restore(
    connection: &mut RuntimeConnection,
    lease: ReadLease,
) -> Result<(), PersistenceError> {
    if let (RuntimeConnection::Sqlite(connection), Some(old)) =
        (connection, lease.sqlite_busy_timeout)
    {
        connection
            .spawn_blocking(move |connection| {
                use diesel::connection::SimpleConnection;
                connection.register_noarg_sql_function::<Bool, SqliteDeadlineResult, _>(
                    "cyder_ops_read_budget",
                    false,
                    || SqliteDeadlineResult(false),
                )?;
                connection.batch_execute(&format!("PRAGMA busy_timeout={old};"))
            })
            .await
            .map_err(PersistenceError::from)?;
    }
    Ok(())
}
pub(super) fn sql_guard(database: &DatabaseRuntime) -> &'static str {
    match database.backend() {
        DatabaseBackendKind::Postgres => "TRUE",
        DatabaseBackendKind::Sqlite => "cyder_ops_read_budget()",
    }
}

#[cfg(any(test, feature = "test-support"))]
impl super::OperationsEvidenceRepository {
    /// Pauses an actual read transaction after SQL, before commit/connection
    /// cleanup. Test-local gates make abandoned caller ownership deterministic.
    pub async fn read_ownership_probe(
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
        started: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    ) -> Result<(), PersistenceError> {
        use crate::runtime::db_execute;
        use diesel_async::AsyncConnection;
        let backend = database.backend();
        let owner = budget.owner_guard();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    let _owner = owner;
                    let lease = prepare(connection, &budget).await?;
                    let result = db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("SELECT 1"),
                                &mut *conn,
                            )
                            .await?;
                            started.notify_one();
                            release.notified().await;
                            Ok(())
                        })
                        .await
                    });
                    restore(connection, lease).await?;
                    budget.check(backend)?;
                    result
                })
            })
            .await
    }
    /// Executes only fixed test SQL on the normal shared Background owner.
    /// It proves that the backend budget fails, then cleans the same connection.
    pub async fn read_budget_probe(
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
    ) -> Result<(), PersistenceError> {
        use crate::runtime::db_execute;
        use diesel_async::AsyncConnection;
        let backend = database.backend();
        let owner = budget.owner_guard();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    let _owner = owner;
                    let lease = prepare(connection, &budget).await?;
                    let result = db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            let remaining = budget.remaining_ms(backend)?;
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(format!(
                                        "SET LOCAL statement_timeout={remaining}"
                                    )),
                                    &mut *conn,
                                )
                                .await?;
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query("SELECT pg_sleep(0.05)"),
                                    &mut *conn,
                                )
                                .await?;
                            } else {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query("SELECT cyder_ops_read_budget()"),
                                    &mut *conn,
                                )
                                .await?;
                            }
                            Ok(())
                        })
                        .await
                    });
                    restore(connection, lease).await?;
                    if backend == DatabaseBackendKind::Sqlite {
                        db_execute!(connection as conn, no_models, {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("SELECT cyder_ops_read_budget()"),
                                &mut **conn,
                            )
                            .await?;
                        });
                    }
                    result
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_absolute_budget_is_shared_and_cancelled_callers_stop_it() {
        let budget = OperationsReadBudget::default();
        let clone = budget.clone();
        let guard = budget.caller_guard();
        drop(guard);
        assert!(clone.expired());
        assert!(clone.check(DatabaseBackendKind::Sqlite).is_err());
    }
    #[test]
    fn successful_page_does_not_cancel_the_next_page_and_zero_budget_is_expired() {
        let budget = OperationsReadBudget::default();
        let mut guard = budget.caller_guard();
        guard.disarm();
        drop(guard);
        assert!(!budget.expired());
        assert!(OperationsReadBudget::new(Duration::ZERO).expired());
    }
    #[test]
    fn cancelling_a_caller_does_not_release_its_actual_backend_owner() {
        let budget = OperationsReadBudget::default();
        let owner = budget.owner_guard();
        budget.cancel();
        assert!(budget.has_active_reads());
        drop(owner);
        assert!(!budget.has_active_reads());
    }
}
