use super::*;
use crate::cost::rate_card::v2::{
    PRICING_V2_SCHEMA_VERSION, PriceBandV2, PriceItemV2, PriceSelectorV2,
};
use crate::cost::rate_card::{ChargeTrigger, CurrencyCode};
use crate::usage::v2::TOKEN_INPUT_STANDARD;

fn profile(amount_picos: i64) -> PriceProfileV2 {
    PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}

fn scheduled(
    schedule_id: i64,
    default_picos: i64,
    alternate_picos: i64,
) -> ValidatedPricingPayloadV3 {
    ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(default_picos),
                alternate_profile: profile(alternate_picos),
                schedule_id,
            }),
        },
    )
    .unwrap()
}

#[test]
fn v3_schedule_reference_is_hashed_without_copying_schedule_rules() {
    let price = scheduled(50, 100, 60);
    assert_eq!(price.schedule_id(), Some(50));
    assert!(price.canonical().contains("\"schedule_id\":50"));
    assert!(!price.canonical().contains("timezone"));
    assert!(!price.canonical().contains("windows"));
    assert_eq!(
        price.selected_profile(Some(false)).unwrap().0,
        SelectedPriceProfileV3::PeriodicDefault
    );
    assert_eq!(
        price.selected_profile(Some(true)).unwrap().0,
        SelectedPriceProfileV3::PeriodicAlternate
    );
    assert_eq!(
        price
            .selected_v2_standard_pricing(Some(false))
            .unwrap()
            .select_price(0, PriceSelectorV2::RequestCount, None, None)
            .unwrap()
            .amount_picos,
        100
    );
    assert_eq!(
        price
            .selected_v2_standard_pricing(Some(true))
            .unwrap()
            .select_price(0, PriceSelectorV2::RequestCount, None, None)
            .unwrap()
            .amount_picos,
        60
    );
    assert_eq!(
        price.selected_profile(None),
        Err(RateCardV3Error::MissingScheduleSelection)
    );
    assert_ne!(price.digest(), scheduled(51, 100, 60).digest());
    assert_eq!(price.digest(), scheduled(50, 100, 60).digest());
    assert!(
        ValidatedPricingPayloadV3::decode(
            BillingScene::Conversation,
            price.canonical(),
            price.digest()
        )
        .is_ok()
    );
    let mut legacy_shape = serde_json::to_value(price.payload()).unwrap();
    legacy_shape["scheduled"]["windows"] = serde_json::json!([]);
    assert!(serde_json::from_value::<PricingPayloadV3>(legacy_shape).is_err());
}

#[test]
fn v3_prices_keep_amount_direction_standard_mode_and_profile_shape() {
    for (default_price, alternate_price) in [(100, 60), (60, 100)] {
        let price = scheduled(50, default_price, alternate_price);
        assert_eq!(
            price
                .selected_v2_standard_pricing(Some(false))
                .unwrap()
                .select_price(0, PriceSelectorV2::RequestCount, None, None)
                .unwrap()
                .amount_picos,
            default_price
        );
        assert_eq!(
            price
                .selected_v2_standard_pricing(Some(true))
                .unwrap()
                .select_price(0, PriceSelectorV2::RequestCount, None, None)
                .unwrap()
                .amount_picos,
            alternate_price
        );
    }
    let standard = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: Some(profile(20)),
            scheduled: None,
        },
    )
    .unwrap();
    assert_eq!(standard.schedule_id(), None);
    assert_eq!(
        standard.selected_profile(None).unwrap().0,
        SelectedPriceProfileV3::Standard
    );
    assert_eq!(
        standard
            .selected_v2_standard_pricing(None)
            .unwrap()
            .select_price(0, PriceSelectorV2::RequestCount, None, None)
            .unwrap()
            .amount_picos,
        20
    );
    assert_eq!(
        standard.selected_profile(Some(false)),
        Err(RateCardV3Error::ScheduleMismatch)
    );
    assert_eq!(
        ValidatedPricingPayloadV3::try_new(
            BillingScene::Conversation,
            PricingPayloadV3 {
                standard: Some(profile(1)),
                scheduled: Some(ScheduledPricingV3 {
                    default_profile: profile(2),
                    alternate_profile: profile(3),
                    schedule_id: 50
                })
            }
        ),
        Err(RateCardV3Error::InvalidPricing)
    );
    assert_eq!(
        ValidatedPricingPayloadV3::try_new(
            BillingScene::Conversation,
            PricingPayloadV3 {
                standard: None,
                scheduled: Some(ScheduledPricingV3 {
                    default_profile: profile(2),
                    alternate_profile: profile(3),
                    schedule_id: 0
                })
            }
        ),
        Err(RateCardV3Error::InvalidSchedule)
    );
    let mut different_shape = profile(3);
    different_shape.base.items[0].unit_price = UnitPriceV2::Flat {
        amount_picos: 3,
        pricing_quantity: 2,
    };
    assert_eq!(
        ValidatedPricingPayloadV3::try_new(
            BillingScene::Conversation,
            PricingPayloadV3 {
                standard: None,
                scheduled: Some(ScheduledPricingV3 {
                    default_profile: profile(2),
                    alternate_profile: different_shape,
                    schedule_id: 50
                })
            }
        ),
        Err(RateCardV3Error::InvalidSchedule)
    );
}

#[test]
fn v3_scheduled_profiles_preserve_tier_shape_and_selected_tier_amount() {
    let tiered = |base_amount, tier_amount| {
        let mut price = profile(base_amount);
        price.tier_basis = Some(TOKEN_INPUT_STANDARD);
        price.tiers = vec![PriceBandV2 {
            min_basis_quantity: 100,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos: tier_amount,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        }];
        price
    };
    let price = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: tiered(10, 8),
                alternate_profile: tiered(6, 4),
                schedule_id: 50,
            }),
        },
    )
    .unwrap();
    for (matched, basis, expected) in [(false, 99, 10), (false, 100, 8), (true, 100, 4)] {
        assert_eq!(
            price
                .selected_v2_standard_pricing(Some(matched))
                .unwrap()
                .select_price(0, PriceSelectorV2::RequestCount, Some(basis), None)
                .unwrap()
                .amount_picos,
            expected
        );
    }
}

#[test]
fn mixed_v2_v3_timeline_keeps_legacy_payload_and_publishes_v3_only() {
    let legacy = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(profile(80)),
            scheduled: None,
        },
    )
    .unwrap();
    let legacy_version = RateCardVersionV2 {
        id: 11,
        rate_card_id: 10,
        version_no: 1,
        effective_from: 100,
        pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
        pricing_payload: legacy.canonical().into(),
        payload_hash: legacy.digest(),
        cancelled_at: None,
        cancellation_reason: None,
        created_at: 50,
    };
    let mut aggregate = RateCardAggregateMixed {
        root: RateCardRootV2 {
            id: 10,
            name_key: "mixed".into(),
            name: "Mixed".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 50,
            updated_at: 50,
        },
        current_version_id: 11,
        versions: vec![RateCardVersionAny::V2(legacy_version.clone())],
    };
    let RateCardVersionPlanV3::Create {
        new_revision,
        version,
        ..
    } = aggregate
        .plan_v3_version(0, 12, 300, scheduled(50, 100, 60), 250)
        .unwrap();
    assert_eq!(new_revision, 1);
    assert_eq!(version.version_no, 2);
    assert_eq!(aggregate.effective_version(299).unwrap().id(), 11);
    aggregate.root.revision = new_revision;
    aggregate.root.updated_at = 250;
    aggregate.current_version_id = 12;
    aggregate.versions.push(RateCardVersionAny::V3(version));
    aggregate.validate(250).unwrap();
    for version in &aggregate.versions {
        version.validate(&aggregate.root).unwrap();
        let mut wrong_owner = aggregate.root.clone();
        wrong_owner.id += 1;
        assert_eq!(
            version.validate(&wrong_owner),
            Err(RateCardV3Error::InvalidTimeline)
        );
        let mut invalid_metadata = aggregate.root.clone();
        invalid_metadata.name.clear();
        assert_eq!(
            version.validate(&invalid_metadata),
            Err(RateCardV3Error::InvalidMetadata)
        );
        let mut corrupt = version.clone();
        match &mut corrupt {
            RateCardVersionAny::V2(value) => value.pricing_payload = "{}".into(),
            RateCardVersionAny::V3(value) => value.pricing_payload = "{}".into(),
        }
        assert!(corrupt.validate(&aggregate.root).is_err());
    }
    assert_eq!(
        aggregate.effective_version(299),
        Some(&RateCardVersionAny::V2(legacy_version.clone()))
    );
    assert_eq!(aggregate.effective_version(300).unwrap().id(), 12);
    assert_eq!(aggregate.versions[0].payload_hash(), legacy.digest());
    assert_eq!(
        aggregate.plan_v3_version(1, 13, 400, scheduled(50, 100, 60), 250),
        Err(RateCardV3Error::FutureVersionExists)
    );
    assert_eq!(
        aggregate.plan_cancel(1, 11, 250, "no".into()),
        Err(RateCardV3Error::CancellationNotAllowed)
    );
    assert!(matches!(
        aggregate.plan_cancel(1, 12, 250, "reschedule".into()),
        Ok(RateCardCancellationPlanMixed::Cancel { .. })
    ));
}
