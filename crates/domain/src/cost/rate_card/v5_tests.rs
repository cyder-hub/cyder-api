use super::*;
use crate::{
    cost::price_calculation::{
        PriceCalculationCoverage, PriceCalculationImage,
        v5::{PriceCalculationInputV5, calculate_price_v5},
    },
    usage::v2::*,
};
use serde_json::{Value, json};

fn item(selector: PriceSelectorV2, amount_picos: i64) -> PriceItemV5 {
    PriceItemV5 {
        selector,
        unit_price: UnitPriceV5::Flat { amount_picos },
        charge_trigger: (selector == PriceSelectorV2::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
    }
}
fn profile(items: Vec<PriceItemV5>) -> PriceProfileV5 {
    PriceProfileV5 {
        tier_mode: TierModeV5::None,
        base: PriceBandV5 {
            min_basis_quantity: 0,
            items,
        },
        tiers: vec![],
    }
}
fn standard(scene: BillingScene, profile: PriceProfileV5) -> ValidatedPricingPayloadV5 {
    ValidatedPricingPayloadV5::try_new(
        scene,
        None,
        PricingPayloadV5 {
            standard: Some(profile),
            scheduled: None,
        },
    )
    .unwrap()
}
fn known(key: UsageQuantityKey, quantity: u64) -> UsageQuantity {
    UsageQuantity {
        key,
        value: UsageQuantityValue::Known {
            quantity,
            source: UsageQuantitySource::ProviderReported,
        },
        accounting_role: if key == TOKEN_INPUT_TOTAL {
            UsageAccountingRole::ReconciliationTotal
        } else {
            UsageAccountingRole::Chargeable
        },
    }
}
fn calculate(
    pricing: &ValidatedPricingPayloadV5,
    quantities: &[UsageQuantity],
    matched: Option<bool>,
    factor: Option<i64>,
) -> crate::cost::price_calculation::v5::PriceCalculationV5 {
    calculate_price_v5(PriceCalculationInputV5 {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing,
        schedule_match: matched,
        scene: pricing.scene(),
        primary: true,
        quantities,
        image_results: &[],
        pricing_at: 1,
        adjustment_factor_ppm: factor,
    })
    .unwrap()
}

#[test]
fn v5_fixed_units_and_half_up_have_independent_golden_amounts() {
    let pricing = standard(
        BillingScene::Conversation,
        profile(vec![
            item(
                PriceSelectorV2::Usage {
                    key: TOKEN_INPUT_STANDARD,
                },
                500_000,
            ),
            item(PriceSelectorV2::RequestCount, 2),
        ]),
    );
    // One Token at 0.5 pico rounds once to 1; the request charge is exactly 2.
    let result = calculate(&pricing, &[known(TOKEN_INPUT_STANDARD, 1)], None, None);
    assert_eq!(result.pre_adjustment_amount_picos, Some(3));
    assert_eq!(result.adjusted_amount_picos, Some(3));
    assert_eq!(
        calculate(
            &pricing,
            &[known(TOKEN_INPUT_STANDARD, 1)],
            None,
            Some(500_000)
        )
        .adjusted_amount_picos,
        Some(2)
    );
    let tokens = standard(
        BillingScene::Conversation,
        profile(vec![item(
            PriceSelectorV2::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            3,
        )]),
    );
    for (quantity, expected) in [
        (1, 0),
        (166_666, 0),
        (166_667, 1),
        (500_000, 2),
        (1_000_000, 3),
    ] {
        assert_eq!(
            calculate(
                &tokens,
                &[known(TOKEN_INPUT_STANDARD, quantity)],
                None,
                None
            )
            .adjusted_amount_picos,
            Some(expected)
        );
    }
    assert!(
        !serde_json::to_string(&result)
            .unwrap()
            .contains("pricing_quantity")
    );
    assert_eq!(
        fixed_pricing_quantity(PriceSelectorV2::Usage {
            key: TOKEN_OUTPUT_STANDARD
        }),
        1_000_000
    );
    assert_eq!(
        fixed_pricing_quantity(PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL
        }),
        1
    );
    assert_eq!(fixed_pricing_quantity(PriceSelectorV2::RequestCount), 1);
}

#[test]
fn v5_input_total_tiers_and_both_calendar_branches_use_fixed_units() {
    let selector = PriceSelectorV2::Usage {
        key: TOKEN_INPUT_STANDARD,
    };
    let mut p = profile(vec![item(selector, 2_000_000)]);
    p.tier_mode = TierModeV5::InputTotalTokens;
    p.tiers.push(PriceBandV5 {
        min_basis_quantity: 100,
        items: vec![item(selector, 1_000_000)],
    });
    let pricing = standard(BillingScene::Conversation, p.clone());
    // Aggregate selects the band; chargeable input is not added to aggregate.
    assert_eq!(
        calculate(
            &pricing,
            &[
                known(TOKEN_INPUT_TOTAL, 99),
                known(TOKEN_INPUT_STANDARD, 80)
            ],
            None,
            None
        )
        .adjusted_amount_picos,
        Some(160)
    );
    assert_eq!(
        calculate(
            &pricing,
            &[
                known(TOKEN_INPUT_TOTAL, 100),
                known(TOKEN_INPUT_STANDARD, 80)
            ],
            None,
            None
        )
        .adjusted_amount_picos,
        Some(80)
    );
    let missing = calculate(&pricing, &[known(TOKEN_OUTPUT_STANDARD, 4)], None, None);
    assert_eq!(missing.coverage, PriceCalculationCoverage::Unknown);
    assert!(missing.adjusted_amount_picos.is_none());
    let periodic = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(7),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: p.clone(),
                alternate_profile: PriceProfileV5 {
                    base: PriceBandV5 {
                        items: vec![item(selector, 3_000_000)],
                        ..p.base.clone()
                    },
                    ..p
                },
            }),
        },
    )
    .unwrap();
    let q = [known(TOKEN_INPUT_TOTAL, 3), known(TOKEN_INPUT_STANDARD, 3)];
    assert_eq!(
        calculate(&periodic, &q, Some(false), None).adjusted_amount_picos,
        Some(6)
    );
    assert_eq!(
        calculate(&periodic, &q, Some(true), None).adjusted_amount_picos,
        Some(9)
    );
    assert!(periodic.selected_profile(None).is_err());
}

fn image_item() -> PriceItemV5 {
    PriceItemV5 {
        selector: PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        unit_price: UnitPriceV5::SpecTable {
            dimensions: ImageSpecDimensionsV2 {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            rows: vec![ImageSpecPriceRowV2 {
                spec: ImageSpecKeyV2 {
                    width: Some(1024),
                    height: Some(1024),
                    resolution_tier: None,
                    quality: None,
                },
                amount_picos: 7,
            }],
            unmatched_spec_default_price: Some(11),
        },
        charge_trigger: None,
    }
}
#[test]
fn v5_image_rows_default_and_final_sources_keep_per_image_units() {
    let pricing = standard(BillingScene::HostedImageTool, profile(vec![image_item()]));
    let spec = |size, source| ImageSpec {
        width: Some(ImageSpecValue {
            value: size,
            source,
        }),
        height: Some(ImageSpecValue {
            value: size,
            source,
        }),
        ..ImageSpec::default()
    };
    let first = spec(1024, ImageSpecSource::ProviderReported);
    let second = spec(512, ImageSpecSource::ProviderReported);
    let declared = spec(1024, ImageSpecSource::RequestDeclared);
    let (_, p) = pricing.selected_profile(None).unwrap();
    let selector = PriceSelectorV2::Usage {
        key: IMAGE_OUTPUT_FINAL,
    };
    assert_eq!(
        p.select_price(selector, None, Some(&declared)),
        Err(PriceSelectionError::UnknownSpec)
    );
    assert_eq!(
        p.select_price_for_dispatch(selector, None, Some(&declared))
            .unwrap()
            .amount_picos,
        7
    );
    let images = [
        PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: Some(&first),
            native_id: Some("final-1"),
        },
        PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: Some(&second),
            native_id: Some("final-2"),
        },
        PriceCalculationImage {
            final_output: false,
            upstream_produced: true,
            spec: Some(&first),
            native_id: Some("preview"),
        },
    ];
    let q = [known(IMAGE_OUTPUT_FINAL, 2)];
    let result = calculate_price_v5(PriceCalculationInputV5 {
        currency: &CurrencyCode::parse("CNY").unwrap(),
        pricing: &pricing,
        schedule_match: None,
        scene: BillingScene::HostedImageTool,
        primary: false,
        quantities: &q,
        image_results: &images,
        pricing_at: 1,
        adjustment_factor_ppm: None,
    })
    .unwrap();
    assert_eq!(result.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(result.adjusted_amount_picos, Some(18));
    assert_eq!(
        result
            .lines
            .iter()
            .map(|l| l.amount_picos)
            .collect::<Vec<_>>(),
        [7, 11]
    );
    assert_eq!(
        result.lines.iter().map(|l| l.quantity).collect::<Vec<_>>(),
        [1, 1]
    );
    assert!(!pricing.canonical().contains("pricing_quantity"));
    let flat = standard(
        BillingScene::HostedImageTool,
        profile(vec![item(selector, 7)]),
    );
    assert_eq!(
        calculate(&flat, &q, None, None).adjusted_amount_picos,
        Some(14)
    );
}

#[test]
fn v5_old_pricing_quantity_is_rejected_in_every_branch_and_price_shape() {
    let ordinary = standard(
        BillingScene::Conversation,
        profile(vec![item(
            PriceSelectorV2::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            1,
        )]),
    );
    let mut tier = ordinary.payload().standard.clone().unwrap();
    tier.tier_mode = TierModeV5::InputTotalTokens;
    tier.tiers.push(PriceBandV5 {
        min_basis_quantity: 100,
        items: tier.base.items.clone(),
    });
    let tiered = standard(BillingScene::Conversation, tier);
    let image = standard(BillingScene::HostedImageTool, profile(vec![image_item()]));
    let scheduled = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(9),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: ordinary.payload().standard.clone().unwrap(),
                alternate_profile: ordinary.payload().standard.clone().unwrap(),
            }),
        },
    )
    .unwrap();
    for (pricing, path) in [
        (&ordinary, "/standard/base/items/0/unit_price"),
        (&tiered, "/standard/tiers/0/items/0/unit_price"),
        (&image, "/standard/base/items/0/unit_price"),
        (
            &scheduled,
            "/scheduled/default_profile/base/items/0/unit_price",
        ),
        (
            &scheduled,
            "/scheduled/alternate_profile/base/items/0/unit_price",
        ),
    ] {
        let mut value: Value = serde_json::from_str(pricing.canonical()).unwrap();
        value
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("pricing_quantity".into(), json!(1));
        assert!(
            ValidatedPricingPayloadV5::from_json(
                pricing.scene(),
                pricing.schedule_id(),
                &value.to_string()
            )
            .is_err(),
            "{path}"
        );
    }
    let duplicate = r#"{"standard":null,"standard":null,"scheduled":null}"#;
    assert!(
        ValidatedPricingPayloadV5::from_json(BillingScene::Conversation, None, duplicate).is_err()
    );
}

#[test]
fn v5_canonical_digest_is_stable_and_binds_format_and_calendar() {
    let first = profile(vec![
        item(
            PriceSelectorV2::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            9_007_199_254_740_993,
        ),
        item(PriceSelectorV2::RequestCount, 7),
    ]);
    let mut reversed = first.clone();
    reversed.base.items.reverse();
    let a = standard(BillingScene::Conversation, first.clone());
    let b = standard(BillingScene::Conversation, reversed);
    assert_eq!(
        a.digest().to_hex(),
        "33a6705f536466ada896e89b5a0fc689cfd738ce1f0c69f3b80d6f4f086e02c1"
    );
    assert_eq!(a.canonical(), b.canonical());
    assert_eq!(a.digest(), b.digest());
    assert!(a.canonical().contains("9007199254740993"));
    assert_eq!(
        ValidatedPricingPayloadV5::decode(a.scene(), 5, None, a.canonical(), a.digest()).unwrap(),
        a
    );
    assert_eq!(
        ValidatedPricingPayloadV5::decode(a.scene(), 4, None, a.canonical(), a.digest()),
        Err(RateCardV5Error::UnsupportedVersion)
    );
    let payload = PricingPayloadV5 {
        standard: None,
        scheduled: Some(ScheduledPricingV5 {
            default_profile: first.clone(),
            alternate_profile: first,
        }),
    };
    let c =
        ValidatedPricingPayloadV5::try_new(BillingScene::Conversation, Some(7), payload.clone())
            .unwrap();
    let d =
        ValidatedPricingPayloadV5::try_new(BillingScene::Conversation, Some(8), payload).unwrap();
    assert_eq!(c.canonical(), d.canonical());
    assert_ne!(c.digest(), d.digest());
    assert_eq!(
        ValidatedPricingPayloadV5::decode(c.scene(), 5, Some(8), c.canonical(), c.digest()),
        Err(RateCardV5Error::DigestMismatch)
    );
}

#[test]
fn v5_currency_limits_and_overflow_do_not_change_frozen_v4() {
    for currency in ["USD", "CNY"] {
        validate_pricing_currency(&CurrencyCode::parse(currency).unwrap()).unwrap();
    }
    assert_eq!(
        validate_pricing_currency(&CurrencyCode::parse("EUR").unwrap()),
        Err(RateCardV5Error::UnsupportedCurrency)
    );
    let pricing = standard(
        BillingScene::Conversation,
        profile(vec![item(
            PriceSelectorV2::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            i64::MAX,
        )]),
    );
    let overflow = calculate(
        &pricing,
        &[known(TOKEN_INPUT_STANDARD, i64::MAX as u64)],
        None,
        None,
    );
    assert_eq!(overflow.coverage, PriceCalculationCoverage::Failed);
    assert!(overflow.adjusted_amount_picos.is_none());
    let legacy = r#"{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"USAGE","key":{"measure":"TOKEN","direction":"INPUT","modality":"TEXT","cache":"UNCACHED","purpose":"STANDARD","scope":"COMPONENT"}},"unit_price":{"mode":"FLAT","amount_picos":1,"pricing_quantity":7},"charge_trigger":null}]},"tiers":[]},"scheduled":null}"#;
    let old = super::super::v4::ValidatedPricingPayloadV4::from_json(
        BillingScene::Conversation,
        None,
        legacy,
    )
    .unwrap();
    assert!(old.canonical().contains("\"pricing_quantity\":7"));
    assert!(
        ValidatedPricingPayloadV5::from_json(BillingScene::Conversation, None, legacy).is_err()
    );
    let old_root = super::super::v4::RateCardRootV4 {
        id: 1,
        name_key: "old".into(),
        name: "old".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: CurrencyCode::parse("EUR").unwrap(),
        revision: 0,
        archived_at: None,
        created_at: 0,
        updated_at: 0,
    };
    old_root.validate().unwrap();
    let new_root = RateCardRootV5 {
        id: 1,
        name_key: "new".into(),
        name: "new".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: CurrencyCode::parse("EUR").unwrap(),
        revision: 0,
        archived_at: None,
        created_at: 0,
        updated_at: 0,
    };
    assert!(new_root.validate().is_err());
}

#[test]
fn v5_lifecycle_publishes_version5_and_preserves_revision_and_time_guards() {
    let root = RateCardRootV5 {
        id: 1,
        name_key: "card".into(),
        name: "Card".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: CurrencyCode::parse("USD").unwrap(),
        revision: 0,
        archived_at: None,
        created_at: 0,
        updated_at: 0,
    };
    let pricing = standard(
        BillingScene::Conversation,
        profile(vec![item(PriceSelectorV2::RequestCount, 7)]),
    );
    let empty = RateCardAggregateV5 {
        root,
        versions: vec![],
    };
    let RateCardVersionPlanV5::Create {
        expected_revision,
        new_revision,
        version,
    } = empty.plan_version(0, 2, 10, pricing.clone(), 1).unwrap();
    assert_eq!(
        (
            expected_revision,
            new_revision,
            version.pricing_schema_version
        ),
        (0, 1, 5)
    );
    assert_eq!(version.validated_pricing(&empty.root).unwrap(), pricing);
    assert!(matches!(
        empty.plan_version(1, 3, 10, pricing.clone(), 1),
        Err(RateCardLifecycleErrorV5::RevisionConflict)
    ));
    let mut populated = empty;
    populated.root.revision = 1;
    populated.versions.push(version);
    populated.validate(1).unwrap();
    assert!(matches!(
        populated.plan_version(1, 3, 11, pricing, 1),
        Err(RateCardLifecycleErrorV5::FutureVersionExists)
    ));
    assert!(populated.plan_cancel(1, 2, 10, "too late".into()).is_err());
    assert!(
        matches!(populated.plan_cancel(1,2,2," operator cancelled ".into()).unwrap(),RateCardCancellationPlanV5::Cancel { reason, .. } if reason=="operator cancelled")
    );
    populated.root.currency_code = CurrencyCode::parse("EUR").unwrap();
    assert!(
        populated.versions[0]
            .validated_pricing(&populated.root)
            .is_err()
    );
}
