use super::*;
use crate::statistics::{MAX_STATISTICS_POINTS, self_statistics::SelfStatisticsPreset};

fn ms(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}

fn preset(preset: SelfStatisticsTimePreset, zone: &str, now: &str) -> SelfStatisticsTimePlan {
    SelfStatisticsTimePlan::resolve(
        SelfStatisticsTimeSelection::Preset { preset },
        StatisticsTimezone::parse(zone).unwrap(),
        ms(now),
    )
    .unwrap()
}

fn custom(
    start: &str,
    end: &str,
    zone: &str,
    now: &str,
) -> Result<SelfStatisticsTimePlan, SelfStatisticsTimeError> {
    SelfStatisticsTimePlan::resolve(
        SelfStatisticsTimeSelection::Custom {
            start_date: start.into(),
            end_date: end.into(),
        },
        StatisticsTimezone::parse(zone).unwrap(),
        ms(now),
    )
}

fn range(start: &str, end: &str) -> StatisticsRange {
    StatisticsRange {
        start_ms: ms(start),
        end_ms: ms(end),
    }
}

fn assert_buckets(plan: &SelfStatisticsTimePlan) {
    assert!(plan.current_buckets.len() <= MAX_STATISTICS_POINTS);
    if plan.current.start_ms == plan.current.end_ms {
        assert!(plan.current_buckets.is_empty());
    } else {
        assert_eq!(
            plan.current_buckets.first().unwrap().start_ms,
            plan.current.start_ms
        );
        assert_eq!(
            plan.current_buckets.last().unwrap().end_ms,
            plan.current.end_ms
        );
        assert!(plan.current_buckets.iter().all(|b| b.end_ms > b.start_ms));
        assert!(
            plan.current_buckets
                .windows(2)
                .all(|w| w[0].end_ms == w[1].start_ms)
        );
    }
}

#[test]
fn eight_presets_are_closed_and_legacy_six_stay_closed() {
    for choice in SelfStatisticsTimePreset::ALL {
        let selection = SelfStatisticsTimeSelection::Preset { preset: choice };
        let json = serde_json::to_string(&selection).unwrap();
        assert_eq!(
            serde_json::from_str::<SelfStatisticsTimeSelection>(&json).unwrap(),
            selection
        );
        assert_buckets(&preset(
            choice,
            "Asia/Shanghai",
            "2024-03-20T12:30:59+08:00",
        ));
    }
    assert_eq!(SelfStatisticsPreset::ALL.len(), 6);
    for raw in [r#""LAST_HOUR""#, r#""LAST_TWENTY_FOUR_HOURS""#] {
        assert!(serde_json::from_str::<SelfStatisticsPreset>(raw).is_err());
    }
    for raw in [
        r#"{"kind":"PRESET","preset":"THIS_WEEK"}"#,
        r#"{"kind":"PRESET","preset":"TODAY","timezone":"UTC"}"#,
        r#"{"kind":"CUSTOM","start_ms":0,"end_ms":1000}"#,
        r#"{"kind":"CUSTOM","start_date":"2024-03-01","end_date":"2024-03-02","user_id":2}"#,
    ] {
        assert!(
            serde_json::from_str::<SelfStatisticsTimeSelection>(raw).is_err(),
            "{raw}"
        );
    }
    assert_eq!(
        SelfStatisticsTimeSelection::default(),
        SelfStatisticsTimeSelection::Preset {
            preset: SelfStatisticsTimePreset::LastSevenDays,
        }
    );
}

#[test]
fn rolling_ranges_are_absolute_across_both_dst_changes() {
    for now in ["2024-03-10T03:30:12-04:00", "2024-11-03T01:30:12-05:00"] {
        for (choice, span, granularity) in [
            (
                SelfStatisticsTimePreset::LastHour,
                HOUR_MS,
                StatisticsGranularity::Minute,
            ),
            (
                SelfStatisticsTimePreset::LastTwentyFourHours,
                DAY_MS,
                StatisticsGranularity::FiveMinute,
            ),
        ] {
            let plan = preset(choice, "America/New_York", now);
            assert_eq!(plan.current.span_ms(), span);
            assert_eq!(plan.previous.unwrap().span_ms(), span);
            assert_eq!(plan.previous.unwrap().end_ms, plan.current.start_ms);
            assert_eq!(plan.granularity, granularity);
            assert_buckets(&plan);
        }
    }
    let plan = preset(
        SelfStatisticsTimePreset::LastTwentyFourHours,
        "America/New_York",
        "2024-03-11T00:00:00-04:00",
    );
    assert_ne!(
        plan.current.span_ms(),
        preset(
            SelfStatisticsTimePreset::Yesterday,
            "America/New_York",
            "2024-03-11T00:00:00-04:00"
        )
        .current
        .span_ms()
    );
}

#[test]
fn calendar_presets_compare_complete_previous_days_or_months() {
    let zone = "Asia/Shanghai";
    let now = "2024-03-31T12:30:00+08:00";
    for (choice, start, end, previous_start, previous_end) in [
        (
            SelfStatisticsTimePreset::Today,
            "2024-03-31T00:00:00+08:00",
            now,
            "2024-03-30T00:00:00+08:00",
            "2024-03-31T00:00:00+08:00",
        ),
        (
            SelfStatisticsTimePreset::Yesterday,
            "2024-03-30T00:00:00+08:00",
            "2024-03-31T00:00:00+08:00",
            "2024-03-29T00:00:00+08:00",
            "2024-03-30T00:00:00+08:00",
        ),
        (
            SelfStatisticsTimePreset::LastSevenDays,
            "2024-03-25T00:00:00+08:00",
            now,
            "2024-03-18T00:00:00+08:00",
            "2024-03-25T00:00:00+08:00",
        ),
        (
            SelfStatisticsTimePreset::LastThirtyDays,
            "2024-03-02T00:00:00+08:00",
            now,
            "2024-02-01T00:00:00+08:00",
            "2024-03-02T00:00:00+08:00",
        ),
        (
            SelfStatisticsTimePreset::ThisMonth,
            "2024-03-01T00:00:00+08:00",
            now,
            "2024-02-01T00:00:00+08:00",
            "2024-03-01T00:00:00+08:00",
        ),
        (
            SelfStatisticsTimePreset::LastMonth,
            "2024-02-01T00:00:00+08:00",
            "2024-03-01T00:00:00+08:00",
            "2024-01-01T00:00:00+08:00",
            "2024-02-01T00:00:00+08:00",
        ),
    ] {
        let plan = preset(choice, zone, now);
        assert_eq!(plan.current, range(start, end));
        assert_eq!(plan.previous, Some(range(previous_start, previous_end)));
        assert_buckets(&plan);
    }
    let month = preset(SelfStatisticsTimePreset::ThisMonth, zone, now);
    assert!(!month.adjustments.end_clamped_to_period);
    let leap = preset(
        SelfStatisticsTimePreset::ThisMonth,
        "UTC",
        "2024-03-29T12:00:00Z",
    );
    assert_eq!(
        leap.previous.unwrap(),
        range("2024-02-01T00:00:00Z", "2024-03-01T00:00:00Z")
    );
    assert!(!leap.adjustments.end_clamped_to_period);
    let midmonth = preset(
        SelfStatisticsTimePreset::ThisMonth,
        "UTC",
        "2024-03-12T09:30:00Z",
    );
    assert_eq!(
        midmonth.previous, leap.previous,
        "month comparison includes the whole prior month even early in this month"
    );
}

#[test]
fn custom_counts_dates_not_absolute_hours_and_keeps_calendar_comparison() {
    for (start, end, now, hours) in [
        (
            "2024-03-01",
            "2024-03-31",
            "2024-04-01T00:00:00-04:00",
            31 * 24 - 1,
        ),
        (
            "2024-10-15",
            "2024-11-14",
            "2024-11-15T00:00:00-05:00",
            31 * 24 + 1,
        ),
    ] {
        let plan = custom(start, end, "America/New_York", now).unwrap();
        assert_eq!(plan.current.span_ms(), hours * HOUR_MS);
        assert_eq!(plan.granularity, StatisticsGranularity::Day);
        assert_buckets(&plan);
    }
    let plan = custom(
        "2024-03-09",
        "2024-03-10",
        "America/New_York",
        "2024-03-11T00:00:00-04:00",
    )
    .unwrap();
    assert_eq!(plan.current.span_ms(), 47 * HOUR_MS);
    assert_eq!(plan.previous.unwrap().span_ms(), 48 * HOUR_MS);
    assert!(plan.adjustments.length_differs);
    let plan = custom(
        "2024-03-10",
        "2024-03-10",
        "America/New_York",
        "2024-03-10T03:30:00-04:00",
    )
    .unwrap();
    assert_eq!(plan.current.end_ms, ms("2024-03-10T03:30:00-04:00"));
    assert_eq!(
        plan.previous.unwrap(),
        range("2024-03-09T00:00:00-05:00", "2024-03-10T00:00:00-05:00")
    );
}

#[test]
fn short_custom_ranges_can_cross_month_quarter_and_year() {
    for (start, end) in [
        ("2024-02-28", "2024-03-02"),
        ("2024-03-30", "2024-04-02"),
        ("2023-12-30", "2024-01-02"),
    ] {
        let plan = custom(start, end, "UTC", "2024-04-10T12:00:00Z").unwrap();
        assert_eq!(plan.current.start_ms, ms(&format!("{start}T00:00:00Z")));
        assert_eq!(plan.previous.unwrap().end_ms, plan.current.start_ms);
        assert_buckets(&plan);
    }
}

#[test]
fn invalid_custom_dates_and_anchor_are_rejected() {
    for (start, end, expected) in [
        (
            "2024-03-01",
            "2024-04-01",
            SelfStatisticsTimeError::TooManyDates,
        ),
        (
            "2024-02-30",
            "2024-03-01",
            SelfStatisticsTimeError::InvalidDates,
        ),
        (
            "2024-3-01",
            "2024-03-01",
            SelfStatisticsTimeError::InvalidDates,
        ),
        (
            "2024-03-02",
            "2024-03-01",
            SelfStatisticsTimeError::InvalidDates,
        ),
        (
            "2024-04-10",
            "2024-04-11",
            SelfStatisticsTimeError::InvalidDates,
        ),
        (
            "2024-03-01T00:00:00",
            "2024-03-01",
            SelfStatisticsTimeError::InvalidDates,
        ),
    ] {
        assert_eq!(
            custom(start, end, "UTC", "2024-04-10T12:00:00Z"),
            Err(expected)
        );
    }
    let zone = StatisticsTimezone::parse("UTC").unwrap();
    for (anchor, now) in [(-1, 1000), (1001, 2000), (3000, 2000)] {
        assert_eq!(
            SelfStatisticsTimePlan::at_anchor(
                SelfStatisticsTimeSelection::default(),
                zone,
                anchor,
                now
            ),
            Err(SelfStatisticsTimeError::InvalidAnchor)
        );
    }
    assert_eq!(
        SelfStatisticsTimePlan::resolve(SelfStatisticsTimeSelection::default(), zone, i64::MIN),
        Err(SelfStatisticsTimeError::InvalidAnchor)
    );
    let plan = SelfStatisticsTimePlan::resolve(
        SelfStatisticsTimeSelection::default(),
        zone,
        ms("2024-03-01T12:00:00.999Z"),
    )
    .unwrap();
    assert_eq!(plan.as_of_ms, ms("2024-03-01T12:00:00Z"));
    let retried = SelfStatisticsTimePlan::at_anchor(
        plan.selection.clone(),
        zone,
        plan.as_of_ms,
        ms("2024-04-01T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(retried, plan);
}

#[test]
fn midnight_empty_current_still_compares_the_full_prior_period() {
    for choice in [
        SelfStatisticsTimePreset::Today,
        SelfStatisticsTimePreset::ThisMonth,
    ] {
        let plan = preset(choice, "UTC", "2024-03-01T00:00:00Z");
        assert_eq!(plan.current.span_ms(), 0);
        assert_eq!(plan.previous.unwrap().end_ms, plan.current.start_ms);
        assert!(plan.previous.unwrap().span_ms() > 0);
        assert_eq!(plan.previous_unavailable, None);
        assert_buckets(&plan);
    }
    let plan = custom("2024-03-01", "2024-03-01", "UTC", "2024-03-01T00:00:00Z").unwrap();
    assert_eq!(plan.current.span_ms(), 0);
    assert_buckets(&plan);
    let plan = preset(
        SelfStatisticsTimePreset::LastHour,
        "UTC",
        "1970-01-01T01:30:00Z",
    );
    assert_eq!(plan.previous, None);
    assert_eq!(
        plan.previous_unavailable,
        Some(ComparisonPreviousUnavailable::BeforeEpoch)
    );
    assert_buckets(&plan);
}

#[test]
fn calendar_comparison_uses_full_dst_days_and_resolves_midnight_boundaries() {
    let gap = preset(
        SelfStatisticsTimePreset::Today,
        "America/New_York",
        "2024-03-11T02:30:00-04:00",
    );
    assert!(!gap.adjustments.nonexistent_time_shifted);
    assert_eq!(
        gap.previous.unwrap(),
        range("2024-03-10T00:00:00-05:00", "2024-03-11T00:00:00-04:00")
    );
    assert_eq!(gap.previous.unwrap().span_ms(), 23 * HOUR_MS);
    let fold = preset(
        SelfStatisticsTimePreset::Today,
        "America/New_York",
        "2024-11-04T01:30:00-05:00",
    );
    assert!(!fold.adjustments.ambiguous_offset_resolved);
    assert_eq!(
        fold.previous.unwrap(),
        range("2024-11-03T00:00:00-04:00", "2024-11-04T00:00:00-05:00")
    );
    assert_eq!(fold.previous.unwrap().span_ms(), 25 * HOUR_MS);
    let midnight_fold = preset(
        SelfStatisticsTimePreset::Today,
        "America/Havana",
        "2024-11-04T12:00:00-05:00",
    );
    assert!(midnight_fold.adjustments.ambiguous_offset_resolved);
    assert_eq!(
        midnight_fold.previous.unwrap().start_ms,
        ms("2024-11-03T00:00:00-04:00")
    );
    let midnight_gap = preset(
        SelfStatisticsTimePreset::Today,
        "America/Sao_Paulo",
        "2018-11-05T12:00:00-02:00",
    );
    assert!(midnight_gap.adjustments.nonexistent_time_shifted);
    assert_eq!(
        midnight_gap.previous.unwrap().start_ms,
        ms("2018-11-04T01:00:00-02:00")
    );
    let skipped = custom(
        "2011-12-31",
        "2011-12-31",
        "Pacific/Apia",
        "2012-01-01T12:00:00+14:00",
    )
    .unwrap();
    assert!(skipped.adjustments.nonexistent_time_shifted);
    assert_eq!(
        skipped.previous_unavailable,
        Some(ComparisonPreviousUnavailable::EmptyCalendarPeriod)
    );
}

#[test]
fn minute_buckets_preserve_partial_edges_and_repeated_local_hour_offsets() {
    let partial = preset(
        SelfStatisticsTimePreset::LastHour,
        "UTC",
        "2024-03-01T12:30:12Z",
    );
    assert_eq!(partial.current_buckets.len(), 61);
    assert!(partial.current_buckets.first().unwrap().partial_start);
    assert!(partial.current_buckets.last().unwrap().partial_end);
    let exact = preset(
        SelfStatisticsTimePreset::LastHour,
        "UTC",
        "2024-03-01T12:30:00Z",
    );
    assert_eq!(exact.current_buckets.len(), 60);
    assert!(
        exact
            .current_buckets
            .iter()
            .all(|b| !b.partial_start && !b.partial_end)
    );
    let fold = preset(
        SelfStatisticsTimePreset::LastHour,
        "America/New_York",
        "2024-11-03T01:30:00-05:00",
    );
    assert_buckets(&fold);
    assert!(
        fold.current_buckets
            .iter()
            .any(|b| b.utc_offset_seconds == -4 * 3600)
    );
    assert!(
        fold.current_buckets
            .iter()
            .any(|b| b.utc_offset_seconds == -5 * 3600)
    );
    let zone = StatisticsTimezone::parse("UTC").unwrap();
    assert_eq!(
        plan_display_buckets(
            range("2024-03-01T00:00:00Z", "2024-03-02T00:00:00Z"),
            zone,
            StatisticsGranularity::Minute
        ),
        Err(StatisticsPlanError::TooManyPoints)
    );
}

#[test]
fn personal_granularity_boundaries_do_not_change_operator_strategy() {
    for (span, expected) in [
        (HOUR_MS, StatisticsGranularity::Minute),
        (HOUR_MS + 1, StatisticsGranularity::FiveMinute),
        (2 * DAY_MS, StatisticsGranularity::FiveMinute),
        (2 * DAY_MS + 1, StatisticsGranularity::Hour),
        (14 * DAY_MS, StatisticsGranularity::Hour),
        (14 * DAY_MS + 1, StatisticsGranularity::Day),
    ] {
        let range = StatisticsRange {
            start_ms: 0,
            end_ms: span,
        };
        assert_eq!(personal_granularity(range), expected);
    }
    assert_eq!(
        StatisticsGranularity::for_range(StatisticsRange {
            start_ms: 0,
            end_ms: HOUR_MS
        }),
        StatisticsGranularity::FiveMinute
    );
}
