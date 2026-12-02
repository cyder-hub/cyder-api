use super::super::{PriceCalculationCoverage, PriceCalculationImage};
use super::*;
use crate::cost::price_calculation::{CostIssueCode, RatingError};
use crate::cost::rate_card::{ImageSpecDimensions, ImageSpecKey, ImageSpecPriceRow, PriceSelector};
use crate::usage::observation::ImageSpec;
use crate::usage::observation::{UsageCache, UsageQuantityKey};
use crate::{
    cost::rate_card::*,
    usage::observation::{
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

fn flat(selector: PriceSelector, amount: i64) -> PriceItem {
    PriceItem {
        selector,
        unit_price: UnitPrice::Flat {
            amount_picos: amount,
        },
        charge_trigger: (selector == PriceSelector::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
    }
}

fn usage_price(key: UsageQuantityKey, amount: i64) -> PriceItem {
    flat(PriceSelector::Usage { key }, amount)
}

fn pricing(scene: BillingScene, items: Vec<PriceItem>) -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(
        scene,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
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
    pricing: &ValidatedPricingPayload,
    quantities: &[UsageQuantity],
    primary: bool,
    factor: Option<i64>,
) -> PriceCalculation {
    calculate_price(PriceCalculationInput {
        currency: &CurrencyCode::parse("USD").unwrap(),
        pricing,
        schedule_match: None,
        scene: pricing.scene(),
        primary,
        quantities,
        image_results: &[],
        pricing_at: 100,
        adjustment_factor_permille: factor,
    })
    .unwrap()
}

#[test]
fn identity_free_price_has_exact_line_then_component_rounding_and_primary_request_count() {
    let card = pricing(
        BillingScene::Conversation,
        vec![
            usage_price(TOKEN_INPUT_STANDARD, 2_500_000),
            flat(PriceSelector::RequestCount, 1),
        ],
    );
    let quantities = [known(TOKEN_INPUT_STANDARD, 3)];
    let result = calculate(&card, &quantities, true, Some(500));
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
        ValidatedPricingPayload::try_new(
            BillingScene::HostedImageTool,
            None,
            PricingPayload {
                standard: Some(PriceProfile {
                    tier_mode: TierMode::None,
                    base: PriceBand {
                        min_basis_quantity: 0,
                        items: vec![flat(PriceSelector::RequestCount, 1)]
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
        vec![usage_price(TOKEN_INPUT_STANDARD, 7_000_000)],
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
    assert_eq!(all_unknown.issues[0].code, CostIssueCode::MissingUsage);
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
    assert_eq!(partial.issues[0].code, CostIssueCode::MissingPrice);
}

#[test]
fn cached_total_selects_tier_but_reconciliation_and_detail_never_add_charges() {
    let card = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::InputTotalTokens,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![usage_price(TOKEN_INPUT_STANDARD, 1_000_000)],
                },
                tiers: vec![PriceBand {
                    min_basis_quantity: 100,
                    items: vec![usage_price(TOKEN_INPUT_STANDARD, 2_000_000)],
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
    quantities[1].accounting_role = UsageAccountingRole::ReconciliationTotal;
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
            .any(|issue| issue.code == CostIssueCode::TierBasisUnknown)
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
    let spec_item = |default| PriceItem {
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
    let run = |card: &ValidatedPricingPayload,
               images: &[PriceCalculationImage<'_>],
               quantity: &[UsageQuantity]| {
        calculate_price(PriceCalculationInput {
            currency: &currency,
            pricing: card,
            schedule_match: None,
            scene: BillingScene::ImageGeneration,
            primary: true,
            quantities: quantity,
            image_results: images,
            pricing_at: 0,
            adjustment_factor_permille: None,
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
            .any(|issue| issue.code == CostIssueCode::UnmatchedSpec)
    );
    let conflict = run(&card, &images[..1], &qty);
    assert!(
        conflict
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCode::ImageQuantityConflict)
    );
    let unknown_spec = [PriceCalculationImage {
        spec: None,
        ..images[0]
    }];
    assert!(
        run(&card, &unknown_spec, &[known(IMAGE_OUTPUT_FINAL, 1)])
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCode::UnknownSpec)
    );
    let flat_card = pricing(
        BillingScene::HostedImageTool,
        vec![usage_price(IMAGE_OUTPUT_FINAL, 3)],
    );
    let flat = calculate(&flat_card, &[known(IMAGE_OUTPUT_FINAL, 3)], false, None);
    assert_eq!(flat.adjusted_amount_picos, Some(9));
    assert!(flat.issues.is_empty());
}

#[test]
fn overflow_and_invalid_context_remain_explicit_without_floating_point_amounts() {
    let card = pricing(
        BillingScene::Conversation,
        vec![usage_price(TOKEN_INPUT_STANDARD, i64::MAX)],
    );
    let line_overflow = calculate(&card, &[known(TOKEN_INPUT_STANDARD, 2_000_000)], true, None);
    assert_eq!(line_overflow.coverage, PriceCalculationCoverage::Failed);
    assert!(
        line_overflow
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCode::Overflow)
    );
    let adjusted = calculate(
        &card,
        &[known(TOKEN_INPUT_STANDARD, 1_000_000)],
        true,
        Some(10_000),
    );
    assert_eq!(adjusted.pre_adjustment_amount_picos, None);
    assert_eq!(adjusted.adjusted_amount_picos, None);
    assert!(adjusted.overflowed);
    let currency = CurrencyCode::parse("USD").unwrap();
    let input = PriceCalculationInput {
        currency: &currency,
        pricing: &card,
        schedule_match: None,
        scene: BillingScene::Conversation,
        primary: true,
        quantities: &[],
        image_results: &[],
        pricing_at: 0,
        adjustment_factor_permille: None,
    };
    assert_eq!(
        calculate_price(PriceCalculationInput {
            scene: BillingScene::Embedding,
            ..input
        })
        .unwrap_err(),
        RatingError::InvalidContext
    );
    assert_eq!(
        calculate_price(PriceCalculationInput {
            pricing_at: -1,
            ..input
        })
        .unwrap_err(),
        RatingError::InvalidContext
    );
    assert_eq!(
        calculate_price(PriceCalculationInput {
            adjustment_factor_permille: Some(-1),
            ..input
        })
        .unwrap_err(),
        RatingError::InvalidAdjustment
    );
}
