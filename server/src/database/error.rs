use thiserror::Error;

use super::runtime::{DatabaseBackendKind, DatabaseWorkload};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum DatabaseRuntimeInitError {
    #[error("database runtime configuration is invalid")]
    InvalidConfig,
    #[error("failed to initialize the {backend} database runtime")]
    Pool { backend: DatabaseBackendKind },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PersistenceError {
    #[error("persistence input is invalid")]
    ParamInvalid(Option<String>),
    #[error("database operation failed")]
    DatabaseFatal(Option<String>),
    #[error("database uniqueness constraint conflicted")]
    DatabaseDup(Option<String>),
    #[error("persisted data was not found")]
    NotFound(Option<String>),
    #[error("API key secret is unavailable")]
    ApiKeySecretUnavailable,
    #[error("persistence invariant failed")]
    InternalServerError(Option<String>),
    #[error("database runtime is shutting down")]
    ShuttingDown,
    #[error("nested database runtime acquisition is forbidden")]
    NestedOperation,
    #[error("database admission queue is full for {workload}")]
    QueueFull { workload: DatabaseWorkload },
    #[error("database acquisition timed out for {workload}")]
    AcquireTimeout { workload: DatabaseWorkload },
    #[error("database connection acquisition failed for {backend}")]
    PoolAcquire { backend: DatabaseBackendKind },
    #[error("database operation exceeded its deadline for {backend}/{workload}")]
    OperationDeadlineExceeded {
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
    },
    #[error("database operation failed for {backend}/{workload}")]
    Execution {
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
    },
    #[error("database readiness probe cannot start immediately for {backend}")]
    ReadinessUnavailable { backend: DatabaseBackendKind },
    #[error("database operation result channel closed")]
    ResultChannelClosed,
}

impl From<diesel::result::Error> for PersistenceError {
    fn from(error: diesel::result::Error) -> Self {
        Self::DatabaseFatal(Some(error.to_string()))
    }
}

impl PersistenceError {
    #[cfg(test)]
    pub(crate) const fn execution(
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
    ) -> Self {
        Self::Execution { backend, workload }
    }
}

#[cfg(test)]
mod tests {
    use super::PersistenceError;

    #[test]
    fn diesel_errors_stay_in_the_persistence_layer() {
        let error = PersistenceError::from(diesel::result::Error::NotFound);
        assert!(matches!(
            error,
            PersistenceError::DatabaseFatal(Some(message)) if message == "Record not found"
        ));
    }

    #[test]
    fn persistence_categories_retain_typed_diagnostic_details() {
        let message = "unique key api_key_name".to_string();
        let error = PersistenceError::DatabaseDup(Some(message.clone()));
        assert!(matches!(
            error,
            PersistenceError::DatabaseDup(Some(actual)) if actual == message
        ));
    }
}
