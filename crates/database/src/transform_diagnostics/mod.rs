//! SQL read model for immutable Transform diagnostic facts.

mod classification;
mod repository;

pub(crate) use classification::{TransformDiagnosticFilters, request_record_filter_predicate};
pub use repository::{
    TRANSFORM_DIAGNOSTICS_GLOBAL_DATA_QUERY_COUNT, TRANSFORM_DIAGNOSTICS_SOURCE_DATA_QUERY_COUNT,
    TransformDiagnosticsGlobalSummary, TransformDiagnosticsRepository, TransformIssueAggregate,
    TransformOutcomeBucket, TransformSourceDiagnosticsSignal,
};
