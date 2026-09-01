pub mod dashboard;
mod ingest;
pub(crate) mod process;
pub mod provider_runtime;
pub mod query;
pub mod reconciliation;
pub mod rollup;
pub mod runtime_overview;
pub mod service;
pub mod types;
pub mod usage;

pub use service::MetricsService;

use cyder_database::error::PersistenceError;

#[derive(Debug, thiserror::Error)]
pub enum MetricsError {
    #[error("Metrics persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("Metrics query input is invalid")]
    InvalidInput(Option<String>),
}
