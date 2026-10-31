//! Fixed management windows; only the current period owns display buckets.
use super::{
    StatisticsGranularity, StatisticsRange, StatisticsTimeError, StatisticsTimezone,
    buckets::{StatisticsBucket, StatisticsPlanError, plan_display_buckets},
    comparison::{ComparisonAdjustments, ComparisonPreviousUnavailable},
};
use chrono::{Datelike, Duration, LocalResult, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AdminStatisticsPreset {
    LastHour,
    LastTwentyFourHours,
    Today,
    Yesterday,
    LastSevenDays,
    LastThirtyDays,
    ThisMonth,
    LastMonth,
    ThisYear,
    LastYear,
    #[serde(rename = "LAST_365_DAYS")]
    Last365Days,
}
impl AdminStatisticsPreset {
    pub const ALL: [Self; 11] = [
        Self::LastHour,
        Self::LastTwentyFourHours,
        Self::Today,
        Self::Yesterday,
        Self::LastSevenDays,
        Self::LastThirtyDays,
        Self::ThisMonth,
        Self::LastMonth,
        Self::ThisYear,
        Self::LastYear,
        Self::Last365Days,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum AdminStatisticsTimeSelection {
    Preset {
        preset: AdminStatisticsPreset,
    },
    Custom {
        start_local: String,
        start_offset_seconds: Option<i32>,
        end_local: String,
        end_offset_seconds: Option<i32>,
    },
}
impl Default for AdminStatisticsTimeSelection {
    fn default() -> Self {
        Self::Preset {
            preset: AdminStatisticsPreset::LastSevenDays,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdminStatisticsTimePlan {
    pub selection: AdminStatisticsTimeSelection,
    pub timezone: String,
    pub as_of_ms: i64,
    pub current: StatisticsRange,
    pub previous: Option<StatisticsRange>,
    pub previous_unavailable: Option<ComparisonPreviousUnavailable>,
    pub granularity: StatisticsGranularity,
    pub current_buckets: Vec<StatisticsBucket>,
    pub adjustments: ComparisonAdjustments,
}

#[derive(Debug, thiserror::Error)]
pub enum AdminStatisticsTimeError {
    #[error("management statistics anchor must be a non-future, non-negative whole second")]
    InvalidAnchor,
    #[error(transparent)]
    Time(#[from] StatisticsTimeError),
    #[error(transparent)]
    Buckets(#[from] StatisticsPlanError),
}

fn days_before(date: NaiveDate, days: i64) -> Result<NaiveDate, StatisticsTimeError> {
    date.checked_sub_signed(Duration::days(days))
        .ok_or(StatisticsTimeError::InvalidBounds)
}
fn year_first(date: NaiveDate, years_before: i32) -> Result<NaiveDate, StatisticsTimeError> {
    NaiveDate::from_ymd_opt(
        date.year()
            .checked_sub(years_before)
            .ok_or(StatisticsTimeError::InvalidBounds)?,
        1,
        1,
    )
    .ok_or(StatisticsTimeError::InvalidBounds)
}
fn month_first(date: NaiveDate) -> Result<NaiveDate, StatisticsTimeError> {
    date.with_day(1).ok_or(StatisticsTimeError::InvalidBounds)
}
fn month_before(date: NaiveDate) -> Result<NaiveDate, StatisticsTimeError> {
    month_first(date)?
        .pred_opt()
        .and_then(|d| d.with_day(1))
        .ok_or(StatisticsTimeError::InvalidBounds)
}
fn midnight(
    date: NaiveDate,
    timezone: StatisticsTimezone,
    flags: &mut ComparisonAdjustments,
) -> Result<i64, StatisticsTimeError> {
    let local = date
        .and_hms_opt(0, 0, 0)
        .ok_or(StatisticsTimeError::InvalidBounds)?;
    match timezone.timezone().from_local_datetime(&local) {
        LocalResult::Ambiguous(_, _) => flags.ambiguous_offset_resolved = true,
        LocalResult::None => flags.nonexistent_time_shifted = true,
        LocalResult::Single(_) => (),
    }
    timezone.midnight(date)
}
fn granularity(range: StatisticsRange) -> StatisticsGranularity {
    match range.span_ms() {
        span if span <= HOUR => StatisticsGranularity::Minute,
        span if span <= 2 * DAY => StatisticsGranularity::FiveMinute,
        span if span <= 14 * DAY => StatisticsGranularity::Hour,
        span if span <= 366 * DAY => StatisticsGranularity::Day,
        _ => StatisticsGranularity::Month,
    }
}
fn buckets(
    range: StatisticsRange,
    timezone: StatisticsTimezone,
) -> Result<(StatisticsGranularity, Vec<StatisticsBucket>), StatisticsPlanError> {
    let mut size = granularity(range);
    loop {
        match plan_display_buckets(range, timezone, size) {
            Ok(buckets) => return Ok((size, buckets)),
            Err(StatisticsPlanError::TooManyPoints) => {
                size = match size {
                    StatisticsGranularity::Minute => StatisticsGranularity::FiveMinute,
                    StatisticsGranularity::FiveMinute => StatisticsGranularity::Hour,
                    StatisticsGranularity::Hour => StatisticsGranularity::Day,
                    StatisticsGranularity::Day => StatisticsGranularity::Month,
                    StatisticsGranularity::Month => return Err(StatisticsPlanError::TooManyPoints),
                }
            }
            Err(error) => return Err(error),
        }
    }
}
impl AdminStatisticsTimePlan {
    pub fn resolve(
        selection: AdminStatisticsTimeSelection,
        timezone: StatisticsTimezone,
        now_ms: i64,
    ) -> Result<Self, AdminStatisticsTimeError> {
        if now_ms < 0 {
            return Err(AdminStatisticsTimeError::InvalidAnchor);
        }
        Self::at_anchor(selection, timezone, now_ms.div_euclid(1000) * 1000, now_ms)
    }
    pub fn at_anchor(
        selection: AdminStatisticsTimeSelection,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
        now_ms: i64,
    ) -> Result<Self, AdminStatisticsTimeError> {
        if as_of_ms < 0 || as_of_ms % 1000 != 0 || as_of_ms > now_ms {
            return Err(AdminStatisticsTimeError::InvalidAnchor);
        }
        let mut adjustments = ComparisonAdjustments::default();
        let (current, prior) = match &selection {
            AdminStatisticsTimeSelection::Custom {
                start_local,
                start_offset_seconds,
                end_local,
                end_offset_seconds,
            } => {
                for (value, field) in [
                    (start_local, super::TimeField::Start),
                    (end_local, super::TimeField::End),
                ] {
                    if value.len() != 19
                        || chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
                            .ok()
                            .is_none_or(|parsed| {
                                parsed.format("%Y-%m-%dT%H:%M:%S").to_string() != *value
                            })
                    {
                        return Err(StatisticsTimeError::InvalidLocalDateTime(field).into());
                    }
                }
                (
                    StatisticsRange::from_custom(
                        timezone,
                        start_local,
                        *start_offset_seconds,
                        end_local,
                        *end_offset_seconds,
                        as_of_ms,
                    )?,
                    None,
                )
            }
            AdminStatisticsTimeSelection::Preset { preset } => {
                use AdminStatisticsPreset::*;
                if matches!(preset, LastHour | LastTwentyFourHours) {
                    let span = if *preset == LastHour { HOUR } else { DAY };
                    let current = StatisticsRange::try_new(
                        as_of_ms
                            .checked_sub(span)
                            .ok_or(StatisticsTimeError::InvalidBounds)?,
                        as_of_ms,
                        as_of_ms,
                    )?;
                    (
                        current,
                        Some((
                            current
                                .start_ms
                                .checked_sub(span)
                                .ok_or(StatisticsTimeError::InvalidBounds)?,
                            current.start_ms,
                        )),
                    )
                } else {
                    let today = timezone
                        .timezone()
                        .timestamp_millis_opt(as_of_ms)
                        .single()
                        .ok_or(StatisticsTimeError::InvalidBounds)?
                        .date_naive();
                    let (start, end, previous_start) = match preset {
                        Today => (today, None, days_before(today, 1)?),
                        Yesterday => {
                            let start = days_before(today, 1)?;
                            (start, Some(today), days_before(start, 1)?)
                        }
                        LastSevenDays => {
                            let start = days_before(today, 6)?;
                            (start, None, days_before(start, 7)?)
                        }
                        LastThirtyDays => {
                            let start = days_before(today, 29)?;
                            (start, None, days_before(start, 30)?)
                        }
                        ThisMonth => {
                            let start = month_first(today)?;
                            (start, None, month_before(start)?)
                        }
                        LastMonth => {
                            let end = month_first(today)?;
                            let start = month_before(end)?;
                            (start, Some(end), month_before(start)?)
                        }
                        ThisYear => {
                            let start = year_first(today, 0)?;
                            (start, None, year_first(start, 1)?)
                        }
                        LastYear => {
                            let end = year_first(today, 0)?;
                            let start = year_first(today, 1)?;
                            (start, Some(end), year_first(start, 1)?)
                        }
                        Last365Days => {
                            let start = days_before(today, 364)?;
                            (start, None, days_before(start, 365)?)
                        }
                        _ => unreachable!(),
                    };
                    // Keep nominal dates until both boundaries are resolved; skipped dates
                    // must not move the beginning of the complete prior calendar window.
                    let start_ms = midnight(start, timezone, &mut adjustments)?;
                    let end_ms = if let Some(end) = end {
                        midnight(end, timezone, &mut adjustments)?
                    } else {
                        as_of_ms
                    };
                    let previous_ms = midnight(previous_start, timezone, &mut adjustments)?;
                    (
                        StatisticsRange { start_ms, end_ms },
                        Some((previous_ms, start_ms)),
                    )
                }
            }
        };
        if current.start_ms != current.end_ms {
            current.validate(as_of_ms)?;
        } else if current.start_ms < 0 || current.end_ms > as_of_ms {
            return Err(StatisticsTimeError::InvalidBounds.into());
        }
        let (previous, previous_unavailable) = match prior {
            None => (None, None),
            Some((a, b)) if a < 0 || b < 0 => {
                (None, Some(ComparisonPreviousUnavailable::BeforeEpoch))
            }
            Some((a, b)) if a >= b => (
                None,
                Some(ComparisonPreviousUnavailable::EmptyCalendarPeriod),
            ),
            Some((a, b)) => (Some(StatisticsRange::try_new(a, b, as_of_ms)?), None),
        };
        adjustments.length_differs = previous.is_some_and(|p| p.span_ms() != current.span_ms());
        let (granularity, current_buckets) = buckets(current, timezone)?;
        Ok(Self {
            selection,
            timezone: timezone.name().into(),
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

#[cfg(test)]
mod tests;
