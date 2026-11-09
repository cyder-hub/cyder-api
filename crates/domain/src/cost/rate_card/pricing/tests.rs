use super::*;
use crate::cost::rate_card::{
    ImageSpecDimensions, ImageSpecKey, ImageSpecPriceRow, PriceSelectionError, PriceSelector,
};
use crate::{
    cost::price_calculation::{
        PriceCalculationCoverage, PriceCalculationImage, PriceCalculationInput, calculate_price,
    },
    usage::observation::*,
};
use serde_json::{Value, json};

fn item(selector: PriceSelector, amount_picos: i64) -> PriceItem {
    PriceItem {
        selector,
        unit_price: UnitPrice::Flat { amount_picos },
        charge_trigger: (selector == PriceSelector::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
    }
}
fn profile(items: Vec<PriceItem>) -> PriceProfile {
    PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items,
        },
        tiers: vec![],
    }
}
fn standard(scene: BillingScene, profile: PriceProfile) -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(
        scene,
        None,
        PricingPayload {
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
    pricing: &ValidatedPricingPayload,
    quantities: &[UsageQuantity],
    matched: Option<bool>,
    factor: Option<i64>,
) -> crate::cost::price_calculation::PriceCalculation {
    calculate_price(PriceCalculationInput {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing,
        schedule_match: matched,
        scene: pricing.scene(),
        primary: true,
        quantities,
        image_results: &[],
        pricing_at: 1,
        adjustment_factor_permille: factor,
    })
    .unwrap()
}

#[test]
fn fixed_units_and_half_up_have_independent_golden_amounts() {
    let pricing = standard(
        BillingScene::Conversation,
        profile(vec![
            item(
                PriceSelector::Usage {
                    key: TOKEN_INPUT_STANDARD,
                },
                500_000,
            ),
            item(PriceSelector::RequestCount, 2),
        ]),
    );
    // One Token at 0.5 pico rounds once to 1; the request charge is exactly 2.
    let result = calculate(&pricing, &[known(TOKEN_INPUT_STANDARD, 1)], None, None);
    assert_eq!(result.pre_adjustment_amount_picos, Some(3));
    assert_eq!(result.adjusted_amount_picos, Some(3));
    assert_eq!(
        calculate(&pricing, &[known(TOKEN_INPUT_STANDARD, 1)], None, Some(500))
            .adjusted_amount_picos,
        Some(2)
    );
    let tokens = standard(
        BillingScene::Conversation,
        profile(vec![item(
            PriceSelector::Usage {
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
        fixed_pricing_quantity(PriceSelector::Usage {
            key: TOKEN_OUTPUT_STANDARD
        }),
        1_000_000
    );
    assert_eq!(
        fixed_pricing_quantity(PriceSelector::Usage {
            key: IMAGE_OUTPUT_FINAL
        }),
        1
    );
    assert_eq!(fixed_pricing_quantity(PriceSelector::RequestCount), 1);
}

#[test]
fn input_total_tiers_and_both_calendar_branches_use_fixed_units() {
    let selector = PriceSelector::Usage {
        key: TOKEN_INPUT_STANDARD,
    };
    let mut p = profile(vec![item(selector, 2_000_000)]);
    p.tier_mode = TierMode::InputTotalTokens;
    p.tiers.push(PriceBand {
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
    let periodic = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(7),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: p.clone(),
                alternate_profile: PriceProfile {
                    base: PriceBand {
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

fn image_item() -> PriceItem {
    PriceItem {
        selector: PriceSelector::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        unit_price: UnitPrice::SpecTable {
            dimensions: ImageSpecDimensions {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            rows: vec![ImageSpecPriceRow {
                spec: ImageSpecKey {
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
fn image_rows_default_and_final_sources_keep_per_image_units() {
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
    let selector = PriceSelector::Usage {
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
    let result = calculate_price(PriceCalculationInput {
        currency: &CurrencyCode::parse("CNY").unwrap(),
        pricing: &pricing,
        schedule_match: None,
        scene: BillingScene::HostedImageTool,
        primary: false,
        quantities: &q,
        image_results: &images,
        pricing_at: 1,
        adjustment_factor_permille: None,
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
fn fixed_units_cannot_be_overridden_in_any_branch_or_price_shape() {
    let ordinary = standard(
        BillingScene::Conversation,
        profile(vec![item(
            PriceSelector::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            1,
        )]),
    );
    let mut tier = ordinary.payload().standard.clone().unwrap();
    tier.tier_mode = TierMode::InputTotalTokens;
    tier.tiers.push(PriceBand {
        min_basis_quantity: 100,
        items: tier.base.items.clone(),
    });
    let tiered = standard(BillingScene::Conversation, tier);
    let image = standard(BillingScene::HostedImageTool, profile(vec![image_item()]));
    let scheduled = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(9),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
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
            ValidatedPricingPayload::from_json(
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
        ValidatedPricingPayload::from_json(BillingScene::Conversation, None, duplicate).is_err()
    );
}

#[test]
fn normalized_content_round_trips_exact_i64_and_requires_a_matching_calendar_branch() {
    let first = profile(vec![
        item(
            PriceSelector::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            9_007_199_254_740_993,
        ),
        item(PriceSelector::RequestCount, 7),
    ]);
    let mut reversed = first.clone();
    reversed.base.items.reverse();
    let a = standard(BillingScene::Conversation, first.clone());
    let b = standard(BillingScene::Conversation, reversed);
    assert_eq!(a, b);
    assert!(a.canonical().contains("9007199254740993"));
    assert_eq!(
        ValidatedPricingPayload::from_json(a.scene(), None, a.canonical()).unwrap(),
        a
    );
    let value: Value = serde_json::from_str(a.canonical()).unwrap();
    let standard = serde_json::to_string(&value["standard"]).unwrap();
    let duplicated = format!(r#"{{"standard":{standard},"standard":{standard},"scheduled":null}}"#);
    assert!(ValidatedPricingPayload::from_json(a.scene(), None, &duplicated).is_err());
    let mut unknown = value;
    unknown["unexpected"] = json!(true);
    assert!(ValidatedPricingPayload::from_json(a.scene(), None, &unknown.to_string()).is_err());

    for input in ["{}", "[]", "{\"standard\":null,\"standard\":null}"] {
        assert!(ValidatedPricingPayload::from_json(a.scene(), None, input).is_err());
    }
    let payload = PricingPayload {
        standard: None,
        scheduled: Some(ScheduledPricing {
            default_profile: first.clone(),
            alternate_profile: first,
        }),
    };
    let c = ValidatedPricingPayload::try_new(BillingScene::Conversation, Some(7), payload.clone())
        .unwrap();
    let d = ValidatedPricingPayload::try_new(BillingScene::Conversation, Some(8), payload).unwrap();
    assert_eq!(c.canonical(), d.canonical());
    assert_ne!(c, d);
    assert!(ValidatedPricingPayload::from_json(c.scene(), None, c.canonical()).is_err());
    assert!(ValidatedPricingPayload::from_json(c.scene(), Some(0), c.canonical()).is_err());
}

#[test]
fn currency_limits_fixed_unit_input_and_overflow_are_checked() {
    for currency in ["USD", "CNY"] {
        validate_pricing_currency(&CurrencyCode::parse(currency).unwrap()).unwrap();
    }
    assert_eq!(
        validate_pricing_currency(&CurrencyCode::parse("EUR").unwrap()),
        Err(RateCardError::UnsupportedCurrency)
    );
    let pricing = standard(
        BillingScene::Conversation,
        profile(vec![item(
            PriceSelector::Usage {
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
    assert!(ValidatedPricingPayload::from_json(BillingScene::Conversation, None, legacy).is_err());
    let new_root = RateCardRoot {
        id: 1,
        name_key: "new".into(),
        name: "new".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: CurrencyCode::parse("EUR").unwrap(),
        revision: 0,
        created_at: 0,
        updated_at: 0,
    };
    assert!(new_root.validate().is_err());
}

#[test]
fn publication_preserves_immutable_content_revision_and_time_guards() {
    let root = RateCardRoot {
        id: 1,
        name_key: "card".into(),
        name: "Card".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: CurrencyCode::parse("USD").unwrap(),
        revision: 0,
        created_at: 0,
        updated_at: 0,
    };
    let metadata = serde_json::to_value(&root).unwrap();
    let keys: std::collections::BTreeSet<_> = metadata
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from([
            "id",
            "name_key",
            "name",
            "description",
            "scene",
            "currency_code",
            "revision",
            "created_at",
            "updated_at"
        ])
    );
    let pricing = standard(
        BillingScene::Conversation,
        profile(vec![item(PriceSelector::RequestCount, 7)]),
    );
    let empty = RateCardAggregate {
        root,
        versions: vec![],
    };
    let RateCardVersionPlan::Create {
        expected_revision,
        new_revision,
        version,
    } = empty.plan_version(0, 2, 10, pricing.clone(), 1).unwrap();
    assert_eq!((expected_revision, new_revision), (0, 1));
    assert_eq!(version.validated_pricing(&empty.root).unwrap(), pricing);
    assert!(matches!(
        empty.plan_version(1, 3, 10, pricing.clone(), 1),
        Err(RateCardLifecycleError::RevisionConflict)
    ));
    let mut populated = empty;
    populated.root.revision = 1;
    populated.versions.push(version);
    populated.validate(1).unwrap();
    assert!(matches!(
        populated.plan_version(1, 3, 11, pricing, 1),
        Err(RateCardLifecycleError::FutureVersionExists)
    ));
    assert!(populated.plan_cancel(1, 2, 10, "too late".into()).is_err());
    assert!(
        matches!(populated.plan_cancel(1,2,2," operator cancelled ".into()).unwrap(),RateCardCancellationPlan::Cancel { reason, .. } if reason=="operator cancelled")
    );
    populated.root.currency_code = CurrencyCode::parse("EUR").unwrap();
    assert!(
        populated.versions[0]
            .validated_pricing(&populated.root)
            .is_err()
    );
}

fn bounded_spec_profile(rows: usize) -> PriceProfile {
    profile(vec![PriceItem {
        selector: PriceSelector::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        unit_price: UnitPrice::SpecTable {
            dimensions: ImageSpecDimensions {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            rows: (1..=rows)
                .map(|size| ImageSpecPriceRow {
                    spec: ImageSpecKey {
                        width: Some(size as u32),
                        height: Some(size as u32),
                        resolution_tier: None,
                        quality: None,
                    },
                    amount_picos: size as i64,
                })
                .collect(),
            unmatched_spec_default_price: Some(500),
        },
        charge_trigger: None,
    }])
}

#[test]
fn native_price_item_tier_spec_and_whole_payload_limits_are_independent() {
    let validate = |profile| {
        ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            None,
            PricingPayload {
                standard: Some(profile),
                scheduled: None,
            },
        )
    };
    let mut excessive_items = profile(vec![
        item(PriceSelector::RequestCount, 1);
        MAX_PRICE_ITEMS + 1
    ]);
    assert_eq!(
        validate(excessive_items.clone()),
        Err(RateCardError::PayloadTooLarge)
    );
    excessive_items.base.items.truncate(1);
    excessive_items.tier_mode = TierMode::InputTotalTokens;
    excessive_items.tiers = (1..=MAX_PRICE_TIERS)
        .map(|min| PriceBand {
            min_basis_quantity: min as i64,
            items: excessive_items.base.items.clone(),
        })
        .collect();
    assert!(validate(excessive_items.clone()).is_ok());
    excessive_items.tiers.push(PriceBand {
        min_basis_quantity: (MAX_PRICE_TIERS + 1) as i64,
        items: excessive_items.base.items.clone(),
    });
    assert_eq!(
        validate(excessive_items),
        Err(RateCardError::PayloadTooLarge)
    );
    assert_eq!(
        validate(bounded_spec_profile(MAX_IMAGE_SPEC_ROWS + 1)),
        Err(RateCardError::PayloadTooLarge)
    );
    let mut spec = bounded_spec_profile(MAX_IMAGE_SPEC_ROWS);
    spec.tier_mode = TierMode::InputTotalTokens;
    spec.tiers = (1..=3)
        .map(|min| PriceBand {
            min_basis_quantity: min,
            items: spec.base.items.clone(),
        })
        .collect();
    assert!(validate(spec.clone()).is_ok());
    spec.tiers.push(PriceBand {
        min_basis_quantity: 4,
        items: spec.base.items.clone(),
    });
    assert_eq!(validate(spec), Err(RateCardError::PayloadTooLarge));
    assert_eq!(
        ValidatedPricingPayload::from_json(
            BillingScene::Conversation,
            None,
            &" ".repeat(MAX_PRICING_PAYLOAD_BYTES + 1)
        ),
        Err(RateCardError::PayloadTooLarge)
    );
}

#[test]
fn native_calendar_profiles_share_one_spec_budget_and_require_matching_shapes() {
    let validate = |default_profile, alternate_profile| {
        ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            Some(1),
            PricingPayload {
                standard: None,
                scheduled: Some(ScheduledPricing {
                    default_profile,
                    alternate_profile,
                }),
            },
        )
    };
    let mut spec = bounded_spec_profile(MAX_IMAGE_SPEC_ROWS);
    spec.tier_mode = TierMode::InputTotalTokens;
    spec.tiers.push(PriceBand {
        min_basis_quantity: 100,
        items: spec.base.items.clone(),
    });
    assert!(validate(spec.clone(), spec.clone()).is_ok());
    spec.tiers.push(PriceBand {
        min_basis_quantity: 200,
        items: spec.base.items.clone(),
    });
    assert_eq!(
        validate(spec.clone(), spec),
        Err(RateCardError::PayloadTooLarge)
    );
    let regular = bounded_spec_profile(1);
    let mut different_shape = regular.clone();
    different_shape.base.items[0].unit_price = UnitPrice::Flat { amount_picos: 1 };
    assert_eq!(
        validate(regular, different_shape),
        Err(RateCardError::InvalidSchedule)
    );
}

#[test]
fn native_tier_thresholds_reject_zero_negative_duplicate_descending_and_none_mode() {
    let make = |thresholds: [i64; 2], tier_mode| {
        let mut value = profile(vec![item(PriceSelector::RequestCount, 1)]);
        value.tier_mode = tier_mode;
        value.tiers = thresholds
            .into_iter()
            .map(|min| PriceBand {
                min_basis_quantity: min,
                items: value.base.items.clone(),
            })
            .collect();
        PricingPayload {
            standard: Some(value),
            scheduled: None,
        }
    };
    for thresholds in [[0, 100], [-1, 100], [100, 100], [1000, 100]] {
        assert_eq!(
            ValidatedPricingPayload::try_new(
                BillingScene::Conversation,
                None,
                make(thresholds, TierMode::InputTotalTokens)
            ),
            Err(RateCardError::InvalidProfile)
        );
    }
    assert_eq!(
        ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            None,
            make([100, 1000], TierMode::None)
        ),
        Err(RateCardError::InvalidProfile)
    );
}
