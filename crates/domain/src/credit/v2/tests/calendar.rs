use super::*;

#[test]
fn fixed_unlimited_capped_below_amount_and_top_up_follow_exact_wide_formulas() {
    let cases = [
        (Mode::FixedGrant, 10, None, 0, 10, 10),
        (Mode::FixedGrant, 10, None, -8, 10, 2),
        (Mode::FixedGrant, 10, Some(3), 0, 3, 3),
        (Mode::FixedGrant, 10, Some(3), 2, 1, 3),
        (Mode::FixedGrant, 10, Some(3), 3, 0, 3),
        (Mode::FixedGrant, 10, Some(3), 8, 0, 8),
        (Mode::FixedGrant, 10, Some(3), -8, 10, 2),
        (Mode::TopUpTo, 25, None, 10, 15, 25),
        (Mode::TopUpTo, 25, None, -5, 30, 25),
        (Mode::TopUpTo, 25, None, 25, 0, 25),
        (Mode::TopUpTo, 25, None, 30, 0, 30),
        (Mode::FixedGrant, i64::MAX, None, i64::MIN, i64::MAX, -1),
        (Mode::FixedGrant, i64::MAX, Some(1), i64::MIN, i64::MAX, -1),
        (Mode::TopUpTo, i64::MAX, None, 0, i64::MAX, i64::MAX),
    ];
    for (mode, amount, cap, balance, grant, after) in cases {
        assert_eq!(
            CreditTermsV2::try_new(mode, amount, cap)
                .unwrap()
                .apply(balance),
            Ok((grant, after)),
            "{mode:?}/{amount}/{cap:?}/{balance}"
        );
    }
    assert!(
        CreditTermsV2::try_new(Mode::FixedGrant, i64::MAX, None)
            .unwrap()
            .apply(1)
            .is_err()
    );
    assert!(
        CreditTermsV2::try_new(Mode::TopUpTo, 1, None)
            .unwrap()
            .apply(i64::MIN)
            .is_err()
    );
    for (mode, amount, cap) in [
        (Mode::FixedGrant, 0, None),
        (Mode::FixedGrant, 1, Some(0)),
        (Mode::FixedGrant, 1, Some(-1)),
        (Mode::TopUpTo, 1, Some(2)),
    ] {
        assert!(CreditTermsV2::try_new(mode, amount, cap).is_err());
    }
}

#[test]
fn management_plan_input_is_mode_specific_safe_and_cannot_supply_timezone_or_old_schema() {
    let fixed: CreditPlanInputV2 = serde_json::from_str(
        r#"{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":10}"#,
    )
    .unwrap();
    let unlimited = fixed.validate(chrono_tz::Asia::Shanghai).unwrap();
    assert_eq!(unlimited.terms().amount_picos(), 10_000_000);
    assert_eq!(unlimited.terms().cap_amount_picos(), None);
    assert_eq!(unlimited.timezone(), chrono_tz::Asia::Shanghai);
    let capped = CreditPlanInputV2 {
        cap_amount_micros: Some(1),
        ..fixed.clone()
    }
    .validate(chrono_tz::UTC)
    .unwrap();
    assert_eq!(capped.terms().cap_amount_picos(), Some(1_000_000));
    for payload in [
        r#"{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":1.0}"#,
        r#"{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":1,"timezone":"UTC"}"#,
        r#"{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":1,"effective_from":1}"#,
        r#"{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":1,"schema_version":1}"#,
    ] {
        assert!(serde_json::from_str::<CreditPlanInputV2>(payload).is_err());
    }
    for invalid in [
        CreditPlanInputV2 {
            cap_amount_micros: Some(0),
            ..fixed.clone()
        },
        CreditPlanInputV2 {
            grant_amount_micros: Some(MAX_MANAGER_AMOUNT_MICROS + 1),
            ..fixed.clone()
        },
        CreditPlanInputV2 {
            target_amount_micros: Some(1),
            ..fixed.clone()
        },
        CreditPlanInputV2 {
            grant_amount_micros: None,
            ..fixed.clone()
        },
        CreditPlanInputV2 {
            mode: Mode::TopUpTo,
            target_amount_micros: Some(1),
            ..fixed
        },
    ] {
        assert!(invalid.validate(chrono_tz::UTC).is_err());
    }
    let top: CreditPlanInputV2 = serde_json::from_str(
        r#"{"mode":"TOP_UP_TO","interval":"MONTHLY","target_amount_micros":12}"#,
    )
    .unwrap();
    assert_eq!(
        top.validate(chrono_tz::UTC).unwrap().terms().amount_picos(),
        12_000_000
    );
}

#[test]
fn daily_weekly_and_monthly_boundaries_use_local_dates_and_next_natural_boundary() {
    for (zone, interval, key, start, next) in [
        (
            chrono_tz::UTC,
            Interval::Daily,
            "DAILY:2026-10-20",
            "2026-10-20T00:00:00Z",
            "2026-10-21T00:00:00Z",
        ),
        (
            chrono_tz::UTC,
            Interval::Weekly,
            "WEEKLY:2026-10-19",
            "2026-10-19T00:00:00Z",
            "2026-10-26T00:00:00Z",
        ),
        (
            chrono_tz::UTC,
            Interval::Monthly,
            "MONTHLY:2026-10-01",
            "2026-10-01T00:00:00Z",
            "2026-11-01T00:00:00Z",
        ),
        (
            chrono_tz::Asia::Shanghai,
            Interval::Daily,
            "DAILY:2026-10-20",
            "2026-10-19T16:00:00Z",
            "2026-10-20T16:00:00Z",
        ),
        (
            chrono_tz::Asia::Shanghai,
            Interval::Weekly,
            "WEEKLY:2026-10-19",
            "2026-10-18T16:00:00Z",
            "2026-10-25T16:00:00Z",
        ),
        (
            chrono_tz::Asia::Shanghai,
            Interval::Monthly,
            "MONTHLY:2026-10-01",
            "2026-09-30T16:00:00Z",
            "2026-10-31T16:00:00Z",
        ),
    ] {
        let w = rules(Mode::FixedGrant, 1, None, interval, zone)
            .window_at(now())
            .unwrap();
        assert_eq!(w.key.to_string(), key);
        assert_eq!(w.starts_at, at(start));
        assert_eq!(w.next_at, at(next));
    }
}

#[test]
fn dst_and_month_year_rollovers_are_calendar_periods_not_fixed_durations() {
    for (instant, interval, key, next, hours) in [
        (
            "2026-03-08T12:00:00Z",
            Interval::Daily,
            "DAILY:2026-03-08",
            "2026-03-09T04:00:00Z",
            23,
        ),
        (
            "2026-11-01T12:00:00Z",
            Interval::Daily,
            "DAILY:2026-11-01",
            "2026-11-02T05:00:00Z",
            25,
        ),
        (
            "2026-03-02T12:00:00Z",
            Interval::Weekly,
            "WEEKLY:2026-03-02",
            "2026-03-09T04:00:00Z",
            167,
        ),
        (
            "2026-03-01T12:00:00Z",
            Interval::Monthly,
            "MONTHLY:2026-03-01",
            "2026-04-01T04:00:00Z",
            743,
        ),
    ] {
        let w = rules(
            Mode::FixedGrant,
            1,
            None,
            interval,
            chrono_tz::America::New_York,
        )
        .window_at(at(instant))
        .unwrap();
        assert_eq!(w.key.to_string(), key);
        assert_eq!(w.next_at, at(next));
        assert_eq!(w.next_at - w.starts_at, hours * 3_600_000);
    }
    let leap = rules(Mode::FixedGrant, 1, None, Interval::Monthly, chrono_tz::UTC)
        .window_at(at("2028-02-29T23:59:59Z"))
        .unwrap();
    assert_eq!(leap.key.to_string(), "MONTHLY:2028-02-01");
    assert_eq!(leap.next_at, at("2028-03-01T00:00:00Z"));
    let dec = rules(Mode::FixedGrant, 1, None, Interval::Monthly, chrono_tz::UTC)
        .window_at(at("2026-12-31T23:59:59Z"))
        .unwrap();
    assert_eq!(dec.next_at, at("2027-01-01T00:00:00Z"));
}

#[test]
fn missing_or_ambiguous_midnight_and_a_skipped_local_date_have_one_valid_boundary() {
    let sao = rules(
        Mode::FixedGrant,
        1,
        None,
        Interval::Daily,
        chrono_tz::America::Sao_Paulo,
    )
    .window_at(at("2018-11-04T12:00:00Z"))
    .unwrap();
    assert_eq!(sao.starts_at, at("2018-11-04T03:00:00Z"));
    let havana = rules(
        Mode::FixedGrant,
        1,
        None,
        Interval::Daily,
        chrono_tz::America::Havana,
    )
    .window_at(at("2026-11-01T12:00:00Z"))
    .unwrap();
    assert_eq!(havana.starts_at, at("2026-11-01T04:00:00Z"));
    let apia_rules = rules(
        Mode::FixedGrant,
        1,
        None,
        Interval::Daily,
        chrono_tz::Pacific::Apia,
    );
    let before = apia_rules.window_at(at("2011-12-29T12:00:00Z")).unwrap();
    assert_eq!(before.key.to_string(), "DAILY:2011-12-29");
    assert_eq!(before.next_at, at("2011-12-30T10:00:00Z"));
    let after = apia_rules.window_at(before.next_at).unwrap();
    assert_eq!(after.key.to_string(), "DAILY:2011-12-31");
}

#[test]
fn processed_keys_are_canonical_typed_boundaries_and_calendar_inputs_are_bounded() {
    for key in [
        "DAILY:2026-10-20",
        "WEEKLY:2026-10-19",
        "MONTHLY:2026-10-01",
    ] {
        assert_eq!(key.parse::<CreditCycleKeyV2>().unwrap().to_string(), key);
    }
    for key in [
        "",
        "daily:2026-10-20",
        " DAILY:2026-10-20",
        "DAILY:2026-1-2",
        "DAILY:2026-02-30",
        "WEEKLY:2026-10-20",
        "MONTHLY:2026-10-20",
        "MONTHLY:2026-10-01:x",
    ] {
        assert!(key.parse::<CreditCycleKeyV2>().is_err(), "{key}");
    }
    for time in [-1, i64::MAX] {
        assert!(fixed().rules().window_at(time).is_err());
    }
}
