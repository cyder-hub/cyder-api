//! Personal date selection and fixed-anchor plans. No facts or operator scopes
//! enter this contract; context metadata retains its separate preset contract.

use chrono::{Datelike, Duration, LocalResult, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    StatisticsGranularity, StatisticsPreset, StatisticsRange, StatisticsTimeError,
    StatisticsTimezone,
    buckets::{StatisticsBucket, StatisticsPlanError, plan_display_buckets},
    comparison::{ComparisonAdjustments, ComparisonPreviousUnavailable},
};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
pub const MAX_SELF_STATISTICS_DATES: i64 = 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelfStatisticsTimePreset {
    LastHour,
    LastTwentyFourHours,
    Today,
    Yesterday,
    LastSevenDays,
    LastThirtyDays,
    ThisMonth,
    LastMonth,
}

impl SelfStatisticsTimePreset {
    pub const ALL: [Self; 8] = [
        Self::LastHour,
        Self::LastTwentyFourHours,
        Self::Today,
        Self::Yesterday,
        Self::LastSevenDays,
        Self::LastThirtyDays,
        Self::ThisMonth,
        Self::LastMonth,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum SelfStatisticsTimeSelection {
    Preset {
        preset: SelfStatisticsTimePreset,
    },
    Custom {
        start_date: String,
        end_date: String,
    },
}

impl Default for SelfStatisticsTimeSelection {
    fn default() -> Self {
        Self::Preset {
            preset: SelfStatisticsTimePreset::LastSevenDays,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SelfStatisticsTimePlan {
    pub selection: SelfStatisticsTimeSelection,
    pub timezone: String,
    pub as_of_ms: i64,
    pub current: StatisticsRange,
    pub previous: Option<StatisticsRange>,
    pub previous_unavailable: Option<ComparisonPreviousUnavailable>,
    pub granularity: StatisticsGranularity,
    pub current_buckets: Vec<StatisticsBucket>,
    pub adjustments: ComparisonAdjustments,
}

#[derive(Debug, PartialEq, Eq, Error)]
pub enum SelfStatisticsTimeError {
    #[error("personal statistics anchor must be a non-future, non-negative whole second")]
    InvalidAnchor,
    #[error(
        "personal statistics dates must be valid YYYY-MM-DD dates in order, no later than today"
    )]
    InvalidDates,
    #[error("personal statistics supports at most 31 calendar dates")]
    TooManyDates,
    #[error("personal statistics range exceeds 32 absolute days")]
    RangeTooLarge,
    #[error(transparent)]
    Time(#[from] StatisticsTimeError),
    #[error(transparent)]
    Buckets(#[from] StatisticsPlanError),
}

impl SelfStatisticsTimePlan {
    pub fn resolve(
        selection: SelfStatisticsTimeSelection,
        timezone: StatisticsTimezone,
        now_ms: i64,
    ) -> Result<Self, SelfStatisticsTimeError> {
        if now_ms < 0 {
            return Err(SelfStatisticsTimeError::InvalidAnchor);
        }
        Self::at_anchor(
            selection,
            timezone,
            now_ms.div_euclid(1_000) * 1_000,
            now_ms,
        )
    }

    pub fn at_anchor(
        selection: SelfStatisticsTimeSelection,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
        now_ms: i64,
    ) -> Result<Self, SelfStatisticsTimeError> {
        if as_of_ms < 0 || as_of_ms % 1_000 != 0 || as_of_ms > now_ms {
            return Err(SelfStatisticsTimeError::InvalidAnchor);
        }
        let mut adjustments = ComparisonAdjustments::default();
        let (current, previous_start, previous_end) = match &selection {
            SelfStatisticsTimeSelection::Preset { preset } => {
                use SelfStatisticsTimePreset::*;
                let rolling_ms = match preset {
                    LastHour => Some(HOUR_MS),
                    LastTwentyFourHours => Some(DAY_MS),
                    _ => None,
                };
                if let Some(span) = rolling_ms {
                    let current = StatisticsRange::try_new(as_of_ms - span, as_of_ms, as_of_ms)?;
                    (current, current.start_ms - span, current.start_ms)
                } else {
                    let preset = match preset {
                        Today => StatisticsPreset::Today,
                        Yesterday => StatisticsPreset::Yesterday,
                        LastSevenDays => StatisticsPreset::LastSevenDays,
                        LastThirtyDays => StatisticsPreset::LastThirtyDays,
                        ThisMonth => StatisticsPreset::ThisMonth,
                        LastMonth => StatisticsPreset::LastMonth,
                        _ => unreachable!(),
                    };
                    let current = StatisticsRange::preset_bounds(preset, timezone, as_of_ms)?;
                    let days = match preset {
                        StatisticsPreset::Today | StatisticsPreset::Yesterday => Some(1),
                        StatisticsPreset::LastSevenDays => Some(7),
                        StatisticsPreset::LastThirtyDays => Some(30),
                        _ => None,
                    };
                    let (a, b) =
                        previous_calendar_period(current, timezone, days, &mut adjustments)?;
                    (current, a, b)
                }
            }
            SelfStatisticsTimeSelection::Custom {
                start_date,
                end_date,
            } => {
                let start = parse_date(start_date)?;
                let end = parse_date(end_date)?;
                let today = timezone
                    .timezone()
                    .timestamp_millis_opt(as_of_ms)
                    .single()
                    .ok_or(StatisticsTimeError::InvalidBounds)?
                    .date_naive();
                if start > end || end > today {
                    return Err(SelfStatisticsTimeError::InvalidDates);
                }
                let days = (end - start).num_days() + 1;
                if days > MAX_SELF_STATISTICS_DATES {
                    return Err(SelfStatisticsTimeError::TooManyDates);
                }
                let current = StatisticsRange {
                    start_ms: timezone.midnight(start)?,
                    end_ms: timezone
                        .midnight(end.succ_opt().ok_or(StatisticsTimeError::InvalidBounds)?)?
                        .min(as_of_ms),
                };
                let (a, b) =
                    previous_calendar_period(current, timezone, Some(days), &mut adjustments)?;
                (current, a, b)
            }
        };
        validate_range(current, as_of_ms)?;
        let (previous, previous_unavailable) = if previous_start < 0 || previous_end < 0 {
            (None, Some(ComparisonPreviousUnavailable::BeforeEpoch))
        } else if previous_end <= previous_start {
            (
                None,
                Some(ComparisonPreviousUnavailable::EmptyCalendarPeriod),
            )
        } else {
            let range = StatisticsRange {
                start_ms: previous_start,
                end_ms: previous_end,
            };
            validate_range(range, as_of_ms)?;
            if range.end_ms > current.start_ms {
                return Err(StatisticsTimeError::InvalidBounds.into());
            }
            (Some(range), None)
        };
        adjustments.length_differs = previous.is_none_or(|p| p.span_ms() != current.span_ms());
        let granularity = personal_granularity(current);
        let current_buckets = plan_display_buckets(current, timezone, granularity)?;
        Ok(Self {
            selection,
            timezone: timezone.name().to_owned(),
            as_of_ms,
            current,
            previous,
            previous_unavailable,
            granularity,
            current_buckets,
            adjustments,
        })
    }
}

fn parse_date(value: &str) -> Result<NaiveDate, SelfStatisticsTimeError> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| SelfStatisticsTimeError::InvalidDates)?;
    if value.len() != 10 || date.format("%Y-%m-%d").to_string() != value {
        return Err(SelfStatisticsTimeError::InvalidDates);
    }
    Ok(date)
}

fn validate_range(range: StatisticsRange, as_of_ms: i64) -> Result<(), SelfStatisticsTimeError> {
    if range.start_ms == range.end_ms && range.start_ms >= 0 && range.end_ms <= as_of_ms {
        return Ok(());
    }
    range.validate(as_of_ms)?;
    if range.span_ms() > 32 * DAY_MS {
        return Err(SelfStatisticsTimeError::RangeTooLarge);
    }
    Ok(())
}

fn personal_granularity(range: StatisticsRange) -> StatisticsGranularity {
    match range.span_ms() {
        span if span <= HOUR_MS => StatisticsGranularity::Minute,
        span if span <= 2 * DAY_MS => StatisticsGranularity::FiveMinute,
        span if span <= 14 * DAY_MS => StatisticsGranularity::Hour,
        _ => StatisticsGranularity::Day,
    }
}

fn previous_calendar_period(
    current: StatisticsRange,
    timezone: StatisticsTimezone,
    days: Option<i64>,
    adjustments: &mut ComparisonAdjustments,
) -> Result<(i64, i64), StatisticsTimeError> {
    let tz = timezone.timezone();
    let start_date = tz
        .timestamp_millis_opt(current.start_ms)
        .single()
        .ok_or(StatisticsTimeError::InvalidBounds)?
        .date_naive();
    let previous_date = match days {
        Some(days) => start_date.checked_sub_signed(Duration::days(days)),
        None => start_date.pred_opt().and_then(|date| date.with_day(1)),
    }
    .ok_or(StatisticsTimeError::InvalidBounds)?;
    let local = previous_date
        .and_hms_opt(0, 0, 0)
        .ok_or(StatisticsTimeError::InvalidBounds)?;
    match tz.from_local_datetime(&local) {
        LocalResult::Ambiguous(_, _) => adjustments.ambiguous_offset_resolved = true,
        LocalResult::None => adjustments.nonexistent_time_shifted = true,
        LocalResult::Single(_) => {}
    };
    // Complete prior calendar dates, independently of the current cutoff time.
    Ok((timezone.midnight(previous_date)?, current.start_ms))
}

#[cfg(test)]
mod tests;
