//! Read-only fact plans and repositories. Aggregates exist only during a query.
pub mod facts;
pub use facts::StatisticsOperationsRecordSelection;
pub(crate) use facts::selection::Bind as OperationsRecordBind;
pub(crate) use facts::{OperationsRecordScope, numbered_parameters};
mod types_operations;
mod types_self;
pub use types_operations::*;
pub use types_self::*;
pub struct StatisticsRepository;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsBucketRange {
    pub start_ms: i64,
    pub end_ms: i64,
}
// Only frozen historical migration/test boundaries use the retired epoch.
pub const STATISTICS_SCHEMA_EPOCH: i64 = 3;
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn statistics_epoch(database: &crate::runtime::DatabaseRuntime) -> i64 {
    database.historical_statistics_epoch()
}
pub use crate::bootstrap::statistics_summary_state::StatisticsSummaryInitialization;
#[cfg(any(test, feature = "test-support"))]
pub use crate::bootstrap::statistics_summary_state::{
    StatisticsSummaryStartupProbe, StatisticsSummaryTestOptions,
};
