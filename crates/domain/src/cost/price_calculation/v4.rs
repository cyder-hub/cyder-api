//! Current V4 arithmetic. Historical V2/V3 arithmetic remains byte-compatible.
use super::{
    PriceCalculation, PriceCalculationCoverage, PriceCalculationImage, PriceCalculationIssue,
    apply_pricing_adjustment, calculate_line_amount, checked_line_sum, issue, push_selection_issue,
};
use crate::{
    cost::{
        rate_card::{
            CurrencyCode,
            v2::{PriceSelectionError, PriceSelectorV2},
            v4::{PriceProfileV4, TierModeV4, ValidatedPricingPayloadV4},
        },
        rating::v4::{CostIssueCodeV4, CostLineV4, MAX_COST_LINES_V4, RatingV4Error},
    },
    model::BillingScene,
    usage::v2::{
        IMAGE_OUTPUT_FINAL, TOKEN_INPUT_TOTAL, UsageAccountingRole, UsageCache, UsageQuantity,
        UsageQuantityValue,
    },
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    content = "quantity",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub enum InputTotalV4 {
    Known(u64),
    Missing,
    Unknown,
    NotApplicable,
    Overflow,
}
impl InputTotalV4 {
    pub const fn quantity(self) -> Option<u64> {
        match self {
            Self::Known(q) => Some(q),
            _ => None,
        }
    }
}
/// An explicit aggregate always wins, including Unknown/NotApplicable.
/// Only absent aggregates use the existing mutually exclusive cache partitions;
/// absent partitions are not applicable, while an explicit unknown blocks the sum.
pub fn resolve_input_total(quantities: &[UsageQuantity]) -> InputTotalV4 {
    let state = |value: UsageQuantityValue| match value {
        UsageQuantityValue::Known { quantity, .. } if quantity <= i64::MAX as u64 => {
            InputTotalV4::Known(quantity)
        }
        UsageQuantityValue::Known { .. } => InputTotalV4::Overflow,
        UsageQuantityValue::Unknown {
            reason: crate::usage::v2::UsageUnknownReason::ArithmeticOverflow,
        } => InputTotalV4::Overflow,
        UsageQuantityValue::Unknown { .. } => InputTotalV4::Unknown,
        UsageQuantityValue::NotApplicable => InputTotalV4::NotApplicable,
    };
    if let Some(total) = quantities.iter().find(|q| q.key == TOKEN_INPUT_TOTAL) {
        return state(total.value);
    }
    let mut seen = false;
    let mut known = false;
    let mut total = 0_u64;
    for cache in [UsageCache::Uncached, UsageCache::Read, UsageCache::Write] {
        let key = crate::usage::v2::UsageQuantityKey {
            cache,
            ..TOKEN_INPUT_TOTAL
        };
        let Some(q) = quantities.iter().find(|q| q.key == key) else {
            continue;
        };
        seen = true;
        match state(q.value) {
            InputTotalV4::Known(quantity) => {
                known = true;
                let Some(sum) = total
                    .checked_add(quantity)
                    .filter(|v| *v <= i64::MAX as u64)
                else {
                    return InputTotalV4::Overflow;
                };
                total = sum;
            }
            InputTotalV4::Unknown => return InputTotalV4::Unknown,
            InputTotalV4::Overflow => return InputTotalV4::Overflow,
            _ => {}
        }
    }
    if known {
        InputTotalV4::Known(total)
    } else if seen {
        InputTotalV4::NotApplicable
    } else {
        InputTotalV4::Missing
    }
}
#[derive(Clone, Copy, Debug)]
pub struct PriceCalculationInputV4<'a> {
    pub currency: &'a CurrencyCode,
    pub pricing: &'a ValidatedPricingPayloadV4,
    pub schedule_match: Option<bool>,
    pub scene: BillingScene,
    pub primary: bool,
    pub quantities: &'a [UsageQuantity],
    pub image_results: &'a [PriceCalculationImage<'a>],
    pub pricing_at: i64,
    pub adjustment_factor_ppm: Option<i64>,
}
pub fn calculate_price_v4(
    input: PriceCalculationInputV4<'_>,
) -> Result<PriceCalculation, RatingV4Error> {
    let PriceCalculationInputV4 {
        currency,
        pricing,
        schedule_match,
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
    let (_, pricing) = pricing
        .selected_profile(schedule_match)
        .map_err(|_| RatingV4Error::InvalidRateCard)?;
    let mut keys = std::collections::BTreeSet::new();
    if quantities.iter().any(|q| !keys.insert(q.key)) {
        return Err(RatingV4Error::InvalidContext);
    }
    let mut issues = Vec::new();
    let basis = resolve_input_total(quantities);
    let basis_quantity = if pricing.tier_mode == TierModeV4::InputTotalTokens {
        basis.quantity()
    } else {
        None
    };
    if pricing.tier_mode == TierModeV4::InputTotalTokens && basis_quantity.is_none() {
        issues.push(issue(
            CostIssueCodeV4::TierBasisUnknown,
            Some(PriceSelectorV2::Usage {
                key: TOKEN_INPUT_TOTAL,
            }),
        ));
        if basis == InputTotalV4::Overflow {
            issues.push(issue(CostIssueCodeV4::Overflow, None));
        }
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
        match pricing
            .select_band(basis_quantity)
            .map(|band| band.items.as_slice())
        {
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
    let (mut pre_adjustment_amount_picos, mut adjusted_amount_picos, arithmetic_overflow) =
        match pre_adjustment {
            Ok(amount) => {
                let factor = adjustment_factor_ppm.unwrap_or(1_000_000);
                match apply_pricing_adjustment(amount, factor) {
                    Ok(adjusted) => (Some(amount), Some(adjusted), false),
                    Err(_) => (Some(amount), None, true),
                }
            }
            Err(_) => (None, None, true),
        };
    let overflowed =
        arithmetic_overflow || issues.iter().any(|i| i.code == CostIssueCodeV4::Overflow);
    if overflowed {
        issues.push(issue(CostIssueCodeV4::Overflow, None));
        pre_adjustment_amount_picos = None;
        adjusted_amount_picos = None;
    } else if lines.is_empty() && !issues.is_empty() {
        pre_adjustment_amount_picos = None;
        adjusted_amount_picos = None;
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
        .select_band(basis_quantity)
        .ok()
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
    pricing: &PriceProfileV4,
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
        match pricing.select_price(selector, basis_quantity, None) {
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
    pricing: &PriceProfileV4,
    _pricing_at: i64,
    selector: PriceSelectorV2,
    quantity: u64,
    basis_quantity: Option<u64>,
    image_spec: Option<&crate::usage::v2::ImageSpec>,
    image_result_native_id: Option<&str>,
    lines: &mut Vec<CostLineV4>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingV4Error> {
    let selected = match pricing.select_price(selector, basis_quantity, image_spec) {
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

#[cfg(test)]
mod tests;
