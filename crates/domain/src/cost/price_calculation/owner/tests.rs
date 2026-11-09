use super::*;
use crate::cost::price_calculation::{CostIssueCode, InputTotal};
use crate::cost::rate_card::{ImageSpecDimensions, ImageSpecKey, ImageSpecPriceRow};
use crate::usage::observation::UsageCache;
use crate::{
    cost::rate_card::{
        ChargeTrigger, PriceBand, PriceItem, PricingPayload, ScheduledPricing, UnitPrice,
    },
    usage::observation::{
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
fn item(selector: PriceSelector, n: i64) -> PriceItem {
    PriceItem {
        selector,
        unit_price: UnitPrice::Flat { amount_picos: n },
        charge_trigger: (selector == PriceSelector::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
    }
}
fn profile(tier: TierMode) -> PriceProfile {
    PriceProfile {
        tier_mode: tier,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![item(PriceSelector::RequestCount, 10)],
        },
        tiers: if tier == TierMode::None {
            vec![]
        } else {
            vec![
                PriceBand {
                    min_basis_quantity: 100,
                    items: vec![item(PriceSelector::RequestCount, 7)],
                },
                PriceBand {
                    min_basis_quantity: 200,
                    items: vec![item(PriceSelector::RequestCount, 3)],
                },
            ]
        },
    }
}
fn standard(p: PriceProfile) -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(p),
            scheduled: None,
        },
    )
    .unwrap()
}
fn calc(
    p: &ValidatedPricingPayload,
    q: &[UsageQuantity],
    matched: Option<bool>,
    factor: Option<i64>,
) -> PriceCalculation {
    calculate_price(PriceCalculationInput {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing: p,
        schedule_match: matched,
        scene: p.scene(),
        primary: true,
        quantities: q,
        image_results: &[],
        pricing_at: 100,
        adjustment_factor_permille: factor,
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
    assert_eq!(resolve_input_total(&q), InputTotal::Known(100));
    assert_eq!(resolve_input_total(&q[1..]), InputTotal::Known(100));
    let mut p = profile(TierMode::InputTotalTokens);
    for band in std::iter::once(&mut p.base).chain(&mut p.tiers) {
        for k in [TOKEN_INPUT_STANDARD, key(UsageCache::Read)] {
            band.items.push(item(PriceSelector::Usage { key: k }, 0));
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
    let p = standard(profile(TierMode::InputTotalTokens));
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
    let mut empty = profile(TierMode::InputTotalTokens);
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
    assert_eq!(resolve_input_total(&q), InputTotal::Unknown);
    let r = calc(
        &standard(profile(TierMode::InputTotalTokens)),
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
            .any(|i| i.code == CostIssueCode::TierBasisUnknown)
    );
}
#[test]
fn absent_unknown_not_applicable_and_overflow_are_distinct() {
    assert_eq!(resolve_input_total(&[]), InputTotal::Missing);
    let mut q = known(TOKEN_INPUT_STANDARD, 0);
    q.value = UsageQuantityValue::NotApplicable;
    assert_eq!(resolve_input_total(&[q.clone()]), InputTotal::Missing);
    q.value = UsageQuantityValue::Unknown {
        reason: UsageUnknownReason::NotObserved,
    };
    assert_eq!(
        resolve_input_total(&[known(key(UsageCache::Read), 20), q]),
        InputTotal::Unknown
    );
    let q = [
        known(TOKEN_INPUT_STANDARD, i64::MAX as u64),
        known(key(UsageCache::Write), 1),
    ];
    assert_eq!(resolve_input_total(&q), InputTotal::Overflow);
    let r = calc(
        &standard(profile(TierMode::InputTotalTokens)),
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
        InputTotal::Known(30)
    );
}
#[test]
fn zero_price_missing_price_and_integer_rounding_remain_distinct() {
    let mut p = profile(TierMode::None);
    p.base.items = vec![item(
        PriceSelector::Usage {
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
            .any(|i| i.code == CostIssueCode::MissingPrice)
    );
    p.base.items[0].unit_price = UnitPrice::Flat {
        amount_picos: 2_500_000,
    };
    p.base.items.push(item(PriceSelector::RequestCount, 1));
    let r = calc(
        &standard(p),
        &[known(TOKEN_INPUT_STANDARD, 3)],
        None,
        Some(500),
    );
    assert_eq!(r.pre_adjustment_amount_picos, Some(9));
    assert_eq!(r.adjusted_amount_picos, Some(5));
}
#[test]
fn scheduled_branch_selection_is_explicit_and_preserves_large_integer_amounts() {
    let mut alternate = profile(TierMode::None);
    alternate.base.items[0] = item(PriceSelector::RequestCount, 9_007_199_254_740_993);
    let p = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(10),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: profile(TierMode::None),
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
        calculate_price(PriceCalculationInput {
            currency: &CurrencyCode::parse("USD").unwrap(),
            pricing: &p,
            schedule_match: None,
            scene: p.scene(),
            primary: true,
            quantities: &[],
            image_results: &[],
            pricing_at: 100,
            adjustment_factor_permille: None
        })
        .is_err()
    );
}
#[test]
fn monetary_overflow_never_clamps_or_selects_a_cheaper_band() {
    let mut p = profile(TierMode::None);
    p.base.items = vec![item(
        PriceSelector::Usage {
            key: TOKEN_INPUT_STANDARD,
        },
        i64::MAX,
    )];
    let r = calc(
        &standard(p),
        &[known(TOKEN_INPUT_STANDARD, 2_000_000)],
        None,
        None,
    );
    assert_eq!(r.coverage, PriceCalculationCoverage::Failed);
    assert!(r.lines.is_empty());
}

#[test]
fn image_spec_rows_defaults_and_unknown_results_keep_distinct_evidence() {
    use crate::usage::observation::{ImageSpec, ImageSpecSource, ImageSpecValue};
    let image_item = PriceItem {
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
    };
    let p = ValidatedPricingPayload::try_new(
        BillingScene::HostedImageTool,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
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
    let input = PriceCalculationInput {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing: &p,
        schedule_match: None,
        scene: p.scene(),
        primary: false,
        quantities: &quantities,
        image_results: &images,
        pricing_at: 100,
        adjustment_factor_permille: Some(500),
    };
    let r = calculate_price(input).unwrap();
    assert_eq!(r.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(r.pre_adjustment_amount_picos, Some(18));
    assert_eq!(r.adjusted_amount_picos, Some(9));
    assert_eq!(
        r.lines[0].image_result_native_id.as_deref(),
        Some("image-1")
    );
    assert_eq!(
        r.lines[1].price_source,
        crate::cost::rate_card::SelectedUnitPriceSource::UnmatchedSpecDefault
    );
    let unknown = [
        PriceCalculationImage {
            spec: None,
            ..images[0]
        },
        images[1],
    ];
    let r = calculate_price(PriceCalculationInput {
        image_results: &unknown,
        ..input
    })
    .unwrap();
    assert_eq!(r.coverage, PriceCalculationCoverage::Partial);
    assert_eq!(r.pre_adjustment_amount_picos, Some(11));
    assert!(
        r.issues
            .iter()
            .any(|i| i.code == CostIssueCode::UnknownSpec)
    );
}

#[test]
fn hypothetical_inputs_keep_unknown_totals_and_explicit_empty_usage_zero() {
    use crate::cost::price_calculation::input::SimulationUsage;
    let p = standard(profile(TierMode::InputTotalTokens));
    let selected = p.selected_profile(None).unwrap().1;
    let empty = SimulationUsage::default()
        .normalized_owner_quantities(p.scene(), selected)
        .unwrap();
    assert_eq!(resolve_input_total(&empty), InputTotal::Known(0));
    assert_eq!(
        empty[0].accounting_role,
        UsageAccountingRole::ReconciliationTotal
    );
    let usage:SimulationUsage=serde_json::from_value(serde_json::json!({"quantities":[{"key":UsageQuantityKey { purpose: crate::usage::observation::UsagePurpose::ProviderTotal, ..TOKEN_INPUT_TOTAL },"value":{"state":"UNKNOWN"}},{"key":TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"80"}},{"key":key(UsageCache::Read),"value":{"state":"KNOWN","quantity":"20"}}]})).unwrap();
    let q = usage
        .normalized_owner_quantities(p.scene(), selected)
        .unwrap();
    assert_eq!(resolve_input_total(&q), InputTotal::Unknown);
    let usage:SimulationUsage=serde_json::from_value(serde_json::json!({"quantities":[{"key":TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"80"}},{"key":key(UsageCache::Read),"value":{"state":"KNOWN","quantity":"20"}}]})).unwrap();
    let q = usage
        .normalized_owner_quantities(p.scene(), selected)
        .unwrap();
    assert_eq!(resolve_input_total(&q), InputTotal::Known(100));
}

#[test]
fn all_modality_cache_partitions_cannot_wrap_the_signed_or_unsigned_tier_basis() {
    use crate::usage::observation::UsageModality;
    let quantities = [UsageModality::Text, UsageModality::Image]
        .into_iter()
        .flat_map(|modality| {
            [UsageCache::Uncached, UsageCache::Read, UsageCache::Write]
                .into_iter()
                .map(move |cache| {
                    known(
                        UsageQuantityKey {
                            modality,
                            cache,
                            ..TOKEN_INPUT_STANDARD
                        },
                        i64::MAX as u64,
                    )
                })
        })
        .collect::<Vec<_>>();
    assert_eq!(resolve_input_total(&quantities), InputTotal::Overflow);
    assert_eq!(
        resolve_input_total(&[known(TOKEN_INPUT_STANDARD, u64::MAX)]),
        InputTotal::Overflow
    );
}
