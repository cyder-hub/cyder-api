//! Display buckets shared with the fixed prior-period plan.

pub(crate) use cyder_domain::statistics::buckets::{StatisticsBucket, plan_display_buckets};

#[cfg(test)]
use cyder_domain::statistics::buckets::StatisticsPlanError;

#[cfg(test)]
use cyder_domain::statistics::{
    MAX_STATISTICS_POINTS, StatisticsGranularity, StatisticsRange, StatisticsTimezone,
};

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

    #[test]
    fn valid_start_after_partial_hour_dst_gap_uses_first_valid_floor() {
        let start = ms("2026-10-04T02:45:00+11:00");
        let end = ms("2026-10-04T05:00:00+11:00");
        let buckets = plan_display_buckets(
            StatisticsRange::try_new(start, end, end).unwrap(),
            StatisticsTimezone::parse("Australia/Lord_Howe").unwrap(),
            StatisticsGranularity::Hour,
        )
        .unwrap();
        assert_eq!(buckets.first().unwrap().start_ms, start);
        assert_eq!(
            buckets.first().unwrap().end_ms,
            ms("2026-10-04T03:30:00+11:00")
        );
        assert!(buckets.first().unwrap().partial_start);
        assert_eq!(buckets.last().unwrap().end_ms, end);
        assert_eq!(
            buckets.iter().map(|b| b.end_ms - b.start_ms).sum::<i64>(),
            end - start
        );
    }
}
