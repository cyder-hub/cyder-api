use std::{sync::Arc, time::Duration};

use futures::future::BoxFuture;
use tokio::sync::oneshot;

use crate::error::PersistenceError;

use super::{
    DatabaseRuntime, RuntimeConnection,
    admission::{ActiveOperationGuard, DatabaseWorkload},
    observation::{DatabaseObservationOutcome, DatabaseObservationScope, DatabaseOperationTiming},
};

tokio::task_local! {
    static DATABASE_OPERATION_SCOPE: ();
}

impl DatabaseRuntime {
    pub fn operation_deadline(&self) -> Duration {
        self.inner.operation_deadline
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) async fn run<R, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> Result<R, PersistenceError>
    where
        R: Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            )
                -> BoxFuture<'connection, Result<R, PersistenceError>>
            + Send
            + 'static,
    {
        self.run_domain(workload, operation)
            .await?
            .map_err(|error| error)
    }

    /// Runs a test-only operation through the normal admission, deadline, and
    /// telemetry path without exposing the backend connection.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn run_test_operation<R, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> Result<R, PersistenceError>
    where
        R: Send + 'static,
        F: FnOnce() -> BoxFuture<'static, Result<R, PersistenceError>> + Send + 'static,
    {
        self.run(workload, move |_connection| operation()).await
    }

    pub(crate) async fn run_db<R, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> crate::DbResult<R>
    where
        R: Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, crate::DbResult<R>>
            + Send
            + 'static,
    {
        self.run_domain(workload, operation).await?
    }

    pub(crate) async fn run_write_db<R, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> crate::DbResult<R>
    where
        R: Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, crate::DbResult<R>>
            + Send
            + 'static,
    {
        self.run_write_domain_error(workload, operation).await
    }

    pub(crate) async fn run_domain_error<R, E, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> Result<R, E>
    where
        R: Send + 'static,
        E: From<PersistenceError> + Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, Result<R, E>>
            + Send
            + 'static,
    {
        self.run_domain(workload, operation)
            .await
            .map_err(E::from)?
    }

    pub(crate) async fn run_write_domain_error<R, E, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> Result<R, E>
    where
        R: Send + 'static,
        E: From<PersistenceError> + Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, Result<R, E>>
            + Send
            + 'static,
    {
        self.run_domain_access(workload, operation, true)
            .await
            .map_err(E::from)?
    }

    async fn run_domain<R, E, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
    ) -> Result<Result<R, E>, PersistenceError>
    where
        R: Send + 'static,
        E: Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, Result<R, E>>
            + Send
            + 'static,
    {
        self.run_domain_access(workload, operation, false).await
    }

    async fn run_domain_access<R, E, F>(
        &self,
        workload: DatabaseWorkload,
        operation: F,
        write: bool,
    ) -> Result<Result<R, E>, PersistenceError>
    where
        R: Send + 'static,
        E: Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, Result<R, E>>
            + Send
            + 'static,
    {
        let mut timing = DatabaseOperationTiming::start(self, workload);
        let read_scope = super::query_read::QueryReadScope::current(self, workload);
        if DATABASE_OPERATION_SCOPE.try_with(|()| ()).is_ok() {
            timing.finish(DatabaseObservationOutcome::Rejected);
            return Err(PersistenceError::NestedOperation);
        }
        let admission = match self.admit(workload, write).await {
            Ok(admission) => admission,
            Err(error) => {
                timing.finish(observation_error(&error));
                return Err(error);
            }
        };
        timing.admitted();
        let pool = &self.inner.pool;
        let acquire = pool.get_owned_scoped(read_scope.as_ref(), self);
        let acquire_wait = read_scope
            .as_ref()
            .map(|scope| scope.remaining(self))
            .transpose()?
            .unwrap_or(self.inner.queue_wait_timeout);
        let mut connection = match tokio::time::timeout(acquire_wait, acquire).await {
            Ok(Ok(connection)) => connection,
            Ok(Err(error)) => {
                self.inner
                    .telemetry
                    .record_execution_error(self.backend(), workload);
                timing.finish(observation_error(&error));
                return Err(error);
            }
            Err(_) => {
                self.inner
                    .telemetry
                    .record_acquire_timeout(self.backend(), workload);
                timing.finish(DatabaseObservationOutcome::Timeout);
                return Err(PersistenceError::AcquireTimeout { workload });
            }
        };
        timing.acquired();
        let inner = Arc::clone(&self.inner);
        #[cfg(any(test, feature = "test-support"))]
        let measurement = inner.test_measurement.lock().unwrap().clone();
        let backend = self.backend();
        let deadline = read_scope
            .as_ref()
            .map(|scope| scope.remaining(self))
            .transpose()?
            .unwrap_or(inner.operation_deadline);
        let absolute_deadline = read_scope
            .as_ref()
            .map(super::query_read::QueryReadScope::deadline);
        let database = self.clone();
        let read_scope_owner = read_scope.clone();
        let active = match ActiveOperationGuard::try_new(Arc::clone(&inner), admission) {
            Ok(active) => active,
            Err(_) => {
                timing.finish(DatabaseObservationOutcome::Rejected);
                return Err(PersistenceError::ShuttingDown);
            }
        };
        let (sender, receiver) = oneshot::channel();
        tokio::spawn(async move {
            let _active = active;
            #[cfg(any(test, feature = "test-support"))]
            super::measurement::instrument(&mut connection, &measurement);
            #[cfg(any(test, feature = "test-support"))]
            timing.install(&mut connection, &measurement);
            #[cfg(not(any(test, feature = "test-support")))]
            timing.install(&mut connection);
            let (result, deadline_exceeded) = {
                let operation_future = DATABASE_OPERATION_SCOPE.scope(
                    (),
                    super::query_read::execute(&database, &mut connection, read_scope, operation),
                );
                let operation_future =
                    DatabaseObservationScope::propagate(timing.scope(), operation_future);
                #[cfg(any(test, feature = "test-support"))]
                let operation_future =
                    super::measurement::TEST_MEASUREMENT.scope(measurement, operation_future);
                tokio::pin!(operation_future);
                let deadline_sleep = tokio::time::sleep_until(
                    absolute_deadline.unwrap_or_else(|| tokio::time::Instant::now() + deadline),
                );
                tokio::pin!(deadline_sleep);
                tokio::select! {
                result = &mut operation_future => (result, false),
                () = &mut deadline_sleep => {
                    inner.telemetry.record_deadline(backend, workload);
                    (operation_future.await, true)
                }
                }
            };
            // Clear all scoped observers before returning the pooled connection:
            // a later checkout's validation query belongs to no prior owner.
            super::observation::clear(&mut connection);
            timing.finish(if deadline_exceeded {
                DatabaseObservationOutcome::Timeout
            } else {
                match &result {
                    Ok(Ok(_)) => DatabaseObservationOutcome::Success,
                    Err(error) => observation_error(error),
                    Ok(Err(_)) => DatabaseObservationOutcome::Failure,
                }
            });
            let result = if deadline_exceeded {
                Err(PersistenceError::OperationDeadlineExceeded { backend, workload })
            } else {
                match &result {
                    Ok(Ok(_)) => inner.telemetry.record_success(backend, workload),
                    _ => inner.telemetry.record_execution_error(backend, workload),
                }
                result
            };
            drop(connection);
            drop(_active);
            drop(read_scope_owner);
            let _ = sender.send(result);
        });

        receiver
            .await
            .map_err(|_| PersistenceError::ResultChannelClosed)?
    }
}

fn observation_error(error: &PersistenceError) -> DatabaseObservationOutcome {
    match error {
        PersistenceError::QueueFull { .. } => DatabaseObservationOutcome::Busy,
        PersistenceError::AcquireTimeout { .. }
        | PersistenceError::OperationDeadlineExceeded { .. } => DatabaseObservationOutcome::Timeout,
        PersistenceError::ShuttingDown | PersistenceError::NestedOperation => {
            DatabaseObservationOutcome::Rejected
        }
        _ => DatabaseObservationOutcome::Failure,
    }
}
