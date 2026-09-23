use super::*;

fn at(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}

fn interval(start_minute: u16, end_minute: u16) -> MinuteIntervalV1 {
    MinuteIntervalV1 {
        start_minute,
        end_minute,
    }
}

fn rule(key: &str, day_kind: BaseDayKindV1, intervals: Vec<MinuteIntervalV1>) -> BaseRuleV1 {
    BaseRuleV1 {
        rule_key: key.into(),
        name: key.into(),
        day_kind,
        intervals,
    }
}

fn workday_payload() -> PricingSchedulePayloadV1 {
    PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![rule(
            "workday",
            BaseDayKindV1::MondayToFriday,
            vec![interval(9 * 60, 12 * 60), interval(14 * 60, 18 * 60)],
        )],
        include_dates: vec![],
        exclude_dates: vec![],
    }
}

fn validated(payload: PricingSchedulePayloadV1) -> ValidatedPricingScheduleV1 {
    ValidatedPricingScheduleV1::try_new(payload).unwrap()
}

fn preview(value: &ValidatedPricingScheduleV1, time: &str) -> PricingSchedulePreviewV1 {
    value.preview_at(at(time), None, None).unwrap()
}

#[test]
fn canonicalization_deduplicates_and_sorts_without_changing_the_digest() {
    let mut left = workday_payload();
    left.rules.push(rule(
        "all",
        BaseDayKindV1::EveryDay,
        vec![interval(0, 60), interval(60, 120)],
    ));
    left.include_dates = vec![
        IncludedDateV1 {
            date: "2027-01-01".into(),
            rule_key: "workday".into(),
        },
        IncludedDateV1 {
            date: "2026-09-26".into(),
            rule_key: "workday".into(),
        },
        IncludedDateV1 {
            date: "2027-01-01".into(),
            rule_key: "workday".into(),
        },
    ];
    left.exclude_dates = vec!["2026-10-01".into(), "2026-10-01".into()];
    let mut right = left.clone();
    right.rules.reverse();
    right.rules[1].intervals.reverse();
    let repeated = right.rules[1].intervals[0];
    right.rules[1].intervals.push(repeated);
    right.include_dates.reverse();
    let left = validated(left);
    let right = validated(right);
    assert_eq!(left.canonical(), right.canonical());
    assert_eq!(left.digest(), right.digest());
    assert_eq!(left.payload().include_dates.len(), 2);
    assert_eq!(left.payload().exclude_dates.len(), 1);
    assert_eq!(left.payload().rules[0].rule_key, "all");
    assert_eq!(left.payload().rules[1].intervals[0], interval(540, 720));
    assert!(ValidatedPricingScheduleV1::decode(left.canonical(), left.digest()).is_ok());
    assert_eq!(
        ValidatedPricingScheduleV1::decode(
            right.canonical(),
            validated(workday_payload()).digest()
        ),
        Err(PricingScheduleError::InvalidRule)
    );
    let mut changed = left.payload().clone();
    changed.rules[1].intervals[0] = interval(540, 719);
    assert_ne!(left.digest(), validated(changed).digest());
}

#[test]
fn date_override_priority_and_include_template_stop_are_explicit() {
    let mut payload = workday_payload();
    payload.include_dates = vec![
        IncludedDateV1 {
            date: "2026-09-26".into(),
            rule_key: "workday".into(),
        },
        IncludedDateV1 {
            date: "2026-09-23".into(),
            rule_key: "workday".into(),
        },
    ];
    payload.exclude_dates = vec!["2026-09-23".into()];
    let value = validated(payload);
    let excluded = preview(&value, "2026-09-23T02:00:00Z");
    assert!(!excluded.matched);
    assert_eq!(excluded.reason, MatchReasonV1::ExcludedDate);
    assert!(excluded.rule_keys.is_empty());

    let included = preview(&value, "2026-09-26T02:00:00Z");
    assert!(included.matched);
    assert_eq!(included.reason, MatchReasonV1::IncludedDate);
    assert_eq!(included.rule_keys, ["workday"]);
    let outside = preview(&value, "2026-09-26T05:00:00Z");
    assert!(!outside.matched);
    assert_eq!(outside.reason, MatchReasonV1::IncludedDate);
    assert_eq!(outside.rule_keys, ["workday"]);
    assert_eq!(
        preview(&value, "2026-09-27T02:00:00Z").reason,
        MatchReasonV1::NoMatch
    );

    let mut no_fallback = workday_payload();
    no_fallback.rules.push(rule(
        "always",
        BaseDayKindV1::EveryDay,
        vec![interval(0, 1440)],
    ));
    no_fallback.include_dates.push(IncludedDateV1 {
        date: "2026-09-23".into(),
        rule_key: "workday".into(),
    });
    let no_fallback = validated(no_fallback);
    let outside_template = preview(&no_fallback, "2026-09-23T05:00:00Z");
    assert!(!outside_template.matched);
    assert_eq!(outside_template.reason, MatchReasonV1::IncludedDate);
    assert_eq!(outside_template.rule_keys, ["workday"]);
}

#[test]
fn base_day_union_and_half_open_intervals_cover_weekday_weekend_and_full_day() {
    let mut payload = workday_payload();
    payload.rules.push(rule(
        "weekend",
        BaseDayKindV1::SaturdayAndSunday,
        vec![interval(0, 1440)],
    ));
    payload.rules.push(rule(
        "every",
        BaseDayKindV1::EveryDay,
        vec![interval(9 * 60, 12 * 60)],
    ));
    let value = validated(payload);
    let before = preview(&value, "2026-09-23T00:59:00Z");
    assert!(!before.matched);
    let morning = preview(&value, "2026-09-23T01:00:00Z");
    assert!(morning.matched);
    assert_eq!(morning.reason, MatchReasonV1::BaseRule);
    assert_eq!(morning.rule_keys, ["every", "workday"]);
    assert!(!preview(&value, "2026-09-23T04:00:00Z").matched);
    assert!(preview(&value, "2026-09-23T06:00:00Z").matched);
    assert!(preview(&value, "2026-09-26T15:59:00Z").matched);
    assert!(preview(&value, "2026-09-26T16:00:00Z").matched);
}

#[test]
fn input_rejects_bad_intervals_dates_rules_and_resource_overflow() {
    let mut payload = workday_payload();
    payload.rules[0].intervals = vec![interval(1320, 360)];
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidInterval)
    );
    let mut payload = workday_payload();
    payload.rules[0].intervals = vec![interval(540, 540)];
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidInterval)
    );
    let mut payload = workday_payload();
    payload.rules[0].intervals = vec![interval(1440, 1440)];
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidInterval)
    );
    let mut payload = workday_payload();
    payload.rules[0].intervals = vec![interval(540, 721), interval(720, 800)];
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::OverlappingIntervals)
    );
    let mut payload = workday_payload();
    payload.rules[0].intervals = vec![interval(0, 60), interval(60, 1440)];
    assert!(ValidatedPricingScheduleV1::try_new(payload).is_ok());
    let mut payload = workday_payload();
    payload.timezone = "Mars/Olympus".into();
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidTimezone)
    );
    let mut payload = workday_payload();
    payload.include_dates.push(IncludedDateV1 {
        date: "2026-02-30".into(),
        rule_key: "workday".into(),
    });
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidDate)
    );
    let mut payload = workday_payload();
    payload.exclude_dates.push("0000-01-01".into());
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidDate)
    );
    let mut payload = workday_payload();
    payload.include_dates.push(IncludedDateV1 {
        date: "2026-09-26".into(),
        rule_key: "missing".into(),
    });
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::UnknownRuleKey)
    );
    let mut payload = workday_payload();
    payload.rules.push(rule(
        "workday",
        BaseDayKindV1::EveryDay,
        vec![interval(0, 1)],
    ));
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::InvalidRule)
    );
    let mut payload = workday_payload();
    payload.rules.push(rule(
        "another",
        BaseDayKindV1::EveryDay,
        vec![interval(0, 1)],
    ));
    payload.include_dates = vec![
        IncludedDateV1 {
            date: "2026-09-26".into(),
            rule_key: "workday".into(),
        },
        IncludedDateV1 {
            date: "2026-09-26".into(),
            rule_key: "another".into(),
        },
    ];
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::ConflictingIncludedDate)
    );
    let mut payload = workday_payload();
    payload.rules = (0..65)
        .map(|index| {
            rule(
                &format!("rule-{index}"),
                BaseDayKindV1::EveryDay,
                vec![interval(0, 1)],
            )
        })
        .collect();
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::TooManyRules)
    );
    let mut payload = workday_payload();
    payload.rules[0].intervals = (0..65)
        .map(|index| interval(index * 2, index * 2 + 1))
        .collect();
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::TooManyIntervals)
    );
    let mut payload = workday_payload();
    payload.exclude_dates = (0..4097)
        .map(|days| {
            (NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + chrono::Duration::days(days))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect();
    assert_eq!(
        ValidatedPricingScheduleV1::try_new(payload),
        Err(PricingScheduleError::TooManyDates)
    );
    assert!(serde_json::from_str::<BaseDayKindV1>("\"EXPLICIT_DAYS\"").is_err());
}

#[test]
fn absolute_instants_preserve_local_date_across_midnight_leap_year_and_year_end() {
    let mut payload = workday_payload();
    payload.rules[0] = rule("all", BaseDayKindV1::EveryDay, vec![interval(0, 1440)]);
    payload.exclude_dates = vec!["2028-02-29".into(), "2027-01-01".into()];
    let value = validated(payload);
    assert_eq!(
        preview(&value, "2028-02-28T15:59:59Z").local_date,
        "2028-02-28"
    );
    assert_eq!(
        preview(&value, "2028-02-28T16:00:00Z").local_date,
        "2028-02-29"
    );
    assert_eq!(
        preview(&value, "2028-02-28T16:00:00Z").reason,
        MatchReasonV1::ExcludedDate
    );
    assert_eq!(
        preview(&value, "2026-12-31T16:00:00Z").local_date,
        "2027-01-01"
    );
    assert_eq!(
        preview(&value, "2026-12-31T16:00:00Z").reason,
        MatchReasonV1::ExcludedDate
    );
}

#[test]
fn daylight_saving_fold_and_gap_use_the_actual_utc_instant() {
    let mut payload = workday_payload();
    payload.timezone = "America/New_York".into();
    payload.rules = vec![rule(
        "all",
        BaseDayKindV1::EveryDay,
        vec![interval(90, 120), interval(150, 210)],
    )];
    let value = validated(payload);
    let first_fold = preview(&value, "2026-11-01T05:30:00Z");
    let second_fold = preview(&value, "2026-11-01T06:30:00Z");
    assert!(first_fold.matched && second_fold.matched);
    assert_eq!(first_fold.local_date, second_fold.local_date);
    assert_ne!(first_fold.local_datetime, second_fold.local_datetime);
    assert_eq!(first_fold.reason, second_fold.reason);
    assert!(preview(&value, "2026-03-08T06:59:00Z").matched);
    assert!(
        preview(&value, "2026-03-08T06:59:00Z")
            .local_datetime
            .contains("01:59")
    );
    assert!(preview(&value, "2026-03-08T07:00:00Z").matched);
    assert!(
        preview(&value, "2026-03-08T07:00:00Z")
            .local_datetime
            .contains("03:00")
    );
    assert_eq!(
        value
            .next_safe_boundary(at("2026-03-08T06:59:59.500Z"))
            .unwrap(),
        at("2026-03-08T07:00:00Z")
    );
}

fn empty_aggregate() -> PricingScheduleAggregateV1 {
    PricingScheduleAggregateV1 {
        root: PricingScheduleRootV1 {
            id: 1,
            name_key: "shared-hours".into(),
            name: "Shared hours".into(),
            description: None,
            current_version_id: None,
            revision: 0,
            created_at: 100,
            updated_at: 100,
            archived_at: None,
        },
        versions: vec![],
    }
}

fn published(aggregate: &mut PricingScheduleAggregateV1, id: i64, effective_from: i64, now: i64) {
    let PricingScheduleVersionPlanV1::Create {
        new_revision,
        version,
        ..
    } = aggregate
        .plan_version(
            aggregate.root.revision,
            id,
            effective_from,
            validated(workday_payload()),
            now,
        )
        .unwrap();
    aggregate.root.current_version_id = Some(id);
    aggregate.root.revision = new_revision;
    aggregate.root.updated_at = now;
    aggregate.versions.push(version);
}

#[test]
fn lifecycle_selects_effective_version_and_guards_cas_future_cancel_archive_and_delete() {
    let mut aggregate = empty_aggregate();
    published(&mut aggregate, 10, 200, 150);
    published(&mut aggregate, 11, 400, 250);
    assert_eq!(
        aggregate.effective_version(199),
        Err(PricingScheduleError::NoEffectiveVersion)
    );
    assert_eq!(aggregate.effective_version(399).unwrap().id, 10);
    assert_eq!(aggregate.effective_version(400).unwrap().id, 11);
    assert_eq!(
        aggregate.plan_version(1, 12, 450, validated(workday_payload()), 250),
        Err(PricingScheduleError::RevisionConflict)
    );
    assert_eq!(
        aggregate.plan_version(2, 12, 450, validated(workday_payload()), 250),
        Err(PricingScheduleError::FutureVersionExists)
    );
    assert_eq!(
        aggregate.plan_version(2, 12, 249, validated(workday_payload()), 250),
        Err(PricingScheduleError::InvalidTimeline)
    );
    assert_eq!(
        aggregate.plan_cancel(2, 10, 250, "no".into()),
        Err(PricingScheduleError::CancellationNotAllowed)
    );
    let PricingScheduleCancellationPlanV1::Cancel {
        new_revision,
        version_id,
        cancelled_at,
        reason,
        ..
    } = aggregate
        .plan_cancel(2, 11, 250, "  superseded  ".into())
        .unwrap();
    assert_eq!(version_id, 11);
    assert_eq!(reason, "superseded");
    aggregate.versions[1].cancelled_at = Some(cancelled_at);
    aggregate.versions[1].cancellation_reason = Some(reason);
    aggregate.root.revision = new_revision;
    aggregate.root.updated_at = cancelled_at;
    assert_eq!(aggregate.effective_version(500).unwrap().id, 10);
    published(&mut aggregate, 12, 600, 300);
    assert_eq!(aggregate.versions[2].version_no, 3);
    assert_eq!(aggregate.next_safe_boundary(599).unwrap(), 600);
    assert_eq!(
        aggregate.validate_physical_delete(
            300,
            PricingScheduleDeleteReferencesV1 {
                rate_card_count: 1,
                cost_fact_count: 0
            }
        ),
        Err(PricingScheduleError::DeleteNotAllowed)
    );
    assert_eq!(aggregate.validate_archive(4, 300), Ok(5));
    aggregate.root.archived_at = Some(300);
    aggregate.root.updated_at = 300;
    aggregate.root.revision = 5;
    assert_eq!(
        aggregate.plan_version(5, 13, 700, validated(workday_payload()), 350),
        Err(PricingScheduleError::Archived)
    );
    assert_eq!(aggregate.effective_version(700).unwrap().id, 12);
}
