//! Display bucket boundaries for the shared statistics contract. Persistent
//! minute/day rollups remain UTC; these buckets are an application-timezone
//! presentation layer over exact half-open query bounds.

use chrono::{Datelike, Duration, LocalResult, NaiveDate, Offset, TimeZone, Timelike};
use cyder_domain::statistics::{
    MAX_STATISTICS_POINTS, StatisticsGranularity, StatisticsRange, StatisticsTimezone,
};
use serde::Serialize;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct StatisticsBucket {
    pub start_ms: i64,
    pub end_ms: i64,
    pub local_start: String,
    pub utc_offset_seconds: i32,
    pub partial_start: bool,
    pub partial_end: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum StatisticsPlanError {
    #[error("statistics bucket boundary is invalid")]
    InvalidBoundary,
    #[error("statistics series exceeds 1,000 points")]
    TooManyPoints,
}

pub(crate) fn plan_display_buckets(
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
        StatisticsGranularity::FiveMinute | StatisticsGranularity::Hour => {
            let step = if granularity == StatisticsGranularity::FiveMinute {
                300_000
            } else {
                3_600_000
            };
            let local = first.naive_local();
            let minute = if granularity == StatisticsGranularity::FiveMinute {
                local.minute() / 5 * 5
            } else {
                0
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
                LocalResult::None => return Err(StatisticsPlanError::InvalidBoundary),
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

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::statistics::self_statistics::SelfStatisticsPreset;

    fn ms(value: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(value)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn personal_presets_reuse_exact_display_buckets_with_bounded_dst_and_month_series() {
        for (zone, now) in [
            ("Asia/Shanghai", "2024-03-01T12:30:45+08:00"),
            ("America/New_York", "2024-03-11T12:30:45-04:00"),
            ("America/New_York", "2024-11-04T12:30:45-05:00"),
        ] {
            let timezone = StatisticsTimezone::parse(zone).unwrap();
            for preset in SelfStatisticsPreset::ALL {
                let range = preset.resolve(timezone, ms(now)).unwrap();
                let buckets =
                    plan_display_buckets(range, timezone, StatisticsGranularity::for_range(range))
                        .unwrap();
                assert!(!buckets.is_empty());
                assert!(buckets.len() <= MAX_STATISTICS_POINTS);
                assert_eq!(buckets.first().unwrap().start_ms, range.start_ms);
                assert_eq!(buckets.last().unwrap().end_ms, range.end_ms);
                assert_eq!(
                    buckets
                        .iter()
                        .map(|bucket| bucket.end_ms - bucket.start_ms)
                        .sum::<i64>(),
                    range.span_ms(),
                );
                assert!(
                    buckets
                        .windows(2)
                        .all(|pair| pair[0].end_ms == pair[1].start_ms)
                );
            }
        }
        let timezone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
        let midnight = ms("2024-03-01T00:00:00+08:00");
        for preset in [SelfStatisticsPreset::Today, SelfStatisticsPreset::ThisMonth] {
            let range = preset.resolve(timezone, midnight).unwrap();
            assert_eq!(range.start_ms, range.end_ms);
            assert!(
                plan_display_buckets(range, timezone, StatisticsGranularity::for_range(range))
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn five_minute_buckets_clip_exact_half_open_edges_and_limit_points() {
        let timezone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
        let start = ms("2024-02-29T10:02:00+08:00");
        let end = ms("2024-02-29T10:13:00+08:00");
        let range = StatisticsRange::try_new(start, end, end).unwrap();
        let buckets =
            plan_display_buckets(range, timezone, StatisticsGranularity::FiveMinute).unwrap();
        assert_eq!(buckets.len(), 3);
        assert_eq!(
            (buckets[0].start_ms, buckets[0].end_ms),
            (start, ms("2024-02-29T10:05:00+08:00"))
        );
        assert_eq!(buckets.last().unwrap().end_ms, end);
        assert!(buckets[0].partial_start && buckets.last().unwrap().partial_end);
        let aligned = ms("2024-02-29T10:00:00+08:00");
        let exact_end = aligned + 1_000 * 300_000;
        let exact = StatisticsRange::try_new(aligned, exact_end, exact_end).unwrap();
        assert_eq!(
            plan_display_buckets(exact, timezone, StatisticsGranularity::FiveMinute)
                .unwrap()
                .len(),
            1_000
        );
        let long_end = start + 1_001 * 300_000;
        let long = StatisticsRange::try_new(start, long_end, long_end).unwrap();
        assert_eq!(
            plan_display_buckets(long, timezone, StatisticsGranularity::FiveMinute),
            Err(StatisticsPlanError::TooManyPoints)
        );
    }

    #[test]
    fn dst_repeated_hour_has_two_distinct_offset_labels() {
        let timezone = StatisticsTimezone::parse("America/New_York").unwrap();
        let start = ms("2024-11-03T00:00:00-04:00");
        let end = ms("2024-11-03T04:00:00-05:00");
        let range = StatisticsRange::try_new(start, end, end).unwrap();
        let hours = plan_display_buckets(range, timezone, StatisticsGranularity::Hour).unwrap();
        assert_eq!(hours.len(), 5);
        let repeated = hours
            .iter()
            .filter(|bucket| bucket.local_start.starts_with("2024-11-03T01:00:00"))
            .collect::<Vec<_>>();
        assert_eq!(repeated.len(), 2);
        assert_ne!(
            repeated[0].utc_offset_seconds,
            repeated[1].utc_offset_seconds
        );
        let day = plan_display_buckets(range, timezone, StatisticsGranularity::Day).unwrap();
        assert_eq!(day.len(), 1);
        assert_eq!(day[0].end_ms - day[0].start_ms, 5 * 3_600_000);
        let full_fall = StatisticsRange::try_new(
            start,
            ms("2024-11-04T00:00:00-05:00"),
            ms("2024-11-04T00:00:00-05:00"),
        )
        .unwrap();
        let fall_day =
            plan_display_buckets(full_fall, timezone, StatisticsGranularity::Day).unwrap();
        assert_eq!(fall_day[0].end_ms - fall_day[0].start_ms, 25 * 3_600_000);
        let spring_start = ms("2024-03-10T00:00:00-05:00");
        let spring_end = ms("2024-03-11T00:00:00-04:00");
        let spring = StatisticsRange::try_new(spring_start, spring_end, spring_end).unwrap();
        let spring_day =
            plan_display_buckets(spring, timezone, StatisticsGranularity::Day).unwrap();
        assert_eq!(
            spring_day[0].end_ms - spring_day[0].start_ms,
            23 * 3_600_000
        );
    }

    #[test]
    fn month_bucket_uses_application_month_and_leap_day() {
        let timezone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
        let start = ms("2024-02-01T00:00:00+08:00");
        let end = ms("2024-03-01T00:00:00+08:00");
        let range = StatisticsRange::try_new(start, end, end).unwrap();
        let month = plan_display_buckets(range, timezone, StatisticsGranularity::Month).unwrap();
        assert_eq!(month.len(), 1);
        assert_eq!(month[0].end_ms - month[0].start_ms, 29 * 86_400_000);
        assert!(!month[0].partial_start && !month[0].partial_end);
    }
}
