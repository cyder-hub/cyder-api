//! Read-only fact plans and repositories. Aggregates exist only during a query.
pub mod facts;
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
