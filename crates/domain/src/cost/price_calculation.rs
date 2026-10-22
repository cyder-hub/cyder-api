//! Deterministic original-currency price arithmetic, independent of persisted identities.

use crate::{
    cost::{
        checked_divide_half_up,
        rate_card::{
            CurrencyCode,
            v2::{PriceSelectionError, PriceSelectorV2, ValidatedPricingPayloadV2},
        },
        rating::v4::{CostIssueCodeV4, CostLineV4, MAX_COST_LINES_V4, RatingV4Error},
    },
    model::BillingScene,
    usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageSpec, TOKEN_INPUT_TOTAL, UsageAccountingRole, UsageCache,
        UsageQuantity, UsageQuantityKey, UsageQuantityValue,
    },
};
use serde::Serialize;

pub mod input;
pub mod v4;
pub mod v5;

/// A calculation image needs a specification and disposition, never model or request identity.
/// The optional native label is copied to the result line for production evidence compatibility.
#[derive(Clone, Copy, Debug)]
pub struct PriceCalculationImage<'a> {
    pub final_output: bool,
    pub upstream_produced: bool,
    pub spec: Option<&'a ImageSpec>,
    pub native_id: Option<&'a str>,
}

#[derive(Clone, Copy, Debug)]
pub struct PriceCalculationInput<'a> {
    pub currency: &'a CurrencyCode,
    pub pricing: &'a ValidatedPricingPayloadV2,
    pub scene: BillingScene,
    pub primary: bool,
    pub quantities: &'a [UsageQuantity],
    pub image_results: &'a [PriceCalculationImage<'a>],
    pub pricing_at: i64,
    pub adjustment_factor_ppm: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceCalculationCoverage {
    Complete,
    Partial,
    Unknown,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceCalculationIssue {
    pub code: CostIssueCodeV4,
    pub selector: Option<PriceSelectorV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceCalculation {
    pub currency: CurrencyCode,
    pub tier_basis_quantity: Option<u64>,
    pub selected_tier_min_quantity: Option<i64>,
    pub coverage: PriceCalculationCoverage,
    pub pre_adjustment_amount_picos: Option<i64>,
    pub adjusted_amount_picos: Option<i64>,
    pub lines: Vec<CostLineV4>,
    pub issues: Vec<PriceCalculationIssue>,
    pub overflowed: bool,
}

pub fn calculate_price(
    input: PriceCalculationInput<'_>,
) -> Result<PriceCalculation, RatingV4Error> {
    let PriceCalculationInput {
        currency,
        pricing,
        scene,
        primary,
        quantities,
        image_results,
        pricing_at,
        adjustment_factor_ppm,
    } = input;
    if pricing.scene() != scene || pricing_at < 0 {
        return Err(RatingV4Error::InvalidContext);
    }
    if adjustment_factor_ppm.is_some_and(|factor| !(0..=10_000_000).contains(&factor)) {
        return Err(RatingV4Error::InvalidAdjustment);
    }
    let mut issues = Vec::new();
    let basis_key = pricing
        .tier_basis_at(pricing_at)
        .map_err(map_selection_error)?;
    let basis_quantity = basis_key.and_then(|key| tier_basis_quantity(quantities, key));
    if basis_key.is_some() && basis_quantity.is_none() {
        issues.push(issue(
            CostIssueCodeV4::TierBasisUnknown,
            basis_key.map(|key| PriceSelectorV2::Usage { key }),
        ));
    }
    let mut lines = Vec::new();
    for quantity in quantities
        .iter()
        .filter(|quantity| quantity.accounting_role == UsageAccountingRole::Chargeable)
    {
        rate_quantity(
            pricing,
            pricing_at,
            basis_quantity,
            quantity,
            image_results,
            &mut lines,
            &mut issues,
        )?;
    }
    if primary {
        match pricing.selected_items(pricing_at, basis_quantity) {
            Ok(items)
                if items
                    .iter()
                    .any(|item| item.selector == PriceSelectorV2::RequestCount) =>
            {
                rate_known_quantity(
                    pricing,
                    pricing_at,
                    PriceSelectorV2::RequestCount,
                    1,
                    basis_quantity,
                    None,
                    None,
                    &mut lines,
                    &mut issues,
                )?;
            }
            Ok(_) => {}
            Err(error) => push_selection_issue(&mut issues, None, error),
        }
    }
    if lines.len() > MAX_COST_LINES_V4 {
        return Err(RatingV4Error::LineLimitExceeded);
    }
    let pre_adjustment = checked_line_sum(&lines);
    let (pre_adjustment_amount_picos, adjusted_amount_picos, overflowed) = match pre_adjustment {
        Ok(amount) => {
            let factor = adjustment_factor_ppm.unwrap_or(1_000_000);
            match apply_pricing_adjustment(amount, factor) {
                Ok(adjusted) => (Some(amount), Some(adjusted), false),
                Err(_) => (Some(amount), None, true),
            }
        }
        Err(_) => (None, None, true),
    };
    if overflowed {
        issues.push(issue(CostIssueCodeV4::Overflow, None));
    }
    issues.sort_by_key(|issue| (issue.code, issue.selector));
    issues.dedup();
    let coverage = if overflowed
        || issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::Overflow)
    {
        PriceCalculationCoverage::Failed
    } else if issues.is_empty() {
        PriceCalculationCoverage::Complete
    } else if lines.is_empty() {
        PriceCalculationCoverage::Unknown
    } else {
        PriceCalculationCoverage::Partial
    };
    let selected_tier_min_quantity = pricing
        .profile_at(pricing_at)
        .ok()
        .and_then(|(_, profile)| profile.select_band(basis_quantity).ok())
        .map(|band| band.min_basis_quantity);
    Ok(PriceCalculation {
        currency: currency.clone(),
        tier_basis_quantity: basis_quantity,
        selected_tier_min_quantity,
        coverage,
        pre_adjustment_amount_picos,
        adjusted_amount_picos,
        lines,
        issues,
        overflowed,
    })
}

#[allow(clippy::too_many_arguments)]
fn rate_quantity(
    pricing: &ValidatedPricingPayloadV2,
    pricing_at: i64,
    basis_quantity: Option<u64>,
    quantity: &UsageQuantity,
    image_results: &[PriceCalculationImage<'_>],
    lines: &mut Vec<CostLineV4>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingV4Error> {
    let selector = PriceSelectorV2::Usage { key: quantity.key };
    let UsageQuantityValue::Known { quantity, .. } = quantity.value else {
        if matches!(quantity.value, UsageQuantityValue::Unknown { .. }) {
            issues.push(issue(CostIssueCodeV4::MissingUsage, Some(selector)));
        }
        return Ok(());
    };
    if quantity == 0 {
        // A known zero quantity cannot add a charge, even when its selector
        // has no price in the current Rate Card.
        return Ok(());
    }
    if selector
        == (PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        })
    {
        match pricing.select_price(pricing_at, selector, basis_quantity, None) {
            Ok(_) => {
                return rate_known_quantity(
                    pricing,
                    pricing_at,
                    selector,
                    quantity,
                    basis_quantity,
                    None,
                    None,
                    lines,
                    issues,
                );
            }
            Err(PriceSelectionError::UnknownSpec) => {
                let final_results = image_results
                    .iter()
                    .filter(|result| result.final_output && result.upstream_produced)
                    .collect::<Vec<_>>();
                if usize::try_from(quantity).ok() != Some(final_results.len()) {
                    issues.push(issue(
                        CostIssueCodeV4::ImageQuantityConflict,
                        Some(selector),
                    ));
                }
                for result in final_results {
                    rate_known_quantity(
                        pricing,
                        pricing_at,
                        selector,
                        1,
                        basis_quantity,
                        result.spec,
                        result.native_id,
                        lines,
                        issues,
                    )?;
                }
                return Ok(());
            }
            Err(error) => {
                push_selection_issue(issues, Some(selector), error);
                return Ok(());
            }
        }
    }
    rate_known_quantity(
        pricing,
        pricing_at,
        selector,
        quantity,
        basis_quantity,
        None,
        None,
        lines,
        issues,
    )
}

#[allow(clippy::too_many_arguments)]
fn rate_known_quantity(
    pricing: &ValidatedPricingPayloadV2,
    pricing_at: i64,
    selector: PriceSelectorV2,
    quantity: u64,
    basis_quantity: Option<u64>,
    image_spec: Option<&crate::usage::v2::ImageSpec>,
    image_result_native_id: Option<&str>,
    lines: &mut Vec<CostLineV4>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingV4Error> {
    let selected = match pricing.select_price(pricing_at, selector, basis_quantity, image_spec) {
        Ok(selected) => selected,
        Err(error) => {
            push_selection_issue(issues, Some(selector), error);
            return Ok(());
        }
    };
    let amount = calculate_line_amount(selected.amount_picos, quantity, selected.pricing_quantity);
    let amount_picos = match amount {
        Ok(value) => value,
        Err(_) => {
            issues.push(issue(CostIssueCodeV4::Overflow, Some(selector)));
            return Ok(());
        }
    };
    let ordinal = u16::try_from(lines.len()).map_err(|_| RatingV4Error::LineLimitExceeded)?;
    lines.push(CostLineV4 {
        ordinal,
        selector,
        quantity,
        unit_amount_picos: selected.amount_picos,
        pricing_quantity: selected.pricing_quantity,
        amount_picos,
        price_source: selected.source,
        image_result_native_id: image_result_native_id.map(str::to_owned),
    });
    Ok(())
}

fn calculate_line_amount(
    unit_amount_picos: i64,
    quantity: u64,
    pricing_quantity: i64,
) -> Result<i64, RatingV4Error> {
    if unit_amount_picos < 0 || pricing_quantity <= 0 || quantity > i64::MAX as u64 {
        return Err(RatingV4Error::ArithmeticOverflow);
    }
    let numerator = i128::from(unit_amount_picos)
        .checked_mul(i128::from(quantity))
        .ok_or(RatingV4Error::ArithmeticOverflow)?;
    checked_divide_half_up(numerator, i128::from(pricing_quantity))
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(RatingV4Error::ArithmeticOverflow)
}

/// Apply the production adjustment and its one half-up rounding boundary.
/// Retained read projections also use this to detect inconsistent evidence.
pub fn apply_pricing_adjustment(amount_picos: i64, factor_ppm: i64) -> Result<i64, RatingV4Error> {
    if amount_picos < 0 || !(0..=10_000_000).contains(&factor_ppm) {
        return Err(RatingV4Error::ArithmeticOverflow);
    }
    let numerator = i128::from(amount_picos)
        .checked_mul(i128::from(factor_ppm))
        .ok_or(RatingV4Error::ArithmeticOverflow)?;
    checked_divide_half_up(numerator, 1_000_000)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(RatingV4Error::ArithmeticOverflow)
}

fn checked_line_sum(lines: &[CostLineV4]) -> Result<i64, RatingV4Error> {
    lines.iter().try_fold(0_i64, |sum, line| {
        sum.checked_add(line.amount_picos)
            .ok_or(RatingV4Error::ArithmeticOverflow)
    })
}

pub(crate) fn tier_basis_quantity(
    quantities: &[UsageQuantity],
    key: UsageQuantityKey,
) -> Option<u64> {
    if let Some(quantity) = quantities.iter().find(|quantity| quantity.key == key) {
        return quantity.value.quantity();
    }
    if key != TOKEN_INPUT_TOTAL {
        return None;
    }

    let mut applicable = false;
    let mut total = 0_u64;
    for cache in [UsageCache::Uncached, UsageCache::Read, UsageCache::Write] {
        let partition = UsageQuantityKey {
            cache,
            ..TOKEN_INPUT_TOTAL
        };
        let Some(quantity) = quantities.iter().find(|quantity| quantity.key == partition) else {
            continue;
        };
        match quantity.value {
            UsageQuantityValue::Known { quantity, .. } => {
                applicable = true;
                total = total.checked_add(quantity)?;
            }
            UsageQuantityValue::Unknown { .. } => return None,
            UsageQuantityValue::NotApplicable => {}
        }
    }
    applicable.then_some(total)
}

fn issue(code: CostIssueCodeV4, selector: Option<PriceSelectorV2>) -> PriceCalculationIssue {
    PriceCalculationIssue { code, selector }
}

fn push_selection_issue(
    issues: &mut Vec<PriceCalculationIssue>,
    selector: Option<PriceSelectorV2>,
    error: PriceSelectionError,
) {
    let code = match error {
        PriceSelectionError::UnknownTierBasis => CostIssueCodeV4::TierBasisUnknown,
        PriceSelectionError::MissingPrice => CostIssueCodeV4::MissingPrice,
        PriceSelectionError::UnknownSpec => CostIssueCodeV4::UnknownSpec,
        PriceSelectionError::UnmatchedSpec => CostIssueCodeV4::UnmatchedSpec,
        PriceSelectionError::InvalidTimestamp => CostIssueCodeV4::MissingPrice,
    };
    issues.push(issue(code, selector));
}

fn map_selection_error(error: PriceSelectionError) -> RatingV4Error {
    match error {
        PriceSelectionError::InvalidTimestamp => RatingV4Error::InvalidContext,
        _ => RatingV4Error::InvalidRateCard,
    }
}

#[cfg(test)]
mod tests;
