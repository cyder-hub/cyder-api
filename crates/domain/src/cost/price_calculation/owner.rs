//! Fixed-unit owner calculation with one adjustment and half-up rounding.
use super::{
    PriceCalculationCoverage, PriceCalculationImage, PriceCalculationIssue, calculate_line_amount,
    issue, push_selection_issue,
};
use crate::cost::price_calculation::{CostIssueCode, InputTotal, MAX_COST_LINES, RatingError};
use crate::cost::rate_card::{PriceSelectionError, PriceSelector};
use crate::request_evidence::facts::{BillingUsage, BillingUsageRole, Nonnegative};
use crate::{
    cost::rate_card::{
        CurrencyCode, PriceProfile, TierMode, ValidatedPricingPayload, fixed_pricing_quantity,
        validate_pricing_currency,
    },
    model::BillingScene,
    usage::observation::{
        IMAGE_OUTPUT_FINAL, TOKEN_INPUT_TOTAL, UsageAccountingRole, UsageQuantity,
        UsageQuantityValue,
    },
};
use serde::Serialize;

/// All-modal input totals and cache partitions use the same reconciler as
/// format 22 list summaries. Provider totals do not become extra charges.
pub fn resolve_input_total(quantities: &[UsageQuantity]) -> InputTotal {
    let mut usage = Vec::new();
    for q in quantities {
        let (quantity, source, unknown_reason) = match q.value {
            UsageQuantityValue::Known { quantity, source } => {
                let Ok(n) = i64::try_from(quantity) else {
                    return InputTotal::Overflow;
                };
                (
                    Some(Nonnegative::try_new(n).expect("nonnegative quantity")),
                    Some(source),
                    None,
                )
            }
            UsageQuantityValue::Unknown { reason } => (None, None, Some(reason)),
            UsageQuantityValue::NotApplicable => continue,
        };
        usage.push(BillingUsage {
            measure: q.key.measure,
            direction: q.key.direction,
            modality: q.key.modality,
            cache_kind: q.key.cache,
            purpose: q.key.purpose,
            accounting_role: match q.accounting_role {
                UsageAccountingRole::Chargeable => Some(BillingUsageRole::Chargeable),
                UsageAccountingRole::Detail => Some(BillingUsageRole::Detail),
                UsageAccountingRole::ReconciliationTotal => None,
            },
            quantity,
            source,
            unknown_reason,
            price: None,
            issues: vec![],
        });
    }
    match crate::usage::reconcile::pricing_input_total(&usage) {
        Ok(Some(q)) => InputTotal::Known(q),
        Ok(None)
            if usage.iter().any(|q| {
                q.measure == crate::usage::observation::UsageMeasure::Token
                    && q.direction == crate::usage::observation::UsageDirection::Input
            }) =>
        {
            InputTotal::Unknown
        }
        Ok(None) => InputTotal::Missing,
        Err(_) => InputTotal::Overflow,
    }
}

/// Internal calculation lines have no configurable/persisted pricing base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceLine {
    pub selector: PriceSelector,
    pub quantity: u64,
    pub unit_amount_picos: i64,
    pub amount_picos: i64,
    pub price_source: crate::cost::rate_card::SelectedUnitPriceSource,
    pub image_result_native_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceCalculation {
    pub currency: CurrencyCode,
    pub tier_basis_quantity: Option<u64>,
    pub selected_tier_min_quantity: Option<i64>,
    pub coverage: PriceCalculationCoverage,
    pub pre_adjustment_amount_picos: Option<i128>,
    pub adjusted_amount_picos: Option<i64>,
    pub lines: Vec<PriceLine>,
    pub issues: Vec<PriceCalculationIssue>,
    pub overflowed: bool,
}
fn checked_line_sum(lines: &[PriceLine]) -> Result<i128, RatingError> {
    lines.iter().try_fold(0_i128, |sum, line| {
        sum.checked_add(i128::from(line.amount_picos))
            .ok_or(RatingError::ArithmeticOverflow)
    })
}

#[derive(Clone, Copy, Debug)]
pub struct PriceCalculationInput<'a> {
    pub currency: &'a CurrencyCode,
    pub pricing: &'a ValidatedPricingPayload,
    pub schedule_match: Option<bool>,
    pub scene: BillingScene,
    pub primary: bool,
    pub quantities: &'a [UsageQuantity],
    pub image_results: &'a [PriceCalculationImage<'a>],
    pub pricing_at: i64,
    pub adjustment_factor_permille: Option<i64>,
}
pub fn calculate_price(input: PriceCalculationInput<'_>) -> Result<PriceCalculation, RatingError> {
    let PriceCalculationInput {
        currency,
        pricing,
        schedule_match,
        scene,
        primary,
        quantities,
        image_results,
        pricing_at,
        adjustment_factor_permille,
    } = input;
    if validate_pricing_currency(currency).is_err() || pricing.scene() != scene || pricing_at < 0 {
        return Err(RatingError::InvalidContext);
    }
    if adjustment_factor_permille.is_some_and(|factor| !(0..=1_000_000).contains(&factor)) {
        return Err(RatingError::InvalidAdjustment);
    }
    let (_, pricing) = pricing
        .selected_profile(schedule_match)
        .map_err(|_| RatingError::InvalidRateCard)?;
    let mut keys = std::collections::BTreeSet::new();
    if quantities.iter().any(|q| !keys.insert(q.key)) {
        return Err(RatingError::InvalidContext);
    }
    let mut issues = Vec::new();
    // A configured zero quantity is a known contribution even when another
    // item is unknown. Unconfigured nominal zeros are not priced contributions.
    let known_priced_zero = quantities.iter().any(|q| {
        q.accounting_role == UsageAccountingRole::Chargeable
            && q.value.quantity() == Some(0)
            && pricing
                .base
                .items
                .iter()
                .any(|i| i.selector == PriceSelector::Usage { key: q.key })
            && (q.key != IMAGE_OUTPUT_FINAL
                || !image_results
                    .iter()
                    .any(|i| i.final_output && i.upstream_produced))
    });
    let basis = resolve_input_total(quantities);
    let basis_quantity = if pricing.tier_mode == TierMode::InputTotalTokens {
        basis.quantity()
    } else {
        None
    };
    if pricing.tier_mode == TierMode::InputTotalTokens && basis_quantity.is_none() {
        issues.push(issue(
            CostIssueCode::TierBasisUnknown,
            Some(PriceSelector::Usage {
                key: TOKEN_INPUT_TOTAL,
            }),
        ));
        if basis == InputTotal::Overflow {
            issues.push(issue(CostIssueCode::Overflow, None));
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
                    .any(|item| item.selector == PriceSelector::RequestCount) =>
            {
                rate_known_quantity(
                    pricing,
                    pricing_at,
                    PriceSelector::RequestCount,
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
    if lines.len() > MAX_COST_LINES {
        return Err(RatingError::LineLimitExceeded);
    }
    let pre_adjustment = checked_line_sum(&lines);
    let (mut pre_adjustment_amount_picos, mut adjusted_amount_picos, arithmetic_overflow) =
        match pre_adjustment {
            Ok(amount) => {
                let factor = adjustment_factor_permille.unwrap_or(1_000);
                let adjusted = super::apply_pricing_adjustment(amount, factor);
                match adjusted {
                    Ok(adjusted) => (Some(amount), Some(adjusted), false),
                    Err(_) => (Some(amount), None, true),
                }
            }
            Err(_) => (None, None, true),
        };
    let overflowed =
        arithmetic_overflow || issues.iter().any(|i| i.code == CostIssueCode::Overflow);
    if overflowed {
        issues.push(issue(CostIssueCode::Overflow, None));
        pre_adjustment_amount_picos = None;
        adjusted_amount_picos = None;
    } else if lines.is_empty() && !issues.is_empty() && !known_priced_zero {
        pre_adjustment_amount_picos = None;
        adjusted_amount_picos = None;
    }
    issues.sort_by_key(|issue| (issue.code, issue.selector));
    issues.dedup();
    let coverage = if overflowed
        || issues
            .iter()
            .any(|issue| issue.code == CostIssueCode::Overflow)
    {
        PriceCalculationCoverage::Failed
    } else if issues.is_empty() {
        PriceCalculationCoverage::Complete
    } else if lines.is_empty() && !known_priced_zero {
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
    pricing: &PriceProfile,
    pricing_at: i64,
    basis_quantity: Option<u64>,
    quantity: &UsageQuantity,
    image_results: &[PriceCalculationImage<'_>],
    lines: &mut Vec<PriceLine>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingError> {
    let selector = PriceSelector::Usage { key: quantity.key };
    if quantity.key == IMAGE_OUTPUT_FINAL
        && matches!(quantity.value, UsageQuantityValue::Unknown { .. })
        && matches!(
            pricing.select_price(selector, basis_quantity, None),
            Err(PriceSelectionError::UnknownSpec)
        )
    {
        issues.push(issue(CostIssueCode::MissingUsage, Some(selector)));
        let mut found = false;
        for result in image_results
            .iter()
            .filter(|r| r.final_output && r.upstream_produced)
        {
            found = true;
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
        if !found {
            issues.push(issue(CostIssueCode::UnknownSpec, Some(selector)));
        }
        return Ok(());
    }
    let UsageQuantityValue::Known { quantity, .. } = quantity.value else {
        if matches!(quantity.value, UsageQuantityValue::Unknown { .. }) {
            issues.push(issue(CostIssueCode::MissingUsage, Some(selector)));
        }
        return Ok(());
    };
    if quantity == 0
        && !(selector
            == (PriceSelector::Usage {
                key: IMAGE_OUTPUT_FINAL,
            })
            && image_results
                .iter()
                .any(|i| i.final_output && i.upstream_produced)
            && matches!(
                pricing.select_price(selector, basis_quantity, None),
                Err(PriceSelectionError::UnknownSpec)
            ))
    {
        // A known zero quantity cannot add a charge, even when its selector
        // has no price in the current Rate Card.
        return Ok(());
    }
    if selector
        == (PriceSelector::Usage {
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
                    issues.push(issue(CostIssueCode::ImageQuantityConflict, Some(selector)));
                }
                if final_results.is_empty() {
                    issues.push(issue(CostIssueCode::UnknownSpec, Some(selector)));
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
    pricing: &PriceProfile,
    _pricing_at: i64,
    selector: PriceSelector,
    quantity: u64,
    basis_quantity: Option<u64>,
    image_spec: Option<&crate::usage::observation::ImageSpec>,
    image_result_native_id: Option<&str>,
    lines: &mut Vec<PriceLine>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingError> {
    let selected = match pricing.select_price(selector, basis_quantity, image_spec) {
        Ok(selected) => selected,
        Err(error) => {
            push_selection_issue(issues, Some(selector), error);
            return Ok(());
        }
    };
    let amount = calculate_line_amount(
        selected.amount_picos,
        quantity,
        fixed_pricing_quantity(selector),
    );
    let amount_picos = match amount {
        Ok(value) => value,
        Err(_) => {
            issues.push(issue(CostIssueCode::Overflow, Some(selector)));
            return Ok(());
        }
    };
    lines.push(PriceLine {
        selector,
        quantity,
        unit_amount_picos: selected.amount_picos,
        amount_picos,
        price_source: selected.source,
        image_result_native_id: image_result_native_id.map(str::to_owned),
    });
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rounding_tests;
