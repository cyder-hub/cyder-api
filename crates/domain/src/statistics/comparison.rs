//! A fixed prior period, one filter contract and one common trend budget.
//! Custom input keeps strict DST validation; only automatic calendar inference
//! resolves ambiguous/nonexistent local times and reports its adjustments.

pub(super) mod calendar;
mod coverage;

use chrono::{Duration, Offset, TimeZone};
use serde::Serialize;
use thiserror::Error;

use super::{
    MAX_STATISTICS_POINTS, StatisticsGranularity, StatisticsPreset, StatisticsRange,
    StatisticsTimeError, StatisticsTimezone,
    buckets::{StatisticsBucket, StatisticsPlanError, plan_display_buckets},
    operations::{OperationsError, OperationsSelection},
};
use calendar::*;
pub use coverage::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ComparisonAdjustments {
    pub ambiguous_offset_resolved: bool,
    pub nonexistent_time_shifted: bool,
    pub end_clamped_to_period: bool,
    pub length_differs: bool,
}
impl ComparisonAdjustments {
    pub(super) fn include(&mut self, other: Self) {
        self.ambiguous_offset_resolved |= other.ambiguous_offset_resolved;
        self.nonexistent_time_shifted |= other.nonexistent_time_shifted;
        self.end_clamped_to_period |= other.end_clamped_to_period;
        self.length_differs |= other.length_differs;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ComparisonPreviousUnavailable {
    BeforeEpoch,
    EmptyCalendarPeriod,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsComparisonPlan {
    pub current: StatisticsRange,
    pub previous: Option<StatisticsRange>,
    pub previous_unavailable: Option<ComparisonPreviousUnavailable>,
    /// Both reads and all rankings/drilldowns share this same selection.
    pub selection: OperationsSelection,
    pub granularity: StatisticsGranularity,
    pub current_buckets: Vec<StatisticsBucket>,
    pub previous_buckets: Vec<StatisticsBucket>,
    pub adjustments: ComparisonAdjustments,
}

#[derive(Debug, Error)]
pub enum ComparisonError {
    #[error(transparent)]
    Time(#[from] StatisticsTimeError),
    #[error(transparent)]
    Selection(#[from] OperationsError),
    #[error(transparent)]
    Buckets(#[from] StatisticsPlanError),
}

impl OperationsComparisonPlan {
    pub fn for_custom(
        current: StatisticsRange,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
        selection: OperationsSelection,
    ) -> Result<Self, ComparisonError> {
        let current = current.validate(snapshot_ms)?;
        let previous_start = current
            .start_ms
            .checked_sub(current.span_ms())
            .ok_or(StatisticsTimeError::InvalidBounds)?;
        Self::finish(
            current,
            previous_start,
            current.start_ms,
            timezone,
            snapshot_ms,
            selection,
            ComparisonAdjustments::default(),
        )
    }

    pub fn for_custom_local(
        timezone: StatisticsTimezone,
        start: &str,
        start_offset_seconds: Option<i32>,
        end: &str,
        end_offset_seconds: Option<i32>,
        snapshot_ms: i64,
        selection: OperationsSelection,
    ) -> Result<Self, ComparisonError> {
        let current = StatisticsRange::from_custom(
            timezone,
            start,
            start_offset_seconds,
            end,
            end_offset_seconds,
            snapshot_ms,
        )?;
        Self::for_custom(current, timezone, snapshot_ms, selection)
    }

    pub fn for_preset(
        preset: StatisticsPreset,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
        selection: OperationsSelection,
    ) -> Result<Self, ComparisonError> {
        let current = StatisticsRange::from_preset(preset, timezone, snapshot_ms)?;
        let tz = timezone.timezone();
        let start = tz
            .timestamp_millis_opt(current.start_ms)
            .single()
            .ok_or(StatisticsTimeError::InvalidBounds)?;
        let end = tz
            .timestamp_millis_opt(current.end_ms)
            .single()
            .ok_or(StatisticsTimeError::InvalidBounds)?;
        let start_offset = start.offset().fix().local_minus_utc();
        let end_offset = end.offset().fix().local_minus_utc();
        let mut adjustments = ComparisonAdjustments::default();
        let days = match preset {
            StatisticsPreset::Today | StatisticsPreset::Yesterday => Some(1),
            StatisticsPreset::ThisWeek | StatisticsPreset::LastSevenDays => Some(7),
            StatisticsPreset::LastThirtyDays => Some(30),
            StatisticsPreset::ThisMonth | StatisticsPreset::LastMonth => None,
        };
        let (previous_start, previous_end) = if let Some(days) = days {
            let start_local = start
                .naive_local()
                .checked_sub_signed(Duration::days(days))
                .ok_or(StatisticsTimeError::InvalidBounds)?;
            let end_local = end
                .naive_local()
                .checked_sub_signed(Duration::days(days))
                .ok_or(StatisticsTimeError::InvalidBounds)?;
            let (a, flags) = infer_local(timezone, start_local, start_offset)?;
            adjustments.include(flags);
            let (mut b, flags) = infer_local(timezone, end_local, end_offset)?;
            adjustments.include(flags);
            // Day/week calendars cannot spill into the current period after a
            // DST gap; rolling 7/30-day end already precedes the current start.
            if b > current.start_ms {
                b = current.start_ms;
                adjustments.end_clamped_to_period = true;
            }
            (a, b)
        } else {
            previous_month_bounds(timezone, start, end, &mut adjustments)?
        };
        Self::finish(
            current,
            previous_start,
            previous_end,
            timezone,
            snapshot_ms,
            selection,
            adjustments,
        )
    }

    fn finish(
        current: StatisticsRange,
        previous_start: i64,
        previous_end: i64,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
        selection: OperationsSelection,
        mut adjustments: ComparisonAdjustments,
    ) -> Result<Self, ComparisonError> {
        let selection = selection.validate()?;
        let (previous, previous_unavailable) = if previous_start < 0 || previous_end < 0 {
            (None, Some(ComparisonPreviousUnavailable::BeforeEpoch))
        } else if previous_start == previous_end {
            (
                None,
                Some(ComparisonPreviousUnavailable::EmptyCalendarPeriod),
            )
        } else {
            let previous = StatisticsRange::try_new(previous_start, previous_end, snapshot_ms)?;
            if previous.end_ms > current.start_ms {
                return Err(StatisticsTimeError::InvalidBounds.into());
            }
            (Some(previous), None)
        };
        adjustments.length_differs = previous.is_none_or(|p| p.span_ms() != current.span_ms());
        let desired = StatisticsGranularity::for_range(current);
        let options = [
            StatisticsGranularity::FiveMinute,
            StatisticsGranularity::Hour,
            StatisticsGranularity::Day,
            StatisticsGranularity::Month,
        ];
        let start_index = options.iter().position(|v| *v == desired).unwrap();
        for &granularity in &options[start_index..] {
            let current_buckets = match plan_display_buckets(current, timezone, granularity) {
                Ok(buckets) => buckets,
                Err(StatisticsPlanError::TooManyPoints) => continue,
                Err(e) => return Err(e.into()),
            };
            let previous_buckets = match previous
                .map(|p| plan_display_buckets(p, timezone, granularity))
                .transpose()
            {
                Ok(buckets) => buckets.unwrap_or_default(),
                Err(StatisticsPlanError::TooManyPoints) => continue,
                Err(e) => return Err(e.into()),
            };
            if current_buckets.len() + previous_buckets.len() > MAX_STATISTICS_POINTS {
                continue;
            }
            return Ok(Self {
                current,
                previous,
                previous_unavailable,
                selection,
                granularity,
                current_buckets,
                previous_buckets,
                adjustments,
            });
        }
        Err(StatisticsPlanError::TooManyPoints.into())
    }
}

#[cfg(test)]
mod tests;
