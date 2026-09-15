mod export;
pub mod money;
mod period_summary;
pub(crate) mod projection;
pub(crate) mod query;
mod rebuild;
mod reconciliation;
mod retrieval;
mod service;
pub mod time;
pub mod types;
mod usd_backfill;

use thiserror::Error;

use cyder_domain::cost::analysis::{CostAnalysisTimeRange, MAX_ANALYSIS_RANGE_MS};

#[cfg(test)]
use cyder_domain::cost::analysis::MAX_ANALYSIS_RANGE_DAYS;

#[cfg(test)]
pub(crate) use export::COST_ANALYSIS_CSV_HEADERS;
pub(crate) use export::CostAnalysisExportFile;
pub(crate) use rebuild::CostAnalysisDrainReport;
pub(crate) use service::*;
pub use time::{
    CostAnalysisBucket, CostAnalysisBucketGranularity, CostAnalysisInterval, CostAnalysisTimezone,
    CostAnalysisTimezoneError, LocalDateTimeResolution, resolve_effective_timezone,
};
pub use types::*;
pub(crate) use usd_backfill::UsdBackfillStartError;

pub const DEFAULT_RECONCILIATION_BATCH_SIZE: usize = 500;
pub const MAX_RECONCILIATION_BATCH_SIZE: usize = 5_000;
pub const MAX_QUERY_SCAN_ROWS: u64 = 1_000_000;
pub const MAX_EXPORT_ROWS: u64 = 50_000;
pub const MAX_BUCKETS: usize = 1_000;
pub const DEFAULT_REQUEST_PAGE_SIZE: u16 = 50;
pub const MAX_REQUEST_PAGE_SIZE: u16 = 200;
pub const ALLOWED_TOP_N: [u16; 3] = [5, 10, 20];

pub const QUERY_SCOPE_TOO_LARGE_CODE: u16 = 1517;
pub const PROJECTION_UNAVAILABLE_CODE: u16 = 1518;
#[cfg(test)]
pub(crate) const PROJECTION_SCHEMA_UPGRADE_REQUIRED_SAFE_CODE: &str =
    "COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED";
pub(crate) const PROJECTION_REBUILD_INTERRUPTED_SAFE_CODE: &str =
    "COST_ANALYSIS_PROJECTION_REBUILD_INTERRUPTED";
pub const EXPORT_TOO_LARGE_CODE: u16 = 1519;
pub const REBUILD_IN_PROGRESS_CODE: u16 = 1520;
pub const AMOUNT_OUT_OF_RANGE_CODE: u16 = 1521;
pub const USD_BACKFILL_ALREADY_RUNNING_CODE: u16 = 1522;
pub const USD_BACKFILL_NO_WORK_CODE: u16 = 1523;
pub const USD_BACKFILL_SHUTTING_DOWN_CODE: u16 = 1524;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CostAnalysisError {
    #[error("analysis request is invalid: {0}")]
    InvalidRequest(String),
    #[error("QUERY_SCOPE_TOO_LARGE")]
    QueryScopeTooLarge,
    #[error("COST_ANALYSIS_PROJECTION_UNAVAILABLE")]
    ProjectionUnavailable,
    #[error("EXPORT_SCOPE_TOO_LARGE")]
    ExportTooLarge,
    #[error("COST_ANALYSIS_REBUILD_IN_PROGRESS")]
    RebuildInProgress,
    #[error("COST_ANALYSIS_AMOUNT_OUT_OF_RANGE")]
    AmountOutOfRange,
    #[error("COST_ANALYSIS_INTEGRITY_ERROR")]
    ProjectionIntegrity,
    #[error("COST_ANALYSIS_STORAGE_ERROR")]
    Storage,
}

impl CostAnalysisError {
    pub const fn manager_code(&self) -> Option<u16> {
        match self {
            Self::QueryScopeTooLarge => Some(QUERY_SCOPE_TOO_LARGE_CODE),
            Self::ProjectionUnavailable => Some(PROJECTION_UNAVAILABLE_CODE),
            Self::ExportTooLarge => Some(EXPORT_TOO_LARGE_CODE),
            Self::RebuildInProgress => Some(REBUILD_IN_PROGRESS_CODE),
            Self::AmountOutOfRange => Some(AMOUNT_OUT_OF_RANGE_CODE),
            Self::InvalidRequest(_) | Self::ProjectionIntegrity | Self::Storage => None,
        }
    }
}

pub fn validate_top_n(value: u16) -> Result<u16, CostAnalysisError> {
    if ALLOWED_TOP_N.contains(&value) {
        Ok(value)
    } else {
        Err(CostAnalysisError::InvalidRequest(
            "top_n must be one of 5, 10, or 20".to_string(),
        ))
    }
}

pub fn validate_request_page_size(value: u16) -> Result<u16, CostAnalysisError> {
    if (1..=MAX_REQUEST_PAGE_SIZE).contains(&value) {
        Ok(value)
    } else {
        Err(CostAnalysisError::InvalidRequest(format!(
            "request page size must be between 1 and {MAX_REQUEST_PAGE_SIZE}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_limits_and_manager_codes_match_the_r75_contract() {
        assert_eq!(MAX_QUERY_SCAN_ROWS, 1_000_000);
        assert_eq!(MAX_EXPORT_ROWS, 50_000);
        assert_eq!(MAX_BUCKETS, 1_000);
        assert_eq!(MAX_ANALYSIS_RANGE_DAYS, 1_827);
        assert_eq!(ALLOWED_TOP_N, [5, 10, 20]);
        assert_eq!(validate_top_n(10), Ok(10));
        assert!(validate_top_n(15).is_err());
        assert_eq!(validate_request_page_size(200), Ok(200));
        assert!(validate_request_page_size(201).is_err());
        assert_eq!(
            CostAnalysisError::QueryScopeTooLarge.manager_code(),
            Some(1517)
        );
        assert_eq!(
            CostAnalysisError::AmountOutOfRange.manager_code(),
            Some(1521)
        );
    }
}
