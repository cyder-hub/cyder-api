pub(crate) mod admin;
pub(crate) mod admin_time;
pub(crate) mod process;
pub mod service;
pub(crate) mod statistics;
pub mod types;
#[cfg(any(test, feature = "test-support"))]
pub use crate::service::query_read::QueryReadTestGate;
pub use service::MetricsService;

#[cfg(test)]
pub(in crate::service) use service::current_statistics_tests::current_test_database;

use cyder_database::error::PersistenceError;

#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    #[error("Metrics persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("Metrics query input is invalid")]
    InvalidInput(Option<String>),
    #[error("fact query capacity exceeded")]
    ReadBusy,
    #[error("fact query timed out")]
    ReadTimeout,
    #[error("fact query failed")]
    ReadFailed(String),
}
