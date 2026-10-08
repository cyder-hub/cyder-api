use super::*;
use crate::statistics::operations::{
    OperationsFilters, OperationsGrouping, OperationsMoneyMetric, OperationsView,
};
use chrono::NaiveDateTime;

fn ms(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap()
        .timestamp_millis()
}
fn zone(text: &str) -> StatisticsTimezone {
    StatisticsTimezone::parse(text).unwrap()
}
fn selection() -> OperationsSelection {
    OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters::default(),
    }
}
fn plan(preset: StatisticsPreset, timezone: &str, now: &str) -> OperationsComparisonPlan {
    OperationsComparisonPlan::for_preset(preset, zone(timezone), ms(now), selection()).unwrap()
}
fn previous(plan: &OperationsComparisonPlan, start: &str, end: &str) {
    assert_eq!(
        plan.previous,
        Some(StatisticsRange {
            start_ms: ms(start),
            end_ms: ms(end)
        })
    );
}
fn complete() -> ComparisonCoverageInput {
    ComparisonCoverageInput {
        retained_from_ms: Some(0),
        projected_from_ms: Some(0),
        projected_through_ms: Some(i64::MAX),
        state: ComparisonProjectionState::Ready,
        definition: Some(ComparisonDefinition {
            statistics_epoch: 3,
            quality_version: 1,
            histogram_version: 1,
        }),
    }
}

#[test]
fn all_presets_use_fixed_calendar_progress_in_application_timezone() {
    let now = "2026-10-15T12:30:45.123+08:00";
    for (preset, start, end) in [
        (
            StatisticsPreset::Today,
            "2026-10-14T00:00:00+08:00",
            "2026-10-14T12:30:45.123+08:00",
        ),
        (
            StatisticsPreset::Yesterday,
            "2026-10-13T00:00:00+08:00",
            "2026-10-14T00:00:00+08:00",
        ),
        (
            StatisticsPreset::ThisWeek,
            "2026-10-05T00:00:00+08:00",
            "2026-10-08T12:30:45.123+08:00",
        ),
        (
            StatisticsPreset::LastSevenDays,
            "2026-10-02T00:00:00+08:00",
            "2026-10-08T12:30:45.123+08:00",
        ),
        (
            StatisticsPreset::LastThirtyDays,
            "2026-08-17T00:00:00+08:00",
            "2026-09-15T12:30:45.123+08:00",
        ),
        (
            StatisticsPreset::ThisMonth,
            "2026-09-01T00:00:00+08:00",
            "2026-09-15T12:30:45.123+08:00",
        ),
        (
            StatisticsPreset::LastMonth,
            "2026-08-01T00:00:00+08:00",
            "2026-09-01T00:00:00+08:00",
        ),
    ] {
        let p = plan(preset, "Asia/Shanghai", now);
        previous(&p, start, end);
        assert!(p.previous.unwrap().end_ms <= p.current.start_ms);
    }
}

#[test]
fn spring_and_fall_days_preserve_local_progress_and_report_duration_difference() {
    let spring = plan(
        StatisticsPreset::Today,
        "America/New_York",
        "2026-03-08T12:00:00-04:00",
    );
    previous(
        &spring,
        "2026-03-07T00:00:00-05:00",
        "2026-03-07T12:00:00-05:00",
    );
    assert_eq!(spring.current.span_ms(), 11 * 3_600_000);
    assert!(spring.adjustments.length_differs);
    let fall = plan(
        StatisticsPreset::Today,
        "America/New_York",
        "2026-11-01T12:00:00-05:00",
    );
    previous(
        &fall,
        "2026-10-31T00:00:00-04:00",
        "2026-10-31T12:00:00-04:00",
    );
    assert_eq!(fall.current.span_ms(), 13 * 3_600_000);
    assert!(fall.adjustments.length_differs);
}

#[test]
fn inferred_nonexistent_time_shifts_by_gap_instead_of_first_valid_minute() {
    let p = plan(
        StatisticsPreset::ThisWeek,
        "America/New_York",
        "2026-03-15T02:30:45.123-04:00",
    );
    previous(
        &p,
        "2026-03-02T00:00:00-05:00",
        "2026-03-08T03:30:45.123-04:00",
    );
    assert!(p.adjustments.nonexistent_time_shifted);
}

#[test]
fn inferred_repeated_time_prefers_original_offset_and_otherwise_earlier_instant() {
    let p = plan(
        StatisticsPreset::ThisWeek,
        "America/New_York",
        "2026-11-08T01:30:00-05:00",
    );
    previous(&p, "2026-10-26T00:00:00-04:00", "2026-11-01T01:30:00-05:00");
    assert!(p.adjustments.ambiguous_offset_resolved);
    let local = NaiveDateTime::parse_from_str("2026-11-01T01:30:00", "%Y-%m-%dT%H:%M:%S").unwrap();
    let (first, flag) = infer_local(zone("America/New_York"), local, -4 * 3600).unwrap();
    assert_eq!(first, ms("2026-11-01T01:30:00-04:00"));
    assert!(flag.ambiguous_offset_resolved);
    let (fallback, _) = infer_local(zone("America/New_York"), local, 0).unwrap();
    assert_eq!(first, fallback);
}

#[test]
fn non_hour_dst_gap_and_skipped_calendar_day_have_bounded_deterministic_results() {
    let p = plan(
        StatisticsPreset::LastSevenDays,
        "Australia/Lord_Howe",
        "2026-10-11T02:15:20+11:00",
    );
    assert_eq!(p.previous.unwrap().end_ms, ms("2026-10-04T02:45:20+11:00"));
    assert!(p.adjustments.nonexistent_time_shifted);
    let p = plan(
        StatisticsPreset::Today,
        "Pacific/Apia",
        "2011-12-31T12:30:00+14:00",
    );
    assert_eq!(p.previous, None);
    assert_eq!(
        p.previous_unavailable,
        Some(ComparisonPreviousUnavailable::EmptyCalendarPeriod)
    );
    assert!(p.adjustments.nonexistent_time_shifted && p.adjustments.end_clamped_to_period);
}

#[test]
fn month_end_is_clamped_to_previous_period_end_with_truthful_lengths() {
    let p = plan(StatisticsPreset::ThisMonth, "UTC", "2026-03-31T12:00:00Z");
    previous(&p, "2026-02-01T00:00:00Z", "2026-03-01T00:00:00Z");
    assert!(p.adjustments.end_clamped_to_period && p.adjustments.length_differs);
    let p = plan(StatisticsPreset::ThisMonth, "UTC", "2024-03-29T12:00:00Z");
    previous(&p, "2024-02-01T00:00:00Z", "2024-02-29T12:00:00Z");
    assert!(!p.adjustments.end_clamped_to_period);
    let p = plan(StatisticsPreset::ThisMonth, "UTC", "2024-03-30T12:00:00Z");
    previous(&p, "2024-02-01T00:00:00Z", "2024-03-01T00:00:00Z");
    assert!(p.adjustments.end_clamped_to_period);
}

#[test]
fn complete_month_and_year_boundary_compare_complete_prior_month() {
    let p = plan(StatisticsPreset::LastMonth, "UTC", "2024-03-15T12:00:00Z");
    previous(&p, "2024-01-01T00:00:00Z", "2024-02-01T00:00:00Z");
    assert!(p.adjustments.length_differs);
    let p = plan(
        StatisticsPreset::ThisMonth,
        "Asia/Shanghai",
        "2026-01-15T12:00:00+08:00",
    );
    previous(&p, "2025-12-01T00:00:00+08:00", "2025-12-15T12:00:00+08:00");
}

#[test]
fn custom_comparison_is_absolute_equal_length_across_dst() {
    let current = StatisticsRange {
        start_ms: ms("2026-03-08T00:00:00-05:00"),
        end_ms: ms("2026-03-09T00:00:00-04:00"),
    };
    let p = OperationsComparisonPlan::for_custom(
        current,
        zone("America/New_York"),
        current.end_ms,
        selection(),
    )
    .unwrap();
    assert_eq!(p.previous.unwrap().span_ms(), 23 * 3_600_000);
    assert_eq!(p.previous.unwrap().end_ms, current.start_ms);
    assert_eq!(
        p.previous.unwrap().start_ms,
        ms("2026-03-07T01:00:00-05:00")
    );
    assert_eq!(p.adjustments, ComparisonAdjustments::default());
}

#[test]
fn custom_local_gap_and_ambiguity_remain_strict_user_input_errors() {
    let timezone = zone("America/New_York");
    let snapshot = ms("2026-12-01T00:00:00Z");
    assert!(matches!(
        OperationsComparisonPlan::for_custom_local(
            timezone,
            "2026-03-08T02:30:00",
            None,
            "2026-03-09T03:00:00",
            None,
            snapshot,
            selection()
        ),
        Err(ComparisonError::Time(
            StatisticsTimeError::NonexistentLocalDateTime(_)
        ))
    ));
    assert!(matches!(
        OperationsComparisonPlan::for_custom_local(
            timezone,
            "2026-11-01T01:30:00",
            None,
            "2026-11-02T03:00:00",
            None,
            snapshot,
            selection()
        ),
        Err(ComparisonError::Time(
            StatisticsTimeError::AmbiguousLocalDateTime { .. }
        ))
    ));
    assert!(
        OperationsComparisonPlan::for_custom_local(
            timezone,
            "2026-11-01T01:30:00",
            Some(-5 * 3600),
            "2026-11-02T03:00:00",
            None,
            snapshot,
            selection()
        )
        .is_ok()
    );
    assert!(matches!(
        OperationsComparisonPlan::for_custom_local(
            timezone,
            "2026-11-01T01:30:00",
            Some(0),
            "2026-11-02T03:00:00",
            None,
            snapshot,
            selection()
        ),
        Err(ComparisonError::Time(StatisticsTimeError::InvalidOffset(_)))
    ));
}

#[test]
fn both_series_use_common_coarsened_granularity_under_thousand_point_budget() {
    let end = ms("2026-10-03T00:00:00Z");
    let current = StatisticsRange {
        start_ms: end - 2 * 86_400_000,
        end_ms: end,
    };
    let p = OperationsComparisonPlan::for_custom(current, zone("UTC"), end, selection()).unwrap();
    assert_eq!(p.granularity, StatisticsGranularity::Hour);
    assert_eq!(p.current_buckets.len() + p.previous_buckets.len(), 96);
    for days in [1, 2, 7, 14, 30, 366, 1827] {
        let current = StatisticsRange {
            start_ms: end - days * 86_400_000,
            end_ms: end,
        };
        let p = OperationsComparisonPlan::for_custom(
            current,
            zone("America/New_York"),
            end,
            selection(),
        )
        .unwrap();
        assert!(p.current_buckets.len() + p.previous_buckets.len() <= 1000);
        for (range, buckets) in [
            (Some(p.current), &p.current_buckets),
            (p.previous, &p.previous_buckets),
        ] {
            let range = range.unwrap();
            assert_eq!(buckets.first().unwrap().start_ms, range.start_ms);
            assert_eq!(buckets.last().unwrap().end_ms, range.end_ms);
            assert!(buckets.windows(2).all(|v| v[0].end_ms == v[1].start_ms));
        }
    }
}

#[test]
fn calendar_ranges_never_overlap_current_or_generate_future_endpoints() {
    for (timezone, now) in [
        ("UTC", "2026-10-03T12:00:00Z"),
        ("America/New_York", "2026-03-08T12:00:00-04:00"),
        ("Australia/Lord_Howe", "2026-10-04T12:00:00+11:00"),
    ] {
        for preset in [
            StatisticsPreset::Today,
            StatisticsPreset::Yesterday,
            StatisticsPreset::ThisWeek,
            StatisticsPreset::LastSevenDays,
            StatisticsPreset::LastThirtyDays,
            StatisticsPreset::ThisMonth,
            StatisticsPreset::LastMonth,
        ] {
            let p = plan(preset, timezone, now);
            assert!(p.current.end_ms <= ms(now));
            let old = p.previous.unwrap();
            assert!(old.start_ms < old.end_ms && old.end_ms <= p.current.start_ms);
            assert!(p.current_buckets.len() + p.previous_buckets.len() <= 1000);
        }
    }
}

#[test]
fn no_pre_epoch_baseline_is_reported_without_constructing_negative_query_bounds() {
    let p = OperationsComparisonPlan::for_custom(
        StatisticsRange {
            start_ms: 0,
            end_ms: 1000,
        },
        zone("UTC"),
        1000,
        selection(),
    )
    .unwrap();
    assert_eq!(p.previous, None);
    assert_eq!(
        p.previous_unavailable,
        Some(ComparisonPreviousUnavailable::BeforeEpoch)
    );
    assert!(p.previous_buckets.is_empty());
    let coverage = assess_comparison_coverage(&p, complete(), complete());
    assert!(!coverage.comparable);
    assert!(
        coverage
            .reasons
            .contains(&ComparisonCoverageReason::PreviousUnavailable)
    );
}

#[test]
fn filters_and_money_view_are_single_shared_selection_in_both_periods() {
    let mut selected = selection();
    selected.filters.user_id = Some(1);
    selected.filters.api_key_id = Some(2);
    selected.filters.provider_id = Some(3);
    selected.filters.physical_model_id = Some(4);
    let p = OperationsComparisonPlan::for_preset(
        StatisticsPreset::Today,
        zone("UTC"),
        ms("2026-10-03T12:00:00Z"),
        selected,
    )
    .unwrap();
    assert_eq!(p.selection, selected);
    selected.view = OperationsView::Component;
    selected.money_metric = OperationsMoneyMetric::WalletDebit;
    assert!(matches!(
        OperationsComparisonPlan::for_preset(
            StatisticsPreset::Today,
            zone("UTC"),
            ms("2026-10-03T12:00:00Z"),
            selected
        ),
        Err(ComparisonError::Selection(
            OperationsError::ComponentWalletDebit
        ))
    ));
}

#[test]
fn retention_projection_and_definition_gaps_prevent_business_decline_claims() {
    let p = plan(StatisticsPreset::Today, "UTC", "2026-10-03T12:00:00Z");
    for mode in 0..8 {
        let mut prior = complete();
        let expected = match mode {
            0 => {
                prior.retained_from_ms = Some(p.previous.unwrap().start_ms + 1);
                ComparisonCoverageReason::RetainedHistoryMissing
            }
            1 => {
                prior.projected_from_ms = None;
                ComparisonCoverageReason::ProjectionMissing
            }
            2 => {
                prior.projected_through_ms = Some(p.previous.unwrap().end_ms - 1);
                ComparisonCoverageReason::ProjectionMissing
            }
            3 => {
                prior.state = ComparisonProjectionState::Building;
                ComparisonCoverageReason::Building
            }
            4 => {
                prior.state = ComparisonProjectionState::Lagging;
                ComparisonCoverageReason::Lagging
            }
            5 => {
                prior.definition = None;
                ComparisonCoverageReason::DefinitionUnknown
            }
            6 => {
                prior.definition.as_mut().unwrap().histogram_version += 1;
                ComparisonCoverageReason::DefinitionMismatch
            }
            _ => {
                prior.definition.as_mut().unwrap().statistics_epoch += 1;
                ComparisonCoverageReason::DefinitionMismatch
            }
        };
        let coverage = assess_comparison_coverage(&p, complete(), prior);
        assert!(!coverage.comparable);
        assert!(coverage.reasons.contains(&expected));
        let change = comparison_change(Some(0), Some(100), &coverage);
        assert_eq!(change.absolute, None);
        assert_eq!(
            change.unavailable,
            Some(ComparisonChangeUnavailable::IncompleteCoverage)
        );
    }
}

#[test]
fn zero_baselines_missing_samples_and_wide_ratios_are_finite_and_exact() {
    let p = plan(StatisticsPreset::Today, "UTC", "2026-10-03T12:00:00Z");
    let coverage = assess_comparison_coverage(&p, complete(), complete());
    assert!(coverage.comparable);
    for current in [0, 100, u128::MAX] {
        let change = comparison_change(Some(current), Some(0), &coverage);
        assert_eq!(change.relative, None);
        assert_eq!(change.absolute.unwrap().magnitude, current);
        assert_eq!(
            change.unavailable,
            Some(ComparisonChangeUnavailable::ZeroBaseline)
        );
    }
    let change = comparison_change(Some(u128::MAX), Some(1), &coverage);
    assert_eq!(change.relative.unwrap().change.magnitude, u128::MAX - 1);
    assert_eq!(change.relative.unwrap().baseline, 1);
    let decrease = comparison_change(Some(1), Some(100), &coverage);
    assert_eq!(
        decrease.absolute,
        Some(SignedComparisonValue {
            negative: true,
            magnitude: 99
        })
    );
    assert_eq!(
        comparison_change(None, Some(100), &coverage).unavailable,
        Some(ComparisonChangeUnavailable::MissingMetric)
    );
    assert_eq!(
        comparison_change(Some(100), None, &coverage).unavailable,
        Some(ComparisonChangeUnavailable::MissingMetric)
    );
}

#[test]
fn existing_future_empty_and_maximum_range_guards_remain_enforced() {
    let now = ms("2026-10-03T00:00:00Z");
    for (current, expected) in [
        (
            StatisticsRange {
                start_ms: now - 1000,
                end_ms: now + 1,
            },
            StatisticsTimeError::FutureEnd,
        ),
        (
            StatisticsRange {
                start_ms: now,
                end_ms: now,
            },
            StatisticsTimeError::InvalidBounds,
        ),
        (
            StatisticsRange {
                start_ms: now - 1828 * 86_400_000,
                end_ms: now,
            },
            StatisticsTimeError::RangeTooLarge,
        ),
    ] {
        assert!(
            matches!(OperationsComparisonPlan::for_custom(current,zone("UTC"),now,selection()),Err(ComparisonError::Time(error)) if error==expected)
        );
    }
}

#[test]
fn partial_hour_gap_accepts_valid_range_start_and_keeps_buckets_contiguous() {
    let start = ms("2026-10-04T02:45:00+11:00");
    let end = ms("2026-10-07T02:45:00+11:00");
    let p = OperationsComparisonPlan::for_custom(
        StatisticsRange {
            start_ms: start,
            end_ms: end,
        },
        zone("Australia/Lord_Howe"),
        end,
        selection(),
    )
    .unwrap();
    assert_eq!(p.granularity, StatisticsGranularity::Hour);
    assert_eq!(p.current_buckets.first().unwrap().start_ms, start);
    assert_eq!(
        p.current_buckets.first().unwrap().end_ms,
        ms("2026-10-04T03:30:00+11:00")
    );
    assert!(p.current_buckets.first().unwrap().partial_start);
    assert!(
        p.current_buckets
            .windows(2)
            .all(|v| v[0].end_ms == v[1].start_ms)
    );
}

#[test]
fn mutually_matching_future_quality_definitions_are_still_unrecognized() {
    let p = plan(StatisticsPreset::Today, "UTC", "2026-10-03T12:00:00Z");
    let mut future = complete();
    future.definition.as_mut().unwrap().quality_version = 99;
    let assessment = assess_comparison_coverage(&p, future, future);
    assert!(!assessment.comparable);
    assert!(
        assessment
            .reasons
            .contains(&ComparisonCoverageReason::DefinitionUnknown)
    );
    assert_eq!(
        comparison_change(Some(0), Some(100), &assessment).absolute,
        None
    );
}
