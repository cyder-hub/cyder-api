pub(crate) mod process;
pub(crate) mod query_cache;
pub mod service;
pub(crate) mod statistics;
pub mod types;
pub use service::MetricsService;

use cyder_database::error::PersistenceError;

#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    #[error("Metrics persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("Metrics query input is invalid")]
    InvalidInput(Option<String>),
}
