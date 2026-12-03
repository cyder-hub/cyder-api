//! Request reads. Parent pages and streamed tool batches stay separate.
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
pub use context::{HistoricalOwner, HistoricalRequestContext, HistoricalToolContext};
pub use detail::{RequestDetailView, RequestToolDetailView};
pub use diagnostics::{
    DiagnosticAvailability, DiagnosticEventView, DiagnosticParametersView, DiagnosticReadReason,
    DiagnosticSideView, RequestDiagnosticFacts, RequestTransformDiagnostics,
};
pub use filter::RequestFilters;
pub use options::{RequestFilterOption, RequestFilterOptions};
pub use page::{RequestCursor, RequestNumberedPage, RequestPage, RequestQueryRepository};
pub use projection::{
    RequestCurrencyAmount, RequestDiagnosticActor, RequestMoneyTotals, RequestSummary,
    RequestTotals, RequestUsageSummary,
};
pub use rows::{RequestDataSummary, RequestDisplay, RequestRoot, RequestToolSummary};
fn invalid(reason: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("invalid request read: {reason}")))
}
fn parameter(reason: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(reason.to_owned()))
}

use serde::Serialize;
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestStat {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProviderRuntime {
    pub provider_id: i64,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub last_request_at: Option<i64>,
    pub last_error_at: Option<i64>,
}
