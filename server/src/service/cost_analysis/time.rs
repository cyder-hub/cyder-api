use std::str::FromStr;

use chrono::{
    Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{CostAnalysisError, MAX_ANALYSIS_RANGE_MS, MAX_BUCKETS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisInterval {
    Auto,
    Minute,
    Hour,
    Day,
    Month,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisBucketGranularity {
    Minute,
    Hour,
    Day,
    Month,
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisBucket {
    pub bucket_start_ms: i64,
    pub bucket_end_ms: i64,
    pub local_start: String,
    pub local_end: String,
    pub utc_offset_seconds: i32,
    pub partial_start: bool,
    pub partial_end: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TimeRangeError {
    #[error("analysis time range must be a non-empty non-negative [start_time, end_time) interval")]
    InvalidBounds,
    #[error("analysis time range exceeds 1,827 days")]
    RangeTooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostAnalysisTimezone(Tz);

impl CostAnalysisTimezone {
    pub fn parse(value: &str) -> Result<Self, CostAnalysisTimezoneError> {
        if value.is_empty() || value.trim() != value || (value != "UTC" && !value.contains('/')) {
            return Err(CostAnalysisTimezoneError);
        }
        Tz::from_str(value)
            .map(Self)
            .map_err(|_| CostAnalysisTimezoneError)
    }

    pub fn from_server_config(value: Option<&str>) -> Result<Self, CostAnalysisTimezoneError> {
        value.map_or(Ok(Self(chrono_tz::UTC)), Self::parse)
    }

    pub const fn timezone(self) -> Tz {
        self.0
    }

    pub fn name(self) -> &'static str {
        self.0.name()
    }

    pub fn resolve_local_datetime(self, local: NaiveDateTime) -> LocalDateTimeResolution {
        match self.0.from_local_datetime(&local) {
            LocalResult::Single(value) => LocalDateTimeResolution::Single {
                timestamp_ms: value.timestamp_millis(),
            },
            LocalResult::Ambiguous(earliest, latest) => LocalDateTimeResolution::Ambiguous {
                earliest_timestamp_ms: earliest.timestamp_millis(),
                latest_timestamp_ms: latest.timestamp_millis(),
            },
            LocalResult::None => LocalDateTimeResolution::Nonexistent,
        }
    }
}

pub fn resolve_effective_timezone(
    client_timezone: Option<&str>,
    server_timezone: CostAnalysisTimezone,
) -> Result<CostAnalysisTimezone, CostAnalysisTimezoneError> {
    client_timezone.map_or(Ok(server_timezone), CostAnalysisTimezone::parse)
}

pub(crate) fn plan_cost_analysis_buckets(
    range: CostAnalysisTimeRange,
    timezone: CostAnalysisTimezone,
    interval: CostAnalysisInterval,
) -> Result<(CostAnalysisBucketGranularity, Vec<CostAnalysisBucket>), CostAnalysisError> {
    let granularity = match interval {
        CostAnalysisInterval::Auto if range.span_ms() <= 6 * 60 * 60 * 1_000 => {
            CostAnalysisBucketGranularity::Minute
        }
        CostAnalysisInterval::Auto if range.span_ms() <= 14 * 24 * 60 * 60 * 1_000 => {
            CostAnalysisBucketGranularity::Hour
        }
        CostAnalysisInterval::Auto if range.span_ms() <= 366 * 24 * 60 * 60 * 1_000 => {
            CostAnalysisBucketGranularity::Day
        }
        CostAnalysisInterval::Auto => CostAnalysisBucketGranularity::Month,
        CostAnalysisInterval::Minute => CostAnalysisBucketGranularity::Minute,
        CostAnalysisInterval::Hour => CostAnalysisBucketGranularity::Hour,
        CostAnalysisInterval::Day => CostAnalysisBucketGranularity::Day,
        CostAnalysisInterval::Month => CostAnalysisBucketGranularity::Month,
    };
    let timezone = timezone.timezone();
    let first = timezone
        .timestamp_millis_opt(range.start_time)
        .single()
        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
    let mut boundaries = match granularity {
        CostAnalysisBucketGranularity::Minute | CostAnalysisBucketGranularity::Hour => {
            let local = first.naive_local();
            let floor = if granularity == CostAnalysisBucketGranularity::Minute {
                local
                    .with_second(0)
                    .and_then(|value| value.with_nanosecond(0))
            } else {
                local
                    .with_minute(0)
                    .and_then(|value| value.with_second(0))
                    .and_then(|value| value.with_nanosecond(0))
            }
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
            let anchor = resolve_boundary_at_or_before(timezone, floor, range.start_time)?;
            let step_ms = if granularity == CostAnalysisBucketGranularity::Minute {
                60_000
            } else {
                3_600_000
            };
            fixed_boundaries(anchor, range.end_time, step_ms)?
        }
        CostAnalysisBucketGranularity::Day => {
            calendar_boundaries(timezone, first.date_naive(), range.end_time, false)?
        }
        CostAnalysisBucketGranularity::Month => {
            let month = NaiveDate::from_ymd_opt(first.year(), first.month(), 1)
                .ok_or(CostAnalysisError::ProjectionIntegrity)?;
            calendar_boundaries(timezone, month, range.end_time, true)?
        }
    };
    while boundaries
        .first()
        .is_some_and(|boundary| *boundary > range.start_time)
    {
        return Err(CostAnalysisError::ProjectionIntegrity);
    }
    if boundaries
        .last()
        .is_none_or(|boundary| *boundary < range.end_time)
    {
        return Err(CostAnalysisError::ProjectionIntegrity);
    }
    let mut buckets = Vec::new();
    for pair in boundaries.windows(2) {
        let bucket_start_ms = pair[0].max(range.start_time);
        let bucket_end_ms = pair[1].min(range.end_time);
        if bucket_end_ms <= bucket_start_ms {
            continue;
        }
        if buckets.len() == MAX_BUCKETS {
            return Err(CostAnalysisError::QueryScopeTooLarge);
        }
        let local_start = timezone
            .timestamp_millis_opt(bucket_start_ms)
            .single()
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        let local_end = timezone
            .timestamp_millis_opt(bucket_end_ms)
            .single()
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        buckets.push(CostAnalysisBucket {
            bucket_start_ms,
            bucket_end_ms,
            local_start: local_start.to_rfc3339(),
            local_end: local_end.to_rfc3339(),
            utc_offset_seconds: local_start.offset().fix().local_minus_utc(),
            partial_start: bucket_start_ms != pair[0],
            partial_end: bucket_end_ms != pair[1],
        });
        if pair[1] >= range.end_time {
            break;
        }
    }
    boundaries.clear();
    Ok((granularity, buckets))
}

fn resolve_boundary_at_or_before(
    timezone: Tz,
    local: NaiveDateTime,
    timestamp_ms: i64,
) -> Result<i64, CostAnalysisError> {
    match timezone.from_local_datetime(&local) {
        LocalResult::Single(value) => Ok(value.timestamp_millis()),
        LocalResult::Ambiguous(first, second) => {
            [first.timestamp_millis(), second.timestamp_millis()]
                .into_iter()
                .filter(|candidate| *candidate <= timestamp_ms)
                .max()
                .or_else(|| Some(first.timestamp_millis().min(second.timestamp_millis())))
                .ok_or(CostAnalysisError::ProjectionIntegrity)
        }
        LocalResult::None => Err(CostAnalysisError::ProjectionIntegrity),
    }
}

fn fixed_boundaries(
    anchor: i64,
    end_time: i64,
    step_ms: i64,
) -> Result<Vec<i64>, CostAnalysisError> {
    let mut boundaries = vec![anchor];
    while *boundaries.last().unwrap_or(&anchor) < end_time {
        let next = boundaries
            .last()
            .copied()
            .and_then(|value| value.checked_add(step_ms))
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        boundaries.push(next);
        if boundaries.len() > MAX_BUCKETS + 1 {
            return Err(CostAnalysisError::QueryScopeTooLarge);
        }
    }
    Ok(boundaries)
}

fn calendar_boundaries(
    timezone: Tz,
    mut date: NaiveDate,
    end_time: i64,
    monthly: bool,
) -> Result<Vec<i64>, CostAnalysisError> {
    let mut boundaries = Vec::new();
    loop {
        let local = date
            .and_hms_opt(0, 0, 0)
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        let boundary = match timezone.from_local_datetime(&local) {
            LocalResult::Single(value) => value.timestamp_millis(),
            LocalResult::Ambiguous(first, second) => {
                first.timestamp_millis().min(second.timestamp_millis())
            }
            LocalResult::None => {
                let mut candidate = local;
                loop {
                    candidate = candidate
                        .checked_add_signed(Duration::minutes(1))
                        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
                    match timezone.from_local_datetime(&candidate) {
                        LocalResult::Single(value) => break value.timestamp_millis(),
                        LocalResult::Ambiguous(first, second) => {
                            break first.timestamp_millis().min(second.timestamp_millis());
                        }
                        LocalResult::None => {}
                    }
                }
            }
        };
        boundaries.push(boundary);
        if boundary >= end_time {
            break;
        }
        if boundaries.len() > MAX_BUCKETS + 1 {
            return Err(CostAnalysisError::QueryScopeTooLarge);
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
        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
    }
    Ok(boundaries)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalDateTimeResolution {
    Single {
        timestamp_ms: i64,
    },
    Ambiguous {
        earliest_timestamp_ms: i64,
        latest_timestamp_ms: i64,
    },
    Nonexistent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("timezone must be a valid IANA timezone name")]
pub struct CostAnalysisTimezoneError;

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn time_range_is_half_open_and_bounded_to_1827_days() {
        assert_eq!(
            CostAnalysisTimeRange::try_new(10, 10),
            Err(TimeRangeError::InvalidBounds)
        );
        assert_eq!(
            CostAnalysisTimeRange::try_new(-1, 10),
            Err(TimeRangeError::InvalidBounds)
        );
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

    #[test]
    fn interval_is_a_closed_wire_enum() {
        assert_eq!(
            serde_json::from_str::<CostAnalysisInterval>(r#""HOUR""#).unwrap(),
            CostAnalysisInterval::Hour
        );
        assert!(serde_json::from_str::<CostAnalysisInterval>(r#""WEEK""#).is_err());
    }

    #[test]
    fn effective_timezone_uses_client_then_server_then_utc() {
        let utc = CostAnalysisTimezone::from_server_config(None).unwrap();
        assert_eq!(utc.name(), "UTC");

        let shanghai = CostAnalysisTimezone::from_server_config(Some("Asia/Shanghai")).unwrap();
        assert_eq!(shanghai.name(), "Asia/Shanghai");
        assert_eq!(
            resolve_effective_timezone(None, shanghai).unwrap(),
            shanghai
        );
        assert_eq!(
            resolve_effective_timezone(Some("America/New_York"), shanghai)
                .unwrap()
                .name(),
            "America/New_York"
        );
    }

    #[test]
    fn timezone_rejects_offsets_abbreviations_whitespace_and_unknown_names() {
        for value in ["", " UTC", "UTC ", "+08:00", "EST", "Not/AZone"] {
            assert_eq!(
                CostAnalysisTimezone::parse(value),
                Err(CostAnalysisTimezoneError),
                "{value:?}"
            );
        }
        assert_eq!(
            resolve_effective_timezone(
                Some(""),
                CostAnalysisTimezone::from_server_config(None).unwrap()
            ),
            Err(CostAnalysisTimezoneError)
        );
    }

    #[test]
    fn new_york_spring_gap_and_fall_fold_remain_explicit() {
        let timezone = CostAnalysisTimezone::parse("America/New_York").unwrap();
        let spring_gap = NaiveDate::from_ymd_opt(2026, 3, 8)
            .unwrap()
            .and_hms_opt(2, 30, 0)
            .unwrap();
        assert_eq!(
            timezone.resolve_local_datetime(spring_gap),
            LocalDateTimeResolution::Nonexistent
        );

        let fall_fold = NaiveDate::from_ymd_opt(2026, 11, 1)
            .unwrap()
            .and_hms_opt(1, 30, 0)
            .unwrap();
        let LocalDateTimeResolution::Ambiguous {
            earliest_timestamp_ms,
            latest_timestamp_ms,
        } = timezone.resolve_local_datetime(fall_fold)
        else {
            panic!("fall-fold local time must resolve to two UTC instants");
        };
        assert_eq!(latest_timestamp_ms - earliest_timestamp_ms, 3_600_000);
    }

    #[test]
    fn bucket_planner_resolves_auto_limits_partial_edges_and_new_york_dst() {
        let timezone = CostAnalysisTimezone::parse("America/New_York").unwrap();
        let spring = CostAnalysisTimeRange::try_new(
            chrono::DateTime::parse_from_rfc3339("2026-03-08T00:30:00-05:00")
                .unwrap()
                .timestamp_millis(),
            chrono::DateTime::parse_from_rfc3339("2026-03-08T04:30:00-04:00")
                .unwrap()
                .timestamp_millis(),
        )
        .unwrap();
        let (granularity, buckets) =
            plan_cost_analysis_buckets(spring, timezone, CostAnalysisInterval::Hour).unwrap();
        assert_eq!(granularity, CostAnalysisBucketGranularity::Hour);
        assert_eq!(buckets.len(), 4);
        assert!(
            buckets
                .iter()
                .all(|bucket| !bucket.local_start.contains("T02:"))
        );
        assert!(buckets.first().unwrap().partial_start);
        assert!(buckets.last().unwrap().partial_end);

        let fall = CostAnalysisTimeRange::try_new(
            chrono::DateTime::parse_from_rfc3339("2026-11-01T00:00:00-04:00")
                .unwrap()
                .timestamp_millis(),
            chrono::DateTime::parse_from_rfc3339("2026-11-01T03:00:00-05:00")
                .unwrap()
                .timestamp_millis(),
        )
        .unwrap();
        let (_, buckets) =
            plan_cost_analysis_buckets(fall, timezone, CostAnalysisInterval::Hour).unwrap();
        let repeated = buckets
            .iter()
            .filter(|bucket| bucket.local_start.contains("T01:00:00"))
            .collect::<Vec<_>>();
        assert_eq!(repeated.len(), 2);
        assert_ne!(repeated[0].bucket_start_ms, repeated[1].bucket_start_ms);
        assert_ne!(
            repeated[0].utc_offset_seconds,
            repeated[1].utc_offset_seconds
        );

        let oversized = CostAnalysisTimeRange::try_new(0, 1_001 * 60_000).unwrap();
        assert_eq!(
            plan_cost_analysis_buckets(
                oversized,
                CostAnalysisTimezone::parse("UTC").unwrap(),
                CostAnalysisInterval::Minute,
            ),
            Err(CostAnalysisError::QueryScopeTooLarge)
        );

        let utc = CostAnalysisTimezone::parse("UTC").unwrap();
        for (span, expected) in [
            (6 * 60 * 60 * 1_000, CostAnalysisBucketGranularity::Minute),
            (6 * 60 * 60 * 1_000 + 1, CostAnalysisBucketGranularity::Hour),
            (
                14 * 24 * 60 * 60 * 1_000 + 1,
                CostAnalysisBucketGranularity::Day,
            ),
            (
                366 * 24 * 60 * 60 * 1_000 + 1,
                CostAnalysisBucketGranularity::Month,
            ),
        ] {
            let range = CostAnalysisTimeRange::try_new(1_700_000_000_000, 1_700_000_000_000 + span)
                .unwrap();
            assert_eq!(
                plan_cost_analysis_buckets(range, utc, CostAnalysisInterval::Auto)
                    .unwrap()
                    .0,
                expected
            );
        }
        let shanghai = CostAnalysisTimezone::parse("Asia/Shanghai").unwrap();
        let day = CostAnalysisTimeRange::try_new(
            chrono::DateTime::parse_from_rfc3339("2026-08-25T06:00:00+08:00")
                .unwrap()
                .timestamp_millis(),
            chrono::DateTime::parse_from_rfc3339("2026-08-27T12:00:00+08:00")
                .unwrap()
                .timestamp_millis(),
        )
        .unwrap();
        let (_, day_buckets) =
            plan_cost_analysis_buckets(day, shanghai, CostAnalysisInterval::Day).unwrap();
        assert_eq!(day_buckets.len(), 3);
        assert!(day_buckets.first().unwrap().partial_start);
        assert!(day_buckets.last().unwrap().partial_end);
        let (_, month_buckets) =
            plan_cost_analysis_buckets(day, shanghai, CostAnalysisInterval::Month).unwrap();
        assert_eq!(month_buckets.len(), 1);
    }
}
