use super::*;

#[test]
fn preset_has_exact_ecb_legs_and_no_external_or_manual_metadata() {
    let candidate = FxFactCandidate::preset();
    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let ecb = FxFactCandidate::ecb(date, ratio(10907, 10000), date, ratio(72691, 10000)).unwrap();
    assert_eq!(candidate.ratio(), ecb.ratio());
    assert_eq!(candidate.source(), FxSource::Preset);
    assert!(!candidate.same_business_content(&ecb));
    assert_eq!(
        FxFactCandidate::from_storage(candidate.ratio(), FxSource::Preset, None, None).unwrap(),
        candidate
    );
    assert!(
        FxFactCandidate::from_storage(candidate.ratio(), FxSource::Preset, Some(date), None)
            .is_err()
    );
    assert!(
        FxFactCandidate::from_storage(
            candidate.ratio(),
            FxSource::Preset,
            None,
            Some("manual reason")
        )
        .is_err()
    );
    assert!(FxFactCandidate::from_storage(ratio(7, 1), FxSource::Preset, None, None).is_err());
}
use crate::cost::rating::FrozenRequestFx;
use crate::request_evidence::facts::FactId;
use crate::{
    cost::rate_card::CurrencyCode,
    fx::{FxRatio, FxRatioError},
    system_setting::{SystemSetting, SystemSettingError, SystemSettingKey, SystemSettingValue},
};
use chrono::NaiveDate;

const NOW: i64 = 1_792_454_400_000;
fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, day).unwrap()
}
fn ratio(n: i64, d: i64) -> FxRatio {
    FxRatio::try_new(n, d).unwrap()
}
fn ecb(n: i64, d: i64, day: u32) -> FxFactCandidate {
    FxFactCandidate::ecb(date(day), ratio(1, 1), date(day), ratio(n, d)).unwrap()
}
fn manual(n: i64, d: i64, reason: Option<&str>) -> FxFactCandidate {
    FxFactCandidate::manual(ratio(n, d), reason).unwrap()
}
fn fact(id: i64, candidate: FxFactCandidate) -> FxRateFact {
    FxRateFact::try_new(id, candidate, NOW).unwrap()
}
fn state(enabled: bool, revision: i64, current: Option<FxRateFact>) -> FxControlState {
    FxControlState::try_new(
        SystemSetting::decode(
            SystemSettingKey::FxAutomaticEnabled,
            if enabled { "true" } else { "false" },
            revision,
            NOW,
        )
        .unwrap(),
        current,
    )
    .unwrap()
}
fn apply(current: &FxControlState, plan: &FxMutationPlan, id: i64) -> FxControlState {
    let fact = match plan.fact_change() {
        FxFactChange::Keep => current.current().cloned(),
        FxFactChange::Append(draft) => Some(draft.materialize(id).unwrap()),
    };
    FxControlState::try_new(plan.setting(), fact).unwrap()
}
fn publication(decision: FxAutomaticDecision) -> FxMutationPlan {
    match decision {
        FxAutomaticDecision::Publish(plan) => plan,
        FxAutomaticDecision::Discard => panic!("expected an accepted automatic result"),
    }
}

#[test]
fn ecb_uses_only_two_same_date_legs_without_intermediate_rounding() {
    let candidate = FxFactCandidate::ecb(date(19), ratio(5, 4), date(19), ratio(35, 4)).unwrap();
    assert_eq!(candidate.ratio(), ratio(7, 1));
    assert_eq!(candidate.source(), FxSource::Ecb);
    assert_eq!(candidate.provider_date(), Some(date(19)));
    assert_eq!(candidate.manual_reason(), None);
    assert!(FxFactCandidate::ecb(date(18), ratio(5, 4), date(19), ratio(35, 4)).is_err());
    assert_eq!(
        FxFactCandidate::ecb(date(19), ratio(1, i64::MAX), date(19), ratio(i64::MAX, 1)),
        Err(FxError::Ratio(FxRatioError::ArithmeticOverflow))
    );
}

#[test]
fn one_fact_handles_forward_reciprocal_identity_and_final_half_up() {
    let f = fact(1, manual(3, 2, None));
    let usd = CurrencyCode::parse("USD").unwrap();
    let cny = CurrencyCode::parse("CNY").unwrap();
    assert_eq!(f.ratio_for(&usd, &cny).unwrap().convert_picos(1), Ok(2));
    assert_eq!(f.ratio_for(&cny, &usd).unwrap().convert_picos(2), Ok(1));
    assert_eq!(f.ratio_for(&cny, &usd).unwrap().convert_picos(3), Ok(2));
    for c in [&usd, &cny] {
        assert_eq!(
            f.ratio_for(c, c).unwrap().convert_picos(i64::MAX),
            Ok(i64::MAX)
        );
    }
    let eur = CurrencyCode::parse("EUR").unwrap();
    assert!(f.ratio_for(&eur, &eur).is_err());
    assert!(f.ratio_for(&usd, &eur).is_err());
    assert_eq!(f.base_currency(), "USD");
    assert_eq!(f.quote_currency(), "CNY");
    assert_eq!(f.id(), 1); // No inverse fact identity is allocated.
}

#[test]
fn manual_reason_is_optional_normalized_and_bounded_by_unicode_characters() {
    assert_eq!(manual(7, 1, None), manual(14, 2, Some(" \n ")));
    assert_eq!(
        manual(7, 1, Some("  调整\n说明  ")).manual_reason(),
        Some("调整\n说明")
    );
    assert!(FxFactCandidate::manual(ratio(7, 1), Some(&"汇".repeat(500))).is_ok());
    assert!(FxFactCandidate::manual(ratio(7, 1), Some(&"汇".repeat(501))).is_err());
    assert!(FxFactCandidate::manual(ratio(7, 1), Some("a\0b")).is_err());
}

#[test]
fn storage_source_metadata_cannot_inject_preset_inverse_or_uncanonical_reason() {
    assert!(FxFactCandidate::from_storage(ratio(7, 1), FxSource::Ecb, None, None).is_err());
    assert!(
        FxFactCandidate::from_storage(ratio(7, 1), FxSource::Ecb, Some(date(19)), Some("reason"))
            .is_err()
    );
    assert!(
        FxFactCandidate::from_storage(ratio(7, 1), FxSource::Manual, Some(date(19)), None).is_err()
    );
    for reason in ["", " ", " reason "] {
        assert!(
            FxFactCandidate::from_storage(ratio(7, 1), FxSource::Manual, None, Some(reason))
                .is_err()
        );
    }
}

#[test]
fn new_installation_has_default_enabled_revision_zero_and_no_initial_fact() {
    let initial = FxControlState::new_installation(NOW).unwrap();
    assert!(initial.automatic_enabled());
    assert_eq!(initial.pair(), FxStatePair::try_new(0, None).unwrap());
    assert!(initial.current().is_none());
    let disabled =
        SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(false), NOW).unwrap();
    assert_eq!(disabled.revision(), 0); // Preserving a migrated bool doesn't copy old FX revision.
    assert!(
        !FxControlState::try_new(disabled, None)
            .unwrap()
            .automatic_enabled()
    );
    let wrong =
        SystemSetting::initialize(SystemSettingValue::UserDefaultGroupId(None), NOW).unwrap();
    assert_eq!(
        FxControlState::try_new(wrong, None),
        Err(SystemSettingError::WrongKind.into())
    );
    assert!(FxStatePair::try_new(-1, None).is_err());
    assert!(FxStatePair::try_new(0, Some(0)).is_err());
}

#[test]
fn initialized_fact_freezes_into_request_without_using_provider_date_as_adoption_time() {
    let f = fact(73, ecb(7, 1, 18));
    assert_eq!(f.effective_at(), NOW);
    assert!(!f.is_effective_at(NOW - 1));
    assert!(f.is_effective_at(NOW));
    let frozen = FrozenRequestFx::from_fact(&f, NOW).unwrap();
    assert_eq!(
        frozen,
        FrozenRequestFx::try_new(FactId::try_new(73).unwrap(), ratio(7, 1), NOW).unwrap()
    );
    assert!(FrozenRequestFx::from_fact(&f, NOW - 1).is_err());
    assert!(FrozenRequestFx::from_fact(&f, i64::MAX).is_err());
    assert!(FxRateFact::try_new(0, ecb(7, 1, 18), NOW).is_err());
    assert!(FxRateFact::try_new(1, ecb(7, 1, 18), -1).is_err());
}

#[test]
fn automatic_same_normalized_value_reuses_identity_and_original_source_time() {
    let current = state(true, 4, Some(fact(10, ecb(7, 1, 18))));
    let attempt = current.begin_automatic().unwrap();
    let plan = publication(
        current
            .plan_automatic(attempt, ecb(14, 2, 19), NOW + 9)
            .unwrap(),
    );
    assert_eq!(plan.fact_change(), &FxFactChange::Keep);
    assert_eq!(plan.setting(), current.setting());
    let next = apply(&current, &plan, 999);
    assert_eq!(next, current);
    assert_eq!(
        next.current().unwrap().candidate().provider_date(),
        Some(date(18))
    );
    assert_eq!(next.current().unwrap().effective_at(), NOW);
}

#[test]
fn automatic_a_b_a_always_appends_again_without_switch_revision_changes() {
    let a = state(true, 4, Some(fact(10, ecb(7, 1, 18))));
    let plan_b = publication(
        a.plan_automatic(a.begin_automatic().unwrap(), ecb(8, 1, 19), NOW + 1)
            .unwrap(),
    );
    let b = apply(&a, &plan_b, 11);
    let plan_a = publication(
        b.plan_automatic(b.begin_automatic().unwrap(), ecb(7, 1, 19), NOW + 2)
            .unwrap(),
    );
    let again = apply(&b, &plan_a, 12);
    assert_eq!(again.current().unwrap().id(), 12);
    assert_eq!(again.current().unwrap().candidate().ratio(), ratio(7, 1));
    assert_eq!(again.current().unwrap().effective_at(), NOW + 2);
    assert_eq!(again.setting(), a.setting());
    assert_ne!(a.pair(), again.pair());
}

#[test]
fn source_change_creates_new_fact_even_with_equal_ratio() {
    let a = state(true, 2, Some(fact(10, ecb(7, 1, 18))));
    let manual_plan = a
        .plan_manual(a.pair(), manual(14, 2, None), NOW + 1)
        .unwrap();
    let b = apply(&a, &manual_plan, 11);
    assert_eq!(b.current().unwrap().candidate().source(), FxSource::Manual);
    assert_eq!(b.setting().revision(), 3);
    assert!(!b.automatic_enabled());
    let enabled = apply(&b, &b.plan_toggle(b.pair(), true, NOW + 2).unwrap(), 0);
    let auto = publication(
        enabled
            .plan_automatic(enabled.begin_automatic().unwrap(), ecb(7, 1, 19), NOW + 3)
            .unwrap(),
    );
    let c = apply(&enabled, &auto, 12);
    assert_eq!(c.current().unwrap().candidate().source(), FxSource::Ecb);
    assert_eq!(c.current().unwrap().id(), 12);
    assert_eq!(c.setting(), enabled.setting());
}

#[test]
fn manual_reason_only_change_is_fact_only_even_at_max_switch_revision() {
    let a = state(false, i64::MAX, Some(fact(10, manual(7, 1, Some("old")))));
    let plan = a
        .plan_manual(a.pair(), manual(7, 1, Some(" new ")), NOW + 1)
        .unwrap();
    let b = apply(&a, &plan, 11);
    assert_eq!(b.setting(), a.setting());
    assert_eq!(
        b.current().unwrap().candidate().manual_reason(),
        Some("new")
    );
    let blank = b
        .plan_manual(b.pair(), manual(7, 1, None), NOW + 2)
        .unwrap();
    assert_eq!(
        apply(&b, &blank, 12)
            .current()
            .unwrap()
            .candidate()
            .manual_reason(),
        None
    );
}

#[test]
fn full_manual_target_is_idempotent_before_pair_validation() {
    let a = state(false, 8, Some(fact(10, manual(7, 1, Some("reason")))));
    let stale = FxStatePair::try_new(0, None).unwrap();
    let plan = a
        .plan_manual(stale, manual(14, 2, Some(" reason ")), NOW - 1)
        .unwrap();
    assert_eq!(plan.fact_change(), &FxFactChange::Keep);
    assert_eq!(plan.setting(), a.setting());
    assert_eq!(apply(&a, &plan, 999), a);
    assert!(!plan.refresh_immediately());
}

#[test]
fn same_manual_fact_with_enabled_switch_still_requires_pair_and_disables_only() {
    let a = state(true, 4, Some(fact(10, manual(7, 1, None))));
    assert_eq!(
        a.plan_manual(
            FxStatePair::try_new(3, Some(10)).unwrap(),
            manual(7, 1, None),
            NOW + 1
        ),
        Err(FxError::StateConflict)
    );
    let plan = a
        .plan_manual(a.pair(), manual(7, 1, None), NOW + 1)
        .unwrap();
    assert_eq!(plan.fact_change(), &FxFactChange::Keep);
    let b = apply(&a, &plan, 999);
    assert_eq!(b.current(), a.current());
    assert!(!b.automatic_enabled());
    assert_eq!(b.setting().revision(), 5);
    assert_eq!(b.setting().updated_at(), NOW + 1);
}

#[test]
fn each_pair_dimension_conflicts_without_overwriting_new_state() {
    let a = state(false, 4, Some(fact(10, manual(7, 1, None))));
    for expected in [
        FxStatePair::try_new(3, Some(10)).unwrap(),
        FxStatePair::try_new(4, Some(9)).unwrap(),
        FxStatePair::try_new(4, None).unwrap(),
    ] {
        assert_eq!(
            a.plan_manual(expected, manual(8, 1, None), NOW + 1),
            Err(FxError::StateConflict)
        );
        assert_eq!(
            a.plan_toggle(expected, true, NOW + 1),
            Err(FxError::StateConflict)
        );
    }
}

#[test]
fn null_initial_pair_supports_one_winner_and_rejects_competing_manual_target() {
    let a = FxControlState::new_installation(NOW).unwrap();
    let expected = a.pair();
    let plan = a
        .plan_manual(expected, manual(7, 1, None), NOW + 1)
        .unwrap();
    let b = apply(&a, &plan, 1);
    assert_eq!(b.pair(), FxStatePair::try_new(1, Some(1)).unwrap());
    assert_eq!(
        b.plan_manual(expected, manual(8, 1, None), NOW + 2),
        Err(FxError::StateConflict)
    );
    let retry = b
        .plan_manual(expected, manual(7, 1, None), NOW + 2)
        .unwrap();
    assert_eq!(apply(&b, &retry, 2), b);
}

#[test]
fn enable_triggers_one_refresh_and_already_satisfied_toggle_is_noop() {
    let a = state(false, 4, None);
    let plan = a.plan_toggle(a.pair(), true, NOW + 1).unwrap();
    assert!(plan.refresh_immediately());
    let b = apply(&a, &plan, 0);
    assert_eq!(b.setting().revision(), 5);
    let retry = b.plan_toggle(a.pair(), true, NOW + 2).unwrap();
    assert!(!retry.refresh_immediately());
    assert_eq!(apply(&b, &retry, 0), b);
    let disable = b.plan_toggle(b.pair(), false, NOW + 3).unwrap();
    assert!(!disable.refresh_immediately());
    let c = apply(&b, &disable, 0);
    assert_eq!(c.begin_automatic(), Err(FxError::AutomaticDisabled));
}

#[test]
fn switch_revision_exhaustion_rejects_real_change_but_not_noop_or_fact_only() {
    let enabled = state(true, i64::MAX, None);
    assert_eq!(
        enabled.plan_toggle(enabled.pair(), false, NOW + 1),
        Err(SystemSettingError::Overflow.into())
    );
    assert_eq!(
        enabled.plan_manual(enabled.pair(), manual(7, 1, None), NOW + 1),
        Err(SystemSettingError::Overflow.into())
    );
    let auto = publication(
        enabled
            .plan_automatic(enabled.begin_automatic().unwrap(), ecb(7, 1, 19), NOW + 1)
            .unwrap(),
    );
    assert_eq!(apply(&enabled, &auto, 1).setting(), enabled.setting());
    let disabled = state(false, i64::MAX, Some(fact(10, manual(7, 1, None))));
    assert!(
        disabled
            .plan_manual(disabled.pair(), manual(7, 1, None), NOW + 1)
            .is_ok()
    );
}

#[test]
fn manual_change_or_toggle_off_then_on_discards_captured_auto_result() {
    let a = state(true, 4, Some(fact(10, ecb(7, 1, 18))));
    let attempt = a.begin_automatic().unwrap();
    let manual_state = apply(
        &a,
        &a.plan_manual(a.pair(), manual(8, 1, None), NOW + 1)
            .unwrap(),
        11,
    );
    assert_eq!(
        manual_state.plan_automatic(attempt, ecb(9, 1, 19), NOW + 2),
        Ok(FxAutomaticDecision::Discard)
    );
    let off = apply(&a, &a.plan_toggle(a.pair(), false, NOW + 1).unwrap(), 0);
    assert_eq!(
        off.plan_automatic(attempt, ecb(7, 1, 19), NOW + 2),
        Ok(FxAutomaticDecision::Discard)
    );
    let on = apply(
        &off,
        &off.plan_toggle(off.pair(), true, NOW + 2).unwrap(),
        0,
    );
    assert_eq!(on.current(), a.current());
    assert_eq!(on.setting().revision(), 6);
    assert_eq!(
        on.plan_automatic(attempt, ecb(7, 1, 19), NOW + 3),
        Ok(FxAutomaticDecision::Discard)
    );
}

#[test]
fn concurrent_auto_publish_changes_fact_id_even_when_revision_is_unchanged() {
    let a = FxControlState::new_installation(NOW).unwrap();
    let attempt = a.begin_automatic().unwrap();
    assert_eq!(attempt.pair().current_fact_id(), None);
    let p = publication(a.plan_automatic(attempt, ecb(7, 1, 19), NOW + 1).unwrap());
    let b = apply(&a, &p, 1);
    assert_eq!(b.pair().revision(), 0);
    assert_eq!(
        b.plan_automatic(attempt, ecb(8, 1, 19), NOW + 2),
        Ok(FxAutomaticDecision::Discard)
    );
    assert_eq!(
        b.plan_automatic(attempt, ecb(7, 1, 19), NOW + 2),
        Ok(FxAutomaticDecision::Discard)
    );
}

#[test]
fn adoption_time_and_equal_time_identity_must_preserve_latest_order() {
    let a = state(false, 1, Some(fact(10, manual(7, 1, None))));
    assert!(
        a.plan_manual(a.pair(), manual(8, 1, None), NOW - 1)
            .is_err()
    );
    let plan = a.plan_manual(a.pair(), manual(8, 1, None), NOW).unwrap();
    let FxFactChange::Append(draft) = plan.fact_change() else {
        panic!()
    };
    assert!(draft.materialize(0).is_err());
    assert!(draft.materialize(9).is_err());
    assert!(draft.materialize(10).is_err());
    assert_eq!(draft.materialize(11).unwrap().effective_at(), NOW);
}

#[test]
fn source_specific_entry_points_reject_the_other_kind() {
    let a = FxControlState::new_installation(NOW).unwrap();
    assert!(a.plan_manual(a.pair(), ecb(7, 1, 19), NOW + 1).is_err());
    assert!(
        a.plan_automatic(a.begin_automatic().unwrap(), manual(7, 1, None), NOW + 1)
            .is_err()
    );
}

#[test]
fn refresh_failure_retains_prior_success_and_never_changes_a_fact() {
    let current = fact(10, ecb(7, 1, 18));
    let mut status = FxRefreshStatus::default();
    assert_eq!(status.last_attempt_at(), None);
    assert_eq!(status.last_success_at(), None);
    assert_eq!(status.last_error_code(), None);
    status.begin(NOW + 1).unwrap();
    status.succeeded(NOW + 2).unwrap();
    status.begin(NOW + 3).unwrap();
    status
        .failed(NOW + 4, FxRefreshErrorCode::FetchTimeout)
        .unwrap();
    assert_eq!(status.last_attempt_at(), Some(NOW + 3));
    assert_eq!(status.last_success_at(), Some(NOW + 2));
    assert_eq!(status.last_error_code().unwrap().as_str(), "FETCH_TIMEOUT");
    assert_eq!(current.effective_at(), NOW);
    assert_eq!(current.id(), 10);
    status.begin(NOW + 5).unwrap();
    status.succeeded(NOW + 6).unwrap(); // Also used when a valid same-value fetch reuses the fact.
    assert_eq!(status.last_success_at(), Some(NOW + 6));
    assert_eq!(status.last_error_code(), None);
    let restarted = FxRefreshStatus::default();
    assert_eq!(restarted.last_attempt_at(), None);
    assert_eq!(restarted.last_success_at(), None);
    assert_eq!(restarted.last_error_code(), None);
}

#[test]
fn refresh_discard_does_not_claim_success_or_replace_previous_error() {
    let mut status = FxRefreshStatus::default();
    status.begin(NOW).unwrap();
    status
        .failed(NOW + 1, FxRefreshErrorCode::Persistence)
        .unwrap();
    status.begin(NOW + 2).unwrap();
    status.discarded(NOW + 3).unwrap();
    assert_eq!(status.last_attempt_at(), Some(NOW + 2));
    assert_eq!(status.last_success_at(), None);
    assert_eq!(
        status.last_error_code(),
        Some(FxRefreshErrorCode::Persistence)
    );
}

#[test]
fn refresh_transition_rejects_overlap_unstarted_completion_and_clock_regression() {
    let mut status = FxRefreshStatus::default();
    assert!(status.succeeded(NOW).is_err());
    assert!(status.failed(NOW, FxRefreshErrorCode::ParseRate).is_err());
    assert!(status.discarded(NOW).is_err());
    assert!(status.begin(-1).is_err());
    status.begin(NOW).unwrap();
    assert!(status.begin(NOW + 1).is_err());
    assert!(status.succeeded(NOW - 1).is_err());
    status.succeeded(NOW + 1).unwrap();
    assert!(status.begin(NOW).is_err());
    assert_eq!(status.last_attempt_at(), Some(NOW));
    assert_eq!(status.last_success_at(), Some(NOW + 1));
}

#[test]
fn source_dates_require_the_four_digit_positive_gregorian_year_contract() {
    for year in [0, -1, 10_000] {
        let date = chrono::NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
        assert!(FxFactCandidate::ecb(date, ratio(1, 1), date, ratio(7, 1)).is_err());
        assert!(
            FxFactCandidate::from_storage(ratio(7, 1), FxSource::Ecb, Some(date), None).is_err()
        );
    }
    for year in [1, 9999] {
        let date = chrono::NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
        FxFactCandidate::ecb(date, ratio(1, 1), date, ratio(7, 1)).unwrap();
        FxFactCandidate::from_storage(ratio(7, 1), FxSource::Ecb, Some(date), None).unwrap();
    }
}
