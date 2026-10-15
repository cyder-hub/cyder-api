use super::*;
use crate::cost::rate_card::{
    ChargeTrigger,
    v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
    v4::{PriceProfileV4, PricingPayloadV4, ScheduledPricingV4, TierModeV4},
};
fn profile(amount: i64) -> PriceProfileV4 {
    PriceProfileV4 {
        tier_mode: TierModeV4::None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos: amount,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}
fn pricing(schedule: Option<i64>) -> ValidatedPricingPayloadV4 {
    ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        schedule,
        PricingPayloadV4 {
            standard: schedule.is_none().then(|| profile(9_007_199_254_740_993)),
            scheduled: schedule.map(|_| ScheduledPricingV4 {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap()
}
fn empty() -> RateCardAggregateV4 {
    RateCardAggregateV4 {
        root: RateCardRootV4 {
            id: 1,
            name_key: "card".into(),
            name: "Card".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            revision: 0,
            archived_at: None,
            created_at: 100,
            updated_at: 100,
        },
        versions: vec![],
    }
}
fn append(a: &mut RateCardAggregateV4, id: i64, effective: i64, now: i64) {
    let RateCardVersionPlanV4::Create {
        new_revision,
        version,
        ..
    } = a
        .plan_version(a.root.revision, id, effective, pricing(None), now)
        .unwrap();
    a.root.revision = new_revision;
    a.root.updated_at = now;
    a.versions.push(version);
}
#[test]
fn effective_time_and_cancel_ignore_ids_and_preserve_archived_future() {
    let mut a = empty();
    append(&mut a, 9000, 200, 100);
    append(&mut a, 100, 400, 250);
    assert!(a.effective_version(199).is_none());
    assert_eq!(a.effective_version(399).unwrap().id, 9000);
    assert_eq!(a.effective_version(400).unwrap().id, 100);
    assert_eq!(a.editing_base(300).unwrap().id, 9000);
    assert!(matches!(
        a.plan_version(2, 10, 500, pricing(None), 300),
        Err(RateCardLifecycleErrorV4::FutureVersionExists)
    ));
    let RateCardCancellationPlanV4::Cancel {
        new_revision,
        cancelled_at,
        reason,
        ..
    } = a.plan_cancel(2, 100, 300, " stop ".into()).unwrap();
    a.versions[1].cancelled_at = Some(cancelled_at);
    a.versions[1].cancellation_reason = Some(reason);
    a.root.revision = new_revision;
    a.root.updated_at = 300;
    assert_eq!(a.effective_version(900).unwrap().id, 9000);
    append(&mut a, 10, 400, 300);
    assert_eq!(a.effective_version(400).unwrap().id, 10);
    a.root.revision = a.validate_archive(4, 350).unwrap();
    a.root.updated_at = 350;
    a.root.archived_at = Some(350);
    assert_eq!(a.effective_version(400).unwrap().id, 10);
    assert!(a.plan_cancel(5, 10, 360, "stop".into()).is_ok());
    assert_eq!(
        a.plan_version(5, 12, 600, pricing(None), 360),
        Err(RateCardLifecycleErrorV4::Archived)
    );
}
#[test]
fn metadata_derivation_cas_and_overflow_are_exact() {
    assert_eq!(
        normalize_rate_card_name(" Card ").unwrap(),
        (" Card ".into(), "card".into())
    );
    assert!(normalize_rate_card_name(" ").is_err());
    let mut a = empty();
    append(&mut a, 10, 200, 100);
    assert_eq!(
        a.plan_version(0, 11, 400, pricing(None), 250),
        Err(RateCardLifecycleErrorV4::RevisionConflict)
    );
    a.root.revision = i64::MAX - 1;
    assert!(
        a.plan_version(i64::MAX - 1, 11, 400, pricing(None), 250)
            .is_ok()
    );
    a.root.revision = i64::MAX;
    assert_eq!(
        a.plan_version(i64::MAX, 11, 400, pricing(None), 250),
        Err(RateCardLifecycleErrorV4::Overflow)
    );
    a.root.revision = 1;
    a.root.name_key = "Bad".into();
    assert_eq!(
        a.validate(200),
        Err(RateCardLifecycleErrorV4::InvalidMetadata)
    );
}
#[test]
fn immutable_content_and_external_schedule_binding_validate_together() {
    let mut a = empty();
    let RateCardVersionPlanV4::Create { version, .. } =
        a.plan_version(0, 10, 200, pricing(Some(50)), 100).unwrap();
    a.versions.push(version);
    a.validate(100).unwrap();
    for mutation in 0..7 {
        let mut b = a.clone();
        let v = &mut b.versions[0];
        match mutation {
            0 => v.rate_card_id = 2,
            1 => v.pricing_schema_version = 3,
            2 => v.schedule_id = Some(51),
            3 => v.schedule_id = None,
            4 => v.payload_hash = ContentDigest::try_from_slice(&[9; 32]).unwrap(),
            5 => v.pricing_payload = "{}".into(),
            6 => v.cancelled_at = Some(200),
            _ => unreachable!(),
        };
        assert!(b.validate(100).is_err(), "mutation {mutation}");
    }
    let mut standard = empty();
    append(&mut standard, 11, 100, 100);
    assert_eq!(
        standard.versions[0]
            .validated_pricing(&standard.root)
            .unwrap()
            .payload()
            .standard
            .as_ref()
            .unwrap()
            .base
            .items[0]
            .unit_price,
        UnitPriceV2::Flat {
            amount_picos: 9_007_199_254_740_993,
            pricing_quantity: 1
        }
    );
}
