use std::{sync::Arc, time::Duration};

use futures::future::BoxFuture;
use tokio::sync::oneshot;

use crate::error::PersistenceError;

use super::{
    DatabaseRuntime, RuntimeConnection,
    admission::{ActiveOperationGuard, DatabaseWorkload},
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
        self.run_domain(workload, false, operation)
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
        self.run_domain(workload, false, operation).await?
    }

    /// Runs only projections that are replayable from retained source facts.
    /// SQLite uses a separate WAL NORMAL pool; durable evidence stays on FULL.
    pub(crate) async fn run_projection_db<R, F>(&self, operation: F) -> crate::DbResult<R>
    where
        R: Send + 'static,
        F: for<'connection> FnOnce(
                &'connection mut RuntimeConnection,
            ) -> BoxFuture<'connection, crate::DbResult<R>>
            + Send
            + 'static,
    {
        self.run_domain(DatabaseWorkload::Background, true, operation)
            .await?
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
        self.run_domain(workload, false, operation)
            .await
            .map_err(E::from)?
    }

    async fn run_domain<R, E, F>(
        &self,
        workload: DatabaseWorkload,
        rebuildable_projection: bool,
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
        if DATABASE_OPERATION_SCOPE.try_with(|()| ()).is_ok() {
            return Err(PersistenceError::NestedOperation);
        }
        let admission = self.admit(workload).await?;
        let pool = if rebuildable_projection {
            self.inner
                .projection_pool
                .as_ref()
                .unwrap_or(&self.inner.pool)
        } else {
            &self.inner.pool
        };
        let acquire = pool.get_owned();
        let mut connection =
            match tokio::time::timeout(self.inner.queue_wait_timeout, acquire).await {
                Ok(Ok(connection)) => connection,
                Ok(Err(error)) => {
                    self.inner
                        .telemetry
                        .record_execution_error(self.backend(), workload);
                    return Err(error);
                }
                Err(_) => {
                    self.inner
                        .telemetry
                        .record_acquire_timeout(self.backend(), workload);
                    return Err(PersistenceError::AcquireTimeout { workload });
                }
            };
        let inner = Arc::clone(&self.inner);
        #[cfg(any(test, feature = "test-support"))]
        let measurement = inner.test_measurement.lock().unwrap().clone();
        let backend = self.backend();
        let deadline = inner.operation_deadline;
        let active = ActiveOperationGuard::try_new(Arc::clone(&inner), admission)
            .map_err(|_admission| PersistenceError::ShuttingDown)?;
        let (sender, receiver) = oneshot::channel();
        tokio::spawn(async move {
            let _active = active;
            #[cfg(any(test, feature = "test-support"))]
            super::measurement::instrument(&mut connection, &measurement);
            let (result, deadline_exceeded) = {
                let operation_future =
                    DATABASE_OPERATION_SCOPE.scope((), operation(&mut connection));
                #[cfg(any(test, feature = "test-support"))]
                let operation_future =
                    super::measurement::TEST_MEASUREMENT.scope(measurement, operation_future);
                tokio::pin!(operation_future);
                let deadline_sleep = tokio::time::sleep(deadline);
                tokio::pin!(deadline_sleep);
                tokio::select! {
                result = &mut operation_future => (result, false),
                () = &mut deadline_sleep => {
                    inner.telemetry.record_deadline(backend, workload);
                    (operation_future.await, true)
                }
                }
            };
            // Clear the test observer before returning the pooled connection:
            // a later checkout's validation query belongs to no prior owner.
            #[cfg(any(test, feature = "test-support"))]
            super::measurement::instrument(&mut connection, &None);
            let result = if deadline_exceeded {
                Err(PersistenceError::OperationDeadlineExceeded { backend, workload })
            } else {
                match &result {
                    Ok(_) => inner.telemetry.record_success(backend, workload),
                    Err(_) => inner.telemetry.record_execution_error(backend, workload),
                }
                Ok(result)
            };
            let _ = sender.send(result);
        });

        receiver
            .await
            .map_err(|_| PersistenceError::ResultChannelClosed)?
    }
}
