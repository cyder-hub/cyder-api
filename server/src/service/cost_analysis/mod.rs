//! Pure calendar/timezone tools shared by fact queries and FX updates.
pub mod time;
pub use time::{
    CostAnalysisBucket, CostAnalysisBucketGranularity, CostAnalysisInterval, CostAnalysisTimezone,
    CostAnalysisTimezoneError, LocalDateTimeResolution, resolve_effective_timezone,
};
pub const MAX_BUCKETS: usize = 1_000;
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CostAnalysisError {
    #[error("analysis interval is invalid")]
    InvalidInterval,
    #[error("analysis query scope is too large")]
    QueryScopeTooLarge,
}
