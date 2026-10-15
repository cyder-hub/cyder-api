use super::*;
use crate::{
    cost::rate_card::{
        ChargeTrigger,
        v2::{PriceBandV2, PriceItemV2, UnitPriceV2},
        v4::{PricingPayloadV4, ScheduledPricingV4},
    },
    usage::v2::{
        TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD, UsageQuantityKey, UsageQuantitySource,
        UsageUnknownReason,
    },
};
fn key(cache: UsageCache) -> UsageQuantityKey {
    UsageQuantityKey {
        cache,
        ..TOKEN_INPUT_TOTAL
    }
}
fn known(key: UsageQuantityKey, n: u64) -> UsageQuantity {
    UsageQuantity {
        key,
        value: UsageQuantityValue::Known {
            quantity: n,
            source: UsageQuantitySource::ProviderReported,
        },
        accounting_role: if key == TOKEN_INPUT_TOTAL {
            UsageAccountingRole::ReconciliationTotal
        } else {
            UsageAccountingRole::Chargeable
        },
    }
}
fn item(selector: PriceSelectorV2, n: i64) -> PriceItemV2 {
    PriceItemV2 {
        selector,
        unit_price: UnitPriceV2::Flat {
            amount_picos: n,
            pricing_quantity: 1,
        },
        charge_trigger: (selector == PriceSelectorV2::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
    }
}
fn profile(tier: TierModeV4) -> PriceProfileV4 {
    PriceProfileV4 {
        tier_mode: tier,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![item(PriceSelectorV2::RequestCount, 10)],
        },
        tiers: if tier == TierModeV4::None {
            vec![]
        } else {
            vec![
                PriceBandV2 {
                    min_basis_quantity: 100,
                    items: vec![item(PriceSelectorV2::RequestCount, 7)],
                },
                PriceBandV2 {
                    min_basis_quantity: 200,
                    items: vec![item(PriceSelectorV2::RequestCount, 3)],
                },
            ]
        },
    }
}
fn standard(p: PriceProfileV4) -> ValidatedPricingPayloadV4 {
    ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(p),
            scheduled: None,
        },
    )
    .unwrap()
}
fn calc(
    p: &ValidatedPricingPayloadV4,
    q: &[UsageQuantity],
    matched: Option<bool>,
    factor: Option<i64>,
) -> PriceCalculation {
    calculate_price_v4(PriceCalculationInputV4 {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing: p,
        schedule_match: matched,
        scene: p.scene(),
        primary: true,
        quantities: q,
        image_results: &[],
        pricing_at: 100,
        adjustment_factor_ppm: factor,
    })
    .unwrap()
}
#[test]
fn aggregate_is_authoritative_and_partitions_never_add_twice() {
    let q = [
        known(TOKEN_INPUT_TOTAL, 100),
        known(TOKEN_INPUT_STANDARD, 80),
        known(key(UsageCache::Read), 20),
    ];
    assert_eq!(resolve_input_total(&q), InputTotalV4::Known(100));
    assert_eq!(resolve_input_total(&q[1..]), InputTotalV4::Known(100));
    let mut p = profile(TierModeV4::InputTotalTokens);
    for band in std::iter::once(&mut p.base).chain(&mut p.tiers) {
        for k in [TOKEN_INPUT_STANDARD, key(UsageCache::Read)] {
            band.items.push(item(PriceSelectorV2::Usage { key: k }, 0));
        }
    }
    let r = calc(&standard(p), &q, None, None);
    assert_eq!(r.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(r.tier_basis_quantity, Some(100));
    assert_eq!(r.selected_tier_min_quantity, Some(100));
    assert_eq!(r.adjusted_amount_picos, Some(7));
}
#[test]
fn threshold_selects_whole_usage_and_no_tiers_still_require_declared_total() {
    let p = standard(profile(TierModeV4::InputTotalTokens));
    for (q, n, threshold) in [
        (0, 10, 0),
        (99, 10, 0),
        (100, 7, 100),
        (199, 7, 100),
        (200, 3, 200),
    ] {
        let r = calc(&p, &[known(TOKEN_INPUT_TOTAL, q)], None, None);
        assert_eq!(r.adjusted_amount_picos, Some(n));
        assert_eq!(r.selected_tier_min_quantity, Some(threshold));
    }
    let mut empty = profile(TierModeV4::InputTotalTokens);
    empty.tiers.clear();
    let r = calc(&standard(empty), &[], None, None);
    assert_eq!(r.coverage, PriceCalculationCoverage::Unknown);
    assert_eq!(r.selected_tier_min_quantity, None);
}
#[test]
fn explicit_unknown_total_never_falls_back_to_known_partitions() {
    let mut total = known(TOKEN_INPUT_TOTAL, 100);
    total.value = UsageQuantityValue::Unknown {
        reason: UsageUnknownReason::NotObserved,
    };
    let q = [
        total,
        known(TOKEN_INPUT_STANDARD, 80),
        known(key(UsageCache::Read), 20),
    ];
    assert_eq!(resolve_input_total(&q), InputTotalV4::Unknown);
    let r = calc(
        &standard(profile(TierModeV4::InputTotalTokens)),
        &q,
        None,
        None,
    );
    assert_eq!(r.coverage, PriceCalculationCoverage::Unknown);
    assert!(r.lines.is_empty());
    assert!(r.adjusted_amount_picos.is_none());
    assert!(
        r.issues
            .iter()
            .any(|i| i.code == CostIssueCodeV4::TierBasisUnknown)
    );
}
#[test]
fn absent_unknown_not_applicable_and_overflow_are_distinct() {
    assert_eq!(resolve_input_total(&[]), InputTotalV4::Missing);
    let mut q = known(TOKEN_INPUT_STANDARD, 0);
    q.value = UsageQuantityValue::NotApplicable;
    assert_eq!(
        resolve_input_total(&[q.clone()]),
        InputTotalV4::NotApplicable
    );
    q.value = UsageQuantityValue::Unknown {
        reason: UsageUnknownReason::NotObserved,
    };
    assert_eq!(
        resolve_input_total(&[known(key(UsageCache::Read), 20), q]),
        InputTotalV4::Unknown
    );
    let q = [
        known(TOKEN_INPUT_STANDARD, i64::MAX as u64),
        known(key(UsageCache::Write), 1),
    ];
    assert_eq!(resolve_input_total(&q), InputTotalV4::Overflow);
    let r = calc(
        &standard(profile(TierModeV4::InputTotalTokens)),
        &q,
        None,
        None,
    );
    assert_eq!(r.coverage, PriceCalculationCoverage::Failed);
    assert!(r.lines.is_empty());
    let mut explicit = known(TOKEN_INPUT_TOTAL, 1);
    explicit.value = UsageQuantityValue::NotApplicable;
    assert_eq!(
        resolve_input_total(&[explicit, known(TOKEN_INPUT_STANDARD, 30)]),
        InputTotalV4::NotApplicable
    );
}
#[test]
fn zero_price_missing_price_and_integer_rounding_remain_distinct() {
    let mut p = profile(TierModeV4::None);
    p.base.items = vec![item(
        PriceSelectorV2::Usage {
            key: TOKEN_INPUT_STANDARD,
        },
        0,
    )];
    let r = calc(
        &standard(p.clone()),
        &[known(TOKEN_INPUT_STANDARD, 2)],
        None,
        None,
    );
    assert_eq!(r.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(r.adjusted_amount_picos, Some(0));
    let missing = calc(
        &standard(p.clone()),
        &[known(TOKEN_OUTPUT_STANDARD, 2)],
        None,
        None,
    );
    assert_eq!(missing.coverage, PriceCalculationCoverage::Unknown);
    assert!(
        missing
            .issues
            .iter()
            .any(|i| i.code == CostIssueCodeV4::MissingPrice)
    );
    p.base.items[0].unit_price = UnitPriceV2::Flat {
        amount_picos: 5,
        pricing_quantity: 2,
    };
    p.base.items.push(item(PriceSelectorV2::RequestCount, 1));
    let r = calc(
        &standard(p),
        &[known(TOKEN_INPUT_STANDARD, 3)],
        None,
        Some(500_000),
    );
    assert_eq!(r.pre_adjustment_amount_picos, Some(9));
    assert_eq!(r.adjusted_amount_picos, Some(5));
}
#[test]
fn scheduled_branch_selection_is_explicit_and_preserves_large_integer_amounts() {
    let mut alternate = profile(TierModeV4::None);
    alternate.base.items[0] = item(PriceSelectorV2::RequestCount, 9_007_199_254_740_993);
    let p = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        Some(10),
        PricingPayloadV4 {
            standard: None,
            scheduled: Some(ScheduledPricingV4 {
                default_profile: profile(TierModeV4::None),
                alternate_profile: alternate,
            }),
        },
    )
    .unwrap();
    assert_eq!(
        calc(&p, &[], Some(false), None).adjusted_amount_picos,
        Some(10)
    );
    assert_eq!(
        calc(&p, &[], Some(true), None).adjusted_amount_picos,
        Some(9_007_199_254_740_993)
    );
    assert!(
        calculate_price_v4(PriceCalculationInputV4 {
            currency: &CurrencyCode::parse("USD").unwrap(),
            pricing: &p,
            schedule_match: None,
            scene: p.scene(),
            primary: true,
            quantities: &[],
            image_results: &[],
            pricing_at: 100,
            adjustment_factor_ppm: None
        })
        .is_err()
    );
}
#[test]
fn monetary_overflow_never_clamps_or_selects_a_cheaper_band() {
    let mut p = profile(TierModeV4::None);
    p.base.items = vec![item(
        PriceSelectorV2::Usage {
            key: TOKEN_INPUT_STANDARD,
        },
        i64::MAX,
    )];
    let r = calc(&standard(p), &[known(TOKEN_INPUT_STANDARD, 2)], None, None);
    assert_eq!(r.coverage, PriceCalculationCoverage::Failed);
    assert!(r.lines.is_empty());
}

#[test]
fn image_spec_rows_defaults_and_unknown_results_keep_distinct_evidence() {
    use crate::{
        cost::rate_card::v2::{ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2},
        usage::v2::{ImageSpec, ImageSpecSource, ImageSpecValue},
    };
    let image_item = PriceItemV2 {
        selector: PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        unit_price: UnitPriceV2::SpecTable {
            pricing_quantity: 1,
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
    };
    let p = ValidatedPricingPayloadV4::try_new(
        BillingScene::HostedImageTool,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![image_item],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let spec = |n| ImageSpec {
        width: Some(ImageSpecValue {
            value: n,
            source: ImageSpecSource::ProviderReported,
        }),
        height: Some(ImageSpecValue {
            value: n,
            source: ImageSpecSource::ProviderReported,
        }),
        ..ImageSpec::default()
    };
    let first = spec(1024);
    let other = spec(512);
    let images = [
        PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: Some(&first),
            native_id: Some("image-1"),
        },
        PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: Some(&other),
            native_id: Some("image-2"),
        },
    ];
    let quantities = [known(IMAGE_OUTPUT_FINAL, 2)];
    let input = PriceCalculationInputV4 {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing: &p,
        schedule_match: None,
        scene: p.scene(),
        primary: false,
        quantities: &quantities,
        image_results: &images,
        pricing_at: 100,
        adjustment_factor_ppm: Some(500_000),
    };
    let r = calculate_price_v4(input).unwrap();
    assert_eq!(r.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(r.pre_adjustment_amount_picos, Some(18));
    assert_eq!(r.adjusted_amount_picos, Some(9));
    assert_eq!(
        r.lines[0].image_result_native_id.as_deref(),
        Some("image-1")
    );
    assert_eq!(
        r.lines[1].price_source,
        crate::cost::rate_card::v2::SelectedUnitPriceSourceV2::UnmatchedSpecDefault
    );
    let unknown = [
        PriceCalculationImage {
            spec: None,
            ..images[0]
        },
        images[1],
    ];
    let r = calculate_price_v4(PriceCalculationInputV4 {
        image_results: &unknown,
        ..input
    })
    .unwrap();
    assert_eq!(r.coverage, PriceCalculationCoverage::Partial);
    assert_eq!(r.pre_adjustment_amount_picos, Some(11));
    assert!(
        r.issues
            .iter()
            .any(|i| i.code == CostIssueCodeV4::UnknownSpec)
    );
}

#[test]
fn hypothetical_v4_inputs_keep_unknown_totals_and_explicit_empty_usage_zero() {
    use crate::cost::price_calculation::input::SimulationUsage;
    let p = standard(profile(TierModeV4::InputTotalTokens));
    let selected = p.selected_profile(None).unwrap().1;
    let empty = SimulationUsage::default()
        .normalized_quantities_v4(p.scene(), selected)
        .unwrap();
    assert_eq!(resolve_input_total(&empty), InputTotalV4::Known(0));
    assert_eq!(empty[0].accounting_role, UsageAccountingRole::Detail);
    let usage:SimulationUsage=serde_json::from_value(serde_json::json!({"quantities":[{"key":TOKEN_INPUT_TOTAL,"value":{"state":"UNKNOWN"}},{"key":TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"80"}},{"key":key(UsageCache::Read),"value":{"state":"KNOWN","quantity":"20"}}]})).unwrap();
    let q = usage.normalized_quantities_v4(p.scene(), selected).unwrap();
    assert_eq!(resolve_input_total(&q), InputTotalV4::Unknown);
    let usage:SimulationUsage=serde_json::from_value(serde_json::json!({"quantities":[{"key":TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"80"}},{"key":key(UsageCache::Read),"value":{"state":"KNOWN","quantity":"20"}}]})).unwrap();
    let q = usage.normalized_quantities_v4(p.scene(), selected).unwrap();
    assert_eq!(resolve_input_total(&q), InputTotalV4::Known(100));
}
