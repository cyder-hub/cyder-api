use super::*;
use crate::{
    cost::rate_card::{ChargeTrigger, v2::*},
    usage::v2::{
        ImageSpecSource, ImageSpecValue, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD,
        UsageQuantitySource, UsageUnknownReason,
    },
};

fn known(key: UsageQuantityKey, quantity: u64) -> UsageQuantity {
    UsageQuantity {
        key,
        value: UsageQuantityValue::Known {
            quantity,
            source: UsageQuantitySource::ProviderReported,
        },
        accounting_role: UsageAccountingRole::Chargeable,
    }
}

fn flat(selector: PriceSelectorV2, amount: i64, divisor: i64) -> PriceItemV2 {
    PriceItemV2 {
        selector,
        unit_price: UnitPriceV2::Flat {
            amount_picos: amount,
            pricing_quantity: divisor,
        },
        charge_trigger: (selector == PriceSelectorV2::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
    }
}

fn usage_price(key: UsageQuantityKey, amount: i64, divisor: i64) -> PriceItemV2 {
    flat(PriceSelectorV2::Usage { key }, amount, divisor)
}

fn pricing(scene: BillingScene, items: Vec<PriceItemV2>) -> ValidatedPricingPayloadV2 {
    ValidatedPricingPayloadV2::try_new(
        scene,
        PricingPayloadV2 {
            standard: Some(PriceProfileV2 {
                tier_basis: None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

fn calculate(
    pricing: &ValidatedPricingPayloadV2,
    quantities: &[UsageQuantity],
    primary: bool,
    factor: Option<i64>,
) -> PriceCalculation {
    calculate_price(PriceCalculationInput {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing,
        scene: pricing.scene(),
        primary,
        quantities,
        image_results: &[],
        pricing_at: 100,
        adjustment_factor_ppm: factor,
    })
    .unwrap()
}

#[test]
fn identity_free_price_has_exact_line_then_component_rounding_and_primary_request_count() {
    let card = pricing(
        BillingScene::Conversation,
        vec![
            usage_price(TOKEN_INPUT_STANDARD, 5, 2),
            flat(PriceSelectorV2::RequestCount, 1, 1),
        ],
    );
    let quantities = [known(TOKEN_INPUT_STANDARD, 3)];
    let result = calculate(&card, &quantities, true, Some(500_000));
    assert_eq!(result.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(result.currency.as_str(), "USD");
    assert_eq!(
        result
            .lines
            .iter()
            .map(|line| line.amount_picos)
            .collect::<Vec<_>>(),
        [8, 1]
    );
    assert_eq!(result.lines[1].quantity, 1);
    assert_eq!(result.pre_adjustment_amount_picos, Some(9));
    assert_eq!(result.adjusted_amount_picos, Some(5));
    let secondary = calculate(&card, &quantities, false, None);
    assert_eq!(secondary.lines.len(), 1);
    assert_eq!(secondary.adjusted_amount_picos, Some(8));
    // The scene's validated payload also forbids a hosted tool owning a request fee.
    assert!(
        ValidatedPricingPayloadV2::try_new(
            BillingScene::HostedImageTool,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![flat(PriceSelectorV2::RequestCount, 1, 1)]
                    },
                    tiers: vec![]
                }),
                scheduled: None
            }
        )
        .is_err()
    );
}

#[test]
fn zero_unknown_and_missing_price_keep_distinct_coverage_and_known_portions() {
    let card = pricing(
        BillingScene::Conversation,
        vec![usage_price(TOKEN_INPUT_STANDARD, 7, 1)],
    );
    let zero = calculate(&card, &[known(TOKEN_OUTPUT_STANDARD, 0)], true, None);
    assert_eq!(zero.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(zero.adjusted_amount_picos, Some(0));
    let unknown = UsageQuantity {
        key: TOKEN_OUTPUT_STANDARD,
        value: UsageQuantityValue::Unknown {
            reason: UsageUnknownReason::NotObserved,
        },
        accounting_role: UsageAccountingRole::Chargeable,
    };
    let all_unknown = calculate(&card, &[unknown], true, None);
    assert_eq!(all_unknown.coverage, PriceCalculationCoverage::Unknown);
    assert_eq!(all_unknown.issues[0].code, CostIssueCodeV4::MissingUsage);
    let partial = calculate(
        &card,
        &[
            known(TOKEN_INPUT_STANDARD, 2),
            known(TOKEN_OUTPUT_STANDARD, 1),
        ],
        true,
        None,
    );
    assert_eq!(partial.coverage, PriceCalculationCoverage::Partial);
    assert_eq!(partial.adjusted_amount_picos, Some(14));
    assert_eq!(partial.issues[0].code, CostIssueCodeV4::MissingPrice);
}

#[test]
fn cached_total_selects_tier_but_reconciliation_and_detail_never_add_charges() {
    let card = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(PriceProfileV2 {
                tier_basis: Some(TOKEN_INPUT_TOTAL),
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![usage_price(TOKEN_INPUT_STANDARD, 1, 1)],
                },
                tiers: vec![PriceBandV2 {
                    min_basis_quantity: 100,
                    items: vec![usage_price(TOKEN_INPUT_STANDARD, 2, 1)],
                }],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let mut quantities = vec![
        known(TOKEN_INPUT_STANDARD, 60),
        known(
            UsageQuantityKey {
                cache: UsageCache::Read,
                ..TOKEN_INPUT_TOTAL
            },
            30,
        ),
        known(
            UsageQuantityKey {
                cache: UsageCache::Write,
                ..TOKEN_INPUT_TOTAL
            },
            20,
        ),
    ];
    quantities[1].accounting_role = UsageAccountingRole::Detail;
    quantities[2].accounting_role = UsageAccountingRole::ReconciliationTotal;
    let result = calculate(&card, &quantities, true, None);
    assert_eq!(result.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(result.lines.len(), 1);
    assert_eq!(result.adjusted_amount_picos, Some(120));
    quantities[1].value = UsageQuantityValue::Unknown {
        reason: UsageUnknownReason::NotObserved,
    };
    let unknown = calculate(&card, &quantities, true, None);
    assert!(
        unknown
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::TierBasisUnknown)
    );
}

fn pixel_spec(size: u32) -> ImageSpec {
    ImageSpec {
        width: Some(ImageSpecValue {
            value: size,
            source: ImageSpecSource::ProviderReported,
        }),
        height: Some(ImageSpecValue {
            value: size,
            source: ImageSpecSource::ProviderReported,
        }),
        resolution_tier: None,
        quality: None,
    }
}

#[test]
fn image_spec_match_default_missing_and_count_conflict_share_the_production_rules() {
    let spec_item = |default| PriceItemV2 {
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
                amount_picos: 25,
            }],
            unmatched_spec_default_price: default,
        },
        charge_trigger: None,
    };
    let exact = pixel_spec(1024);
    let other = pixel_spec(512);
    let images = [
        PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: Some(&exact),
            native_id: None,
        },
        PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: Some(&other),
            native_id: None,
        },
    ];
    let qty = [known(IMAGE_OUTPUT_FINAL, 2)];
    let currency = CurrencyCode::parse("CNY").unwrap();
    let run = |card: &ValidatedPricingPayloadV2,
               images: &[PriceCalculationImage<'_>],
               quantity: &[UsageQuantity]| {
        calculate_price(PriceCalculationInput {
            currency: &currency,
            pricing: card,
            scene: BillingScene::ImageGeneration,
            primary: true,
            quantities: quantity,
            image_results: images,
            pricing_at: 0,
            adjustment_factor_ppm: None,
        })
        .unwrap()
    };
    let card = pricing(BillingScene::ImageGeneration, vec![spec_item(Some(10))]);
    let result = run(&card, &images, &qty);
    assert_eq!(result.adjusted_amount_picos, Some(35));
    assert_eq!(result.coverage, PriceCalculationCoverage::Complete);
    let card = pricing(BillingScene::ImageGeneration, vec![spec_item(None)]);
    let missing = run(&card, &images, &qty);
    assert_eq!(missing.adjusted_amount_picos, Some(25));
    assert_eq!(missing.coverage, PriceCalculationCoverage::Partial);
    assert!(
        missing
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::UnmatchedSpec)
    );
    let conflict = run(&card, &images[..1], &qty);
    assert!(
        conflict
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::ImageQuantityConflict)
    );
    let unknown_spec = [PriceCalculationImage {
        spec: None,
        ..images[0]
    }];
    assert!(
        run(&card, &unknown_spec, &[known(IMAGE_OUTPUT_FINAL, 1)])
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::UnknownSpec)
    );
    let flat_card = pricing(
        BillingScene::HostedImageTool,
        vec![usage_price(IMAGE_OUTPUT_FINAL, 3, 2)],
    );
    let flat = calculate(&flat_card, &[known(IMAGE_OUTPUT_FINAL, 3)], false, None);
    assert_eq!(flat.adjusted_amount_picos, Some(5));
    assert!(flat.issues.is_empty());
}

#[test]
fn overflow_and_invalid_context_remain_explicit_without_floating_point_amounts() {
    let card = pricing(
        BillingScene::Conversation,
        vec![usage_price(TOKEN_INPUT_STANDARD, i64::MAX, 1)],
    );
    let line_overflow = calculate(&card, &[known(TOKEN_INPUT_STANDARD, 2)], true, None);
    assert_eq!(line_overflow.coverage, PriceCalculationCoverage::Failed);
    assert!(
        line_overflow
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::Overflow)
    );
    let adjusted = calculate(
        &card,
        &[known(TOKEN_INPUT_STANDARD, 1)],
        true,
        Some(10_000_000),
    );
    assert_eq!(adjusted.pre_adjustment_amount_picos, Some(i64::MAX));
    assert_eq!(adjusted.adjusted_amount_picos, None);
    assert!(adjusted.overflowed);
    let currency = CurrencyCode::parse("USD").unwrap();
    let input = PriceCalculationInput {
        currency: &currency,
        pricing: &card,
        scene: BillingScene::Conversation,
        primary: true,
        quantities: &[],
        image_results: &[],
        pricing_at: 0,
        adjustment_factor_ppm: None,
    };
    assert_eq!(
        calculate_price(PriceCalculationInput {
            scene: BillingScene::Embedding,
            ..input
        })
        .unwrap_err(),
        RatingV4Error::InvalidContext
    );
    assert_eq!(
        calculate_price(PriceCalculationInput {
            pricing_at: -1,
            ..input
        })
        .unwrap_err(),
        RatingV4Error::InvalidContext
    );
    assert_eq!(
        calculate_price(PriceCalculationInput {
            adjustment_factor_ppm: Some(-1),
            ..input
        })
        .unwrap_err(),
        RatingV4Error::InvalidAdjustment
    );
}
