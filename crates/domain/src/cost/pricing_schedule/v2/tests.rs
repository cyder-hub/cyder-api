use super::super::{
    BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingScheduleDeleteReferencesV1,
    PricingSchedulePayloadV1,
};
use super::*;
fn workday_payload() -> PricingSchedulePayloadV1 {
    PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "work".into(),
            name: "Work".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    }
}
fn validated(payload: PricingSchedulePayloadV1) -> ValidatedPricingScheduleV1 {
    ValidatedPricingScheduleV1::try_new(payload).unwrap()
}
fn empty_aggregate() -> PricingScheduleAggregateV2 {
    PricingScheduleAggregateV2 {
        root: PricingScheduleRootV2 {
            id: 1,
            name: "Shared hours".into(),
            description: None,
            revision: 0,
            created_at: 100,
            updated_at: 100,
            archived_at: None,
        },
        versions: vec![],
    }
}

fn published(aggregate: &mut PricingScheduleAggregateV2, id: i64, effective_from: i64, now: i64) {
    let PricingScheduleVersionPlanV2::Create {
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
    let PricingScheduleCancellationPlanV2::Cancel {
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
    assert_eq!(aggregate.versions[2].id, 12);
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

#[test]
fn current_name_is_exact_after_trim_and_archive_blocks_cancel_without_changing_effective_choice() {
    assert_eq!(
        normalize_schedule_name("  Mixed Case  ").unwrap(),
        "Mixed Case"
    );
    assert_ne!(
        normalize_schedule_name("Mixed Case").unwrap(),
        normalize_schedule_name("mixed case").unwrap()
    );
    assert!(normalize_schedule_name("\n ").is_err());
    assert!(normalize_schedule_name("bad\u{0000}name").is_err());
    let mut aggregate = empty_aggregate();
    published(&mut aggregate, 900, 200, 100);
    published(&mut aggregate, 100, 400, 250);
    assert_eq!(aggregate.effective_version(300).unwrap().id, 900);
    assert_eq!(aggregate.future_version(300).unwrap().id, 100);
    assert_eq!(aggregate.editing_base(300).unwrap().id, 900);
    assert_eq!(aggregate.editing_base(50).unwrap().id, 900);
    aggregate.root.archived_at = Some(300);
    aggregate.root.updated_at = 300;
    assert_eq!(
        aggregate.plan_cancel(2, 100, 300, "stop".into()),
        Err(PricingScheduleError::Archived)
    );
    assert_eq!(aggregate.effective_version(400).unwrap().id, 100);
}

#[test]
fn future_payload_digest_schema_and_ownership_cannot_be_forged() {
    let mut aggregate = empty_aggregate();
    published(&mut aggregate, 900, 200, 100);
    for case in 0..6 {
        let mut changed = aggregate.clone();
        let version = &mut changed.versions[0];
        match case {
            0 => version.schedule_id = 2,
            1 => version.schema_version = 2,
            2 => version.canonical_payload = "{}".into(),
            3 => version.payload_digest = ContentDigest::try_from_slice(&[9; 32]).unwrap(),
            4 => version.cancelled_at = Some(200),
            5 => {
                let duplicate = version.clone();
                changed.versions.push(duplicate);
            }
            _ => unreachable!(),
        };
        assert!(changed.validate(200).is_err(), "case {case}");
    }
    aggregate.root.revision = i64::MAX - 1;
    assert!(
        aggregate
            .plan_version(i64::MAX - 1, 100, 400, validated(workday_payload()), 250)
            .is_ok()
    );
    aggregate.root.revision = i64::MAX;
    assert_eq!(
        aggregate.plan_version(i64::MAX, 100, 400, validated(workday_payload()), 250),
        Err(PricingScheduleError::Overflow)
    );
}
