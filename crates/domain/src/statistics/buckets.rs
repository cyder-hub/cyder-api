//! Display bucket boundaries for the shared statistics contract. Persistent
//! minute/day rollups remain UTC; these buckets are an application-timezone
//! presentation layer over exact half-open query bounds.

use super::{MAX_STATISTICS_POINTS, StatisticsGranularity, StatisticsRange, StatisticsTimezone};
use chrono::{Datelike, Duration, LocalResult, NaiveDate, Offset, TimeZone, Timelike};
use serde::Serialize;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StatisticsBucket {
    pub start_ms: i64,
    pub end_ms: i64,
    pub local_start: String,
    pub utc_offset_seconds: i32,
    pub partial_start: bool,
    pub partial_end: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum StatisticsPlanError {
    #[error("statistics bucket boundary is invalid")]
    InvalidBoundary,
    #[error("statistics series exceeds 1,000 points")]
    TooManyPoints,
}

pub fn plan_display_buckets(
    range: StatisticsRange,
    timezone: StatisticsTimezone,
    granularity: StatisticsGranularity,
) -> Result<Vec<StatisticsBucket>, StatisticsPlanError> {
    if range.start_ms == range.end_ms && range.start_ms >= 0 {
        return Ok(Vec::new());
    }
    let tz = timezone.timezone();
    let first = tz
        .timestamp_millis_opt(range.start_ms)
        .single()
        .ok_or(StatisticsPlanError::InvalidBoundary)?;
    let mut boundaries = Vec::new();
    match granularity {
        StatisticsGranularity::Minute
        | StatisticsGranularity::FiveMinute
        | StatisticsGranularity::Hour => {
            let step = match granularity {
                StatisticsGranularity::Minute => 60_000,
                StatisticsGranularity::FiveMinute => 300_000,
                _ => 3_600_000,
            };
            let local = first.naive_local();
            let minute = match granularity {
                StatisticsGranularity::Minute => local.minute(),
                StatisticsGranularity::FiveMinute => local.minute() / 5 * 5,
                _ => 0,
            };
            let floor = local
                .with_minute(minute)
                .and_then(|value| value.with_second(0))
                .and_then(|value| value.with_nanosecond(0))
                .ok_or(StatisticsPlanError::InvalidBoundary)?;
            let anchor = match tz.from_local_datetime(&floor) {
                LocalResult::Single(value) => value.timestamp_millis(),
                LocalResult::Ambiguous(first, second) => {
                    [first.timestamp_millis(), second.timestamp_millis()]
                        .into_iter()
                        .filter(|candidate| *candidate <= range.start_ms)
                        .max()
                        .ok_or(StatisticsPlanError::InvalidBoundary)?
                }
                LocalResult::None => {
                    // A partial-hour gap (Lord Howe) can make the local floor
                    // nonexistent although the requested start is valid. Find
                    // its first valid millisecond, bounded by the actual start.
                    let mut lower = floor.and_utc().timestamp_millis();
                    let mut upper = local.and_utc().timestamp_millis();
                    while lower < upper {
                        let middle = lower + (upper - lower) / 2;
                        let candidate = chrono::DateTime::from_timestamp_millis(middle)
                            .ok_or(StatisticsPlanError::InvalidBoundary)?
                            .naive_utc();
                        if matches!(tz.from_local_datetime(&candidate), LocalResult::None) {
                            lower = middle + 1;
                        } else {
                            upper = middle;
                        }
                    }
                    let boundary = chrono::DateTime::from_timestamp_millis(lower)
                        .ok_or(StatisticsPlanError::InvalidBoundary)?
                        .naive_utc();
                    match tz.from_local_datetime(&boundary) {
                        LocalResult::Single(value) => value.timestamp_millis(),
                        LocalResult::Ambiguous(a, b) => {
                            [a.timestamp_millis(), b.timestamp_millis()]
                                .into_iter()
                                .filter(|candidate| *candidate <= range.start_ms)
                                .max()
                                .ok_or(StatisticsPlanError::InvalidBoundary)?
                        }
                        LocalResult::None => return Err(StatisticsPlanError::InvalidBoundary),
                    }
                }
            };
            boundaries.push(anchor);
            while *boundaries.last().unwrap() < range.end_ms {
                if boundaries.len() > MAX_STATISTICS_POINTS {
                    return Err(StatisticsPlanError::TooManyPoints);
                }
                boundaries.push(
                    boundaries
                        .last()
                        .unwrap()
                        .checked_add(step)
                        .ok_or(StatisticsPlanError::InvalidBoundary)?,
                );
            }
        }
        StatisticsGranularity::Day | StatisticsGranularity::Month => {
            let monthly = granularity == StatisticsGranularity::Month;
            let mut date = if monthly {
                NaiveDate::from_ymd_opt(first.year(), first.month(), 1)
                    .ok_or(StatisticsPlanError::InvalidBoundary)?
            } else {
                first.date_naive()
            };
            loop {
                let boundary = calendar_midnight(tz, date)?;
                boundaries.push(boundary);
                if boundary >= range.end_ms {
                    break;
                }
                if boundaries.len() > MAX_STATISTICS_POINTS {
                    return Err(StatisticsPlanError::TooManyPoints);
                }
                date = if monthly {
                    if date.month() == 12 {
                        NaiveDate::from_ymd_opt(date.year() + 1, 1, 1)
                    } else {
                        NaiveDate::from_ymd_opt(date.year(), date.month() + 1, 1)
                    }
                } else {
                    date.succ_opt()
                }
                .ok_or(StatisticsPlanError::InvalidBoundary)?;
            }
        }
    }
    let mut result = Vec::with_capacity(boundaries.len().saturating_sub(1));
    for pair in boundaries.windows(2) {
        let start_ms = pair[0].max(range.start_ms);
        let end_ms = pair[1].min(range.end_ms);
        if end_ms <= start_ms {
            continue;
        }
        if result.len() == MAX_STATISTICS_POINTS {
            return Err(StatisticsPlanError::TooManyPoints);
        }
        let local = tz
            .timestamp_millis_opt(start_ms)
            .single()
            .ok_or(StatisticsPlanError::InvalidBoundary)?;
        result.push(StatisticsBucket {
            start_ms,
            end_ms,
            local_start: local.to_rfc3339(),
            utc_offset_seconds: local.offset().fix().local_minus_utc(),
            partial_start: start_ms != pair[0],
            partial_end: end_ms != pair[1],
        });
    }
    if result
        .first()
        .is_none_or(|bucket| bucket.start_ms != range.start_ms)
        || result
            .last()
            .is_none_or(|bucket| bucket.end_ms != range.end_ms)
        || result
            .windows(2)
            .any(|pair| pair[0].end_ms != pair[1].start_ms)
    {
        return Err(StatisticsPlanError::InvalidBoundary);
    }
    Ok(result)
}

fn calendar_midnight(tz: chrono_tz::Tz, date: NaiveDate) -> Result<i64, StatisticsPlanError> {
    let mut local = date
        .and_hms_opt(0, 0, 0)
        .ok_or(StatisticsPlanError::InvalidBoundary)?;
    for _ in 0..=1_440 {
        match tz.from_local_datetime(&local) {
            LocalResult::Single(value) => return Ok(value.timestamp_millis()),
            LocalResult::Ambiguous(first, second) => {
                return Ok(first.timestamp_millis().min(second.timestamp_millis()));
            }
            LocalResult::None => {
                local = local
                    .checked_add_signed(Duration::minutes(1))
                    .ok_or(StatisticsPlanError::InvalidBoundary)?
            }
        }
    }
    Err(StatisticsPlanError::InvalidBoundary)
}
