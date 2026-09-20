//! Shared bounded time-range contract for current cost and credit projections.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_ANALYSIS_RANGE_DAYS: i64 = 1_827;
pub const MAX_ANALYSIS_RANGE_MS: i64 = MAX_ANALYSIS_RANGE_DAYS * 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisTimeRange {
    pub start_time: i64,
    pub end_time: i64,
}

impl CostAnalysisTimeRange {
    pub fn try_new(start_time: i64, end_time: i64) -> Result<Self, TimeRangeError> {
        if start_time < 0 || end_time <= start_time {
            return Err(TimeRangeError::InvalidBounds);
        }
        let span = end_time
            .checked_sub(start_time)
            .ok_or(TimeRangeError::InvalidBounds)?;
        if span > MAX_ANALYSIS_RANGE_MS {
            return Err(TimeRangeError::RangeTooLarge);
        }
        Ok(Self {
            start_time,
            end_time,
        })
    }

    pub const fn span_ms(self) -> i64 {
        self.end_time - self.start_time
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TimeRangeError {
    #[error("analysis time range must be a non-empty non-negative [start_time, end_time) interval")]
    InvalidBounds,
    #[error("analysis time range exceeds 1,827 days")]
    RangeTooLarge,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_is_half_open_and_bounded() {
        assert_eq!(
            CostAnalysisTimeRange::try_new(0, MAX_ANALYSIS_RANGE_MS)
                .unwrap()
                .span_ms(),
            MAX_ANALYSIS_RANGE_MS
        );
        assert_eq!(
            CostAnalysisTimeRange::try_new(0, MAX_ANALYSIS_RANGE_MS + 1),
            Err(TimeRangeError::RangeTooLarge)
        );
    }
}
