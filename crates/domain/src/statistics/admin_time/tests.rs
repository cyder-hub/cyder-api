use super::*;
fn ms(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .unwrap()
        .timestamp_millis()
}
fn plan(preset: AdminStatisticsPreset, zone: &str, anchor: &str) -> AdminStatisticsTimePlan {
    let at = ms(anchor);
    AdminStatisticsTimePlan::at_anchor(
        AdminStatisticsTimeSelection::Preset { preset },
        StatisticsTimezone::parse(zone).unwrap(),
        at,
        at,
    )
    .unwrap()
}
fn local(at: i64, zone: &str) -> String {
    StatisticsTimezone::parse(zone)
        .unwrap()
        .timezone()
        .timestamp_millis_opt(at)
        .single()
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}
fn custom(start: &str, end: &str) -> AdminStatisticsTimeSelection {
    AdminStatisticsTimeSelection::Custom {
        start_local: start.into(),
        end_local: end.into(),
        start_offset_seconds: None,
        end_offset_seconds: None,
    }
}
#[test]
fn eleven_presets_use_full_prior_windows_without_current_progress_truncation() {
    use AdminStatisticsPreset::*;
    let end = "2024-03-15T12:34:56Z";
    for (preset, a, b, p, q) in [
        (
            LastHour,
            "2024-03-15T11:34:56Z",
            end,
            "2024-03-15T10:34:56Z",
            "2024-03-15T11:34:56Z",
        ),
        (
            LastTwentyFourHours,
            "2024-03-14T12:34:56Z",
            end,
            "2024-03-13T12:34:56Z",
            "2024-03-14T12:34:56Z",
        ),
        (
            Today,
            "2024-03-15T00:00:00Z",
            end,
            "2024-03-14T00:00:00Z",
            "2024-03-15T00:00:00Z",
        ),
        (
            Yesterday,
            "2024-03-14T00:00:00Z",
            "2024-03-15T00:00:00Z",
            "2024-03-13T00:00:00Z",
            "2024-03-14T00:00:00Z",
        ),
        (
            LastSevenDays,
            "2024-03-09T00:00:00Z",
            end,
            "2024-03-02T00:00:00Z",
            "2024-03-09T00:00:00Z",
        ),
        (
            LastThirtyDays,
            "2024-02-15T00:00:00Z",
            end,
            "2024-01-16T00:00:00Z",
            "2024-02-15T00:00:00Z",
        ),
        (
            ThisMonth,
            "2024-03-01T00:00:00Z",
            end,
            "2024-02-01T00:00:00Z",
            "2024-03-01T00:00:00Z",
        ),
        (
            LastMonth,
            "2024-02-01T00:00:00Z",
            "2024-03-01T00:00:00Z",
            "2024-01-01T00:00:00Z",
            "2024-02-01T00:00:00Z",
        ),
        (
            ThisYear,
            "2024-01-01T00:00:00Z",
            end,
            "2023-01-01T00:00:00Z",
            "2024-01-01T00:00:00Z",
        ),
        (
            LastYear,
            "2023-01-01T00:00:00Z",
            "2024-01-01T00:00:00Z",
            "2022-01-01T00:00:00Z",
            "2023-01-01T00:00:00Z",
        ),
        (
            Last365Days,
            "2023-03-17T00:00:00Z",
            end,
            "2022-03-17T00:00:00Z",
            "2023-03-17T00:00:00Z",
        ),
    ] {
        let result = plan(preset, "UTC", end);
        assert_eq!(
            (result.current.start_ms, result.current.end_ms),
            (ms(a), ms(b)),
            "{preset:?}"
        );
        let previous = result.previous.unwrap();
        assert_eq!(
            (previous.start_ms, previous.end_ms),
            (ms(p), ms(q)),
            "{preset:?}"
        );
        assert!(result.current_buckets.len() <= 1000);
        assert_eq!(result.current_buckets.first().unwrap().start_ms, ms(a));
        assert_eq!(result.current_buckets.last().unwrap().end_ms, ms(b));
    }
    assert_eq!(AdminStatisticsPreset::ALL.len(), 11);
    assert!(serde_json::from_str::<AdminStatisticsPreset>("\"THIS_WEEK\"").is_err());
    assert_eq!(
        serde_json::to_value(AdminStatisticsPreset::Last365Days).unwrap(),
        "LAST_365_DAYS"
    );
    assert_eq!(
        AdminStatisticsTimeSelection::default(),
        AdminStatisticsTimeSelection::Preset {
            preset: LastSevenDays
        }
    );
}
#[test]
fn midnight_and_leap_year_keep_empty_current_and_complete_previous() {
    for preset in [
        AdminStatisticsPreset::Today,
        AdminStatisticsPreset::ThisMonth,
        AdminStatisticsPreset::ThisYear,
    ] {
        let p = plan(preset, "UTC", "2025-01-01T00:00:00Z");
        assert_eq!(p.current.span_ms(), 0);
        assert!(p.current_buckets.is_empty());
        assert!(p.previous.unwrap().span_ms() > 0);
    }
    let p = plan(
        AdminStatisticsPreset::LastYear,
        "UTC",
        "2025-02-01T00:00:00Z",
    );
    assert_eq!(p.current.span_ms(), 366 * DAY);
    assert_eq!(p.previous.unwrap().span_ms(), 365 * DAY);
    assert_eq!(p.current_buckets.len(), 366);
    assert!(p.adjustments.length_differs);
}
#[test]
fn dst_prior_calendar_days_and_repeated_hour_offsets_are_preserved() {
    let p = plan(
        AdminStatisticsPreset::Today,
        "America/New_York",
        "2024-03-11T12:00:00-04:00",
    );
    assert_eq!(p.previous.unwrap().span_ms(), 23 * HOUR);
    assert_eq!(
        local(p.previous.unwrap().start_ms, "America/New_York"),
        "2024-03-10T00:00:00-05:00"
    );
    let p = plan(
        AdminStatisticsPreset::Yesterday,
        "America/New_York",
        "2024-11-04T12:00:00-05:00",
    );
    assert_eq!(p.current.span_ms(), 25 * HOUR);
    let p = plan(
        AdminStatisticsPreset::LastSevenDays,
        "America/New_York",
        "2024-11-04T12:00:00-05:00",
    );
    let hours = p
        .current_buckets
        .iter()
        .filter(|b| b.local_start.starts_with("2024-11-03T01:"))
        .collect::<Vec<_>>();
    assert_eq!(hours.len(), 2);
    assert_ne!(hours[0].utc_offset_seconds, hours[1].utc_offset_seconds);
    assert!(
        p.current_buckets
            .windows(2)
            .all(|b| b[0].end_ms == b[1].start_ms)
    );
}
#[test]
fn skipped_nominal_calendar_date_does_not_shift_prior_start() {
    let p = plan(
        AdminStatisticsPreset::LastSevenDays,
        "Pacific/Apia",
        "2012-01-05T12:00:00+14:00",
    );
    assert_eq!(
        local(p.current.start_ms, "Pacific/Apia"),
        "2011-12-31T00:00:00+14:00"
    );
    assert_eq!(
        local(p.previous.unwrap().start_ms, "Pacific/Apia"),
        "2011-12-23T00:00:00-10:00"
    );
    assert!(p.adjustments.nonexistent_time_shifted);
    let p = plan(
        AdminStatisticsPreset::Today,
        "Pacific/Apia",
        "2011-12-31T12:00:00+14:00",
    );
    assert_eq!(p.previous, None);
    assert_eq!(
        p.previous_unavailable,
        Some(ComparisonPreviousUnavailable::EmptyCalendarPeriod)
    );
}
#[test]
fn exact_custom_has_no_previous_and_strict_dst_offsets() {
    let zone = StatisticsTimezone::parse("America/New_York").unwrap();
    let anchor = ms("2024-11-05T00:00:00Z");
    let mut selection = custom("2024-11-03T01:15:00", "2024-11-03T01:45:00");
    assert!(matches!(
        AdminStatisticsTimePlan::at_anchor(selection.clone(), zone, anchor, anchor),
        Err(AdminStatisticsTimeError::Time(
            StatisticsTimeError::AmbiguousLocalDateTime { .. }
        ))
    ));
    if let AdminStatisticsTimeSelection::Custom {
        start_offset_seconds,
        end_offset_seconds,
        ..
    } = &mut selection
    {
        *start_offset_seconds = Some(-14_400);
        *end_offset_seconds = Some(-18_000);
    }
    let p = AdminStatisticsTimePlan::at_anchor(selection, zone, anchor, anchor).unwrap();
    assert_eq!(p.current.span_ms(), 90 * 60_000);
    assert_eq!(p.previous, None);
    assert_eq!(p.previous_unavailable, None);
    assert!(!p.adjustments.length_differs);
    assert!(
        AdminStatisticsTimePlan::at_anchor(
            custom("2024-03-10T02:15:00", "2024-03-10T03:15:00"),
            zone,
            anchor,
            anchor
        )
        .is_err()
    );
    assert!(
        AdminStatisticsTimePlan::at_anchor(
            custom("2024-1-03T01:15:000", "2024-11-03T01:45:00"),
            zone,
            anchor,
            anchor
        )
        .is_err()
    );
    let invalid = AdminStatisticsTimeSelection::Custom {
        start_local: "2024-11-02T00:00:00".into(),
        start_offset_seconds: Some(0),
        end_local: "2024-11-02T00:01:00".into(),
        end_offset_seconds: None,
    };
    assert!(matches!(
        AdminStatisticsTimePlan::at_anchor(invalid, zone, anchor, anchor),
        Err(AdminStatisticsTimeError::Time(
            StatisticsTimeError::InvalidOffset(_)
        ))
    ));
}
#[test]
fn custom_range_cap_granularity_and_current_only_budget_are_exact() {
    let zone = StatisticsTimezone::parse("UTC").unwrap();
    let end = ms("2026-10-30T12:00:00Z");
    for (span, expected) in [
        (HOUR, StatisticsGranularity::Minute),
        (HOUR + 1000, StatisticsGranularity::FiveMinute),
        (2 * DAY, StatisticsGranularity::FiveMinute),
        (2 * DAY + 1000, StatisticsGranularity::Hour),
        (14 * DAY, StatisticsGranularity::Hour),
        (14 * DAY + 1000, StatisticsGranularity::Day),
        (366 * DAY, StatisticsGranularity::Day),
        (366 * DAY + 1000, StatisticsGranularity::Month),
        (1827 * DAY, StatisticsGranularity::Month),
    ] {
        let stamp = |n| {
            chrono::DateTime::from_timestamp_millis(n)
                .unwrap()
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        };
        let p = AdminStatisticsTimePlan::at_anchor(
            custom(&stamp(end - span), &stamp(end)),
            zone,
            end,
            end,
        )
        .unwrap();
        assert_eq!(p.granularity, expected);
        assert!(p.current_buckets.len() <= 1000);
        assert_eq!(p.previous, None);
    }
    let start = chrono::DateTime::from_timestamp_millis(end - 1827 * DAY - 1000)
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    assert!(matches!(
        AdminStatisticsTimePlan::at_anchor(custom(&start, "2026-10-30T12:00:00"), zone, end, end),
        Err(AdminStatisticsTimeError::Time(
            StatisticsTimeError::RangeTooLarge
        ))
    ));
    assert!(
        AdminStatisticsTimePlan::at_anchor(
            custom("2026-10-30T12:00:00", "2026-10-30T12:00:00"),
            zone,
            end,
            end
        )
        .is_err()
    );
}
#[test]
fn anchor_epoch_and_personal_limits_remain_separate() {
    let zone = StatisticsTimezone::parse("UTC").unwrap();
    let p = AdminStatisticsTimePlan::resolve(
        AdminStatisticsTimeSelection::default(),
        zone,
        ms("2026-10-30T12:00:00Z") + 999,
    )
    .unwrap();
    assert_eq!(p.as_of_ms % 1000, 0);
    for (anchor, now) in [(-1000, 1000), (1001, 2000), (3000, 2000)] {
        assert!(matches!(
            AdminStatisticsTimePlan::at_anchor(
                AdminStatisticsTimeSelection::default(),
                zone,
                anchor,
                now
            ),
            Err(AdminStatisticsTimeError::InvalidAnchor)
        ));
    }
    assert!(
        AdminStatisticsTimePlan::resolve(AdminStatisticsTimeSelection::default(), zone, i64::MIN)
            .is_err()
    );
    let p = plan(
        AdminStatisticsPreset::LastHour,
        "UTC",
        "1970-01-01T01:00:00Z",
    );
    assert_eq!(p.current.start_ms, 0);
    assert_eq!(
        p.previous_unavailable,
        Some(ComparisonPreviousUnavailable::BeforeEpoch)
    );
    let p = plan(AdminStatisticsPreset::Today, "UTC", "1970-01-01T00:00:00Z");
    assert!(p.current_buckets.is_empty());
    assert_eq!(
        p.previous_unavailable,
        Some(ComparisonPreviousUnavailable::BeforeEpoch)
    );
    let now = ms("2026-10-30T12:00:00Z");
    use crate::statistics::self_time::*;
    assert!(matches!(
        SelfStatisticsTimePlan::at_anchor(
            SelfStatisticsTimeSelection::Custom {
                start_date: "2026-09-01".into(),
                end_date: "2026-10-30".into()
            },
            zone,
            now,
            now
        ),
        Err(SelfStatisticsTimeError::TooManyDates)
    ));
}
