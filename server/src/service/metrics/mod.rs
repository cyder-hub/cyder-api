mod dispatch;
pub(crate) mod operations;
pub(crate) mod process;
pub(crate) mod query_cache;
pub mod service;
#[cfg(test)]
pub(crate) use service::current_statistics_tests::drain_statistics_for_test;
pub(crate) mod statistics;
pub mod types;
#[cfg(any(test, feature = "test-support"))]
pub use query_cache::StatisticsQueryTestGate;
pub use service::MetricsService;

#[cfg(test)]
pub(in crate::service) use service::current_statistics_tests::current_test_database;

use cyder_database::error::PersistenceError;

#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    #[error(transparent)]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error("metrics command owner failed")]
    CommandTask,
    #[error("Metrics persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("Metrics query input is invalid")]
    InvalidInput(Option<String>),
}
