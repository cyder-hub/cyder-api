//! Native V24 request reads. Parent pages and streamed tool batches stay separate.
mod context;
mod detail;
mod diagnostics;
pub(crate) mod filter;
mod options;
mod page;
mod projection;
pub(crate) mod rows;
pub(crate) mod tools;
use crate::error::PersistenceError;
pub use context::{HistoricalOwnerV24, HistoricalRequestContextV24, HistoricalToolContextV24};
pub use detail::{RequestDetailV24, RequestToolDetailV24};
pub use diagnostics::{
    DiagnosticAvailability, DiagnosticEventView, DiagnosticParametersView, DiagnosticReadReason,
    DiagnosticSideView, RequestDiagnosticFacts, RequestTransformDiagnostics,
};
pub use filter::RequestFiltersV24;
pub use options::{RequestFilterOptionV24, RequestFilterOptionsV24};
pub use page::{
    RequestCursorV24, RequestNumberedPageV24, RequestPageV24, RequestQueryRepositoryV24,
};
pub use projection::{
    RequestCurrencyAmountV24, RequestMoneyTotalsV24, RequestSummaryV24, RequestTotalsV24,
    RequestUsageSummaryV24,
};
pub use rows::{RequestDataSummaryV24, RequestDisplayV24, RequestRootV24, RequestToolSummaryV24};
fn invalid(reason: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("invalid V24 request read: {reason}")))
}
fn parameter(reason: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(reason.to_owned()))
}
