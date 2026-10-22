//! Fixed-unit V5 pricing; no caller-configurable quantity base in input or output.
use super::{
    PriceCalculationCoverage, PriceCalculationImage, PriceCalculationIssue, calculate_line_amount,
    issue, push_selection_issue,
};
use crate::{
    cost::{
        rate_card::{
            CurrencyCode,
            v2::{PriceSelectionError, PriceSelectorV2},
            v5::{
                PriceProfileV5, TierModeV5, ValidatedPricingPayloadV5, fixed_pricing_quantity,
                validate_pricing_currency,
            },
        },
        rating::v4::{CostIssueCodeV4, MAX_COST_LINES_V4, RatingV4Error},
    },
    model::BillingScene,
    usage::v2::{
        IMAGE_OUTPUT_FINAL, TOKEN_INPUT_TOTAL, UsageAccountingRole, UsageQuantity,
        UsageQuantityValue,
    },
};
use serde::Serialize;

pub use super::v4::InputTotalV4 as InputTotalV5;

/// All-modal input totals and cache partitions use the same reconciler as
/// format 22 list summaries. Provider totals do not become extra charges.
pub fn resolve_input_total(quantities: &[UsageQuantity]) -> InputTotalV5 {
    use crate::request_evidence::v22::{BillingUsageRoleV22, NonnegativeV22, UsageV22};
    let mut usage = Vec::new();
    for q in quantities {
        let (quantity, source, unknown_reason) = match q.value {
            UsageQuantityValue::Known { quantity, source } => {
                let Ok(n) = i64::try_from(quantity) else {
                    return InputTotalV5::Overflow;
                };
                (
                    Some(NonnegativeV22::try_new(n).expect("nonnegative quantity")),
                    Some(source),
                    None,
                )
            }
            UsageQuantityValue::Unknown { reason } => (None, None, Some(reason)),
            UsageQuantityValue::NotApplicable => continue,
        };
        usage.push(UsageV22 {
            measure: q.key.measure,
            direction: q.key.direction,
            modality: q.key.modality,
            cache_kind: q.key.cache,
            purpose: q.key.purpose,
            accounting_role: match q.accounting_role {
                UsageAccountingRole::Chargeable => Some(BillingUsageRoleV22::Chargeable),
                UsageAccountingRole::Detail => Some(BillingUsageRoleV22::Detail),
                UsageAccountingRole::ReconciliationTotal => None,
            },
            quantity,
            source,
            unknown_reason,
            price: None,
            issues: vec![],
        });
    }
    match crate::usage::v22::pricing_input_total_v22(&usage) {
        Ok(Some(q)) => InputTotalV5::Known(q),
        Ok(None)
            if usage.iter().any(|q| {
                q.measure == crate::usage::v2::UsageMeasure::Token
                    && q.direction == crate::usage::v2::UsageDirection::Input
            }) =>
        {
            InputTotalV5::Unknown
        }
        Ok(None) => InputTotalV5::Missing,
        Err(_) => InputTotalV5::Overflow,
    }
}

/// Internal calculation lines have no configurable/persisted pricing base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceLineV5 {
    pub selector: PriceSelectorV2,
    pub quantity: u64,
    pub unit_amount_picos: i64,
    pub amount_picos: i64,
    pub price_source: crate::cost::rate_card::v2::SelectedUnitPriceSourceV2,
    pub image_result_native_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceCalculationV5 {
    pub currency: CurrencyCode,
    pub tier_basis_quantity: Option<u64>,
    pub selected_tier_min_quantity: Option<i64>,
    pub coverage: PriceCalculationCoverage,
    pub pre_adjustment_amount_picos: Option<i128>,
    pub adjusted_amount_picos: Option<i64>,
    pub lines: Vec<PriceLineV5>,
    pub issues: Vec<PriceCalculationIssue>,
    pub overflowed: bool,
}
fn checked_line_sum(lines: &[PriceLineV5]) -> Result<i128, RatingV4Error> {
    lines.iter().try_fold(0_i128, |sum, line| {
        sum.checked_add(i128::from(line.amount_picos))
            .ok_or(RatingV4Error::ArithmeticOverflow)
    })
}

#[derive(Clone, Copy, Debug)]
pub struct PriceCalculationInputV5<'a> {
    pub currency: &'a CurrencyCode,
    pub pricing: &'a ValidatedPricingPayloadV5,
    pub schedule_match: Option<bool>,
    pub scene: BillingScene,
    pub primary: bool,
    pub quantities: &'a [UsageQuantity],
    pub image_results: &'a [PriceCalculationImage<'a>],
    pub pricing_at: i64,
    pub adjustment_factor_ppm: Option<i64>,
}
pub fn calculate_price_v5(
    input: PriceCalculationInputV5<'_>,
) -> Result<PriceCalculationV5, RatingV4Error> {
    let PriceCalculationInputV5 {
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
    if validate_pricing_currency(currency).is_err() || pricing.scene() != scene || pricing_at < 0 {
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
    // A configured zero quantity is a known contribution even when another
    // item is unknown. Unconfigured nominal zeros are not priced contributions.
    let known_priced_zero = quantities.iter().any(|q| {
        q.accounting_role == UsageAccountingRole::Chargeable
            && q.value.quantity() == Some(0)
            && pricing
                .base
                .items
                .iter()
                .any(|i| i.selector == PriceSelectorV2::Usage { key: q.key })
            && (q.key != IMAGE_OUTPUT_FINAL
                || !image_results
                    .iter()
                    .any(|i| i.final_output && i.upstream_produced))
    });
    let basis = resolve_input_total(quantities);
    let basis_quantity = if pricing.tier_mode == TierModeV5::InputTotalTokens {
        basis.quantity()
    } else {
        None
    };
    if pricing.tier_mode == TierModeV5::InputTotalTokens && basis_quantity.is_none() {
        issues.push(issue(
            CostIssueCodeV4::TierBasisUnknown,
            Some(PriceSelectorV2::Usage {
                key: TOKEN_INPUT_TOTAL,
            }),
        ));
        if basis == InputTotalV5::Overflow {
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
                let adjusted = amount
                    .checked_mul(i128::from(factor))
                    .and_then(|n| crate::cost::checked_divide_half_up(n, 1_000_000))
                    .and_then(|n| i64::try_from(n).ok())
                    .ok_or(RatingV4Error::ArithmeticOverflow);
                match adjusted {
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
    } else if lines.is_empty() && !issues.is_empty() && !known_priced_zero {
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
    } else if lines.is_empty() && !known_priced_zero {
        PriceCalculationCoverage::Unknown
    } else {
        PriceCalculationCoverage::Partial
    };
    let selected_tier_min_quantity = pricing
        .select_band(basis_quantity)
        .ok()
        .map(|band| band.min_basis_quantity);
    Ok(PriceCalculationV5 {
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
    pricing: &PriceProfileV5,
    pricing_at: i64,
    basis_quantity: Option<u64>,
    quantity: &UsageQuantity,
    image_results: &[PriceCalculationImage<'_>],
    lines: &mut Vec<PriceLineV5>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingV4Error> {
    let selector = PriceSelectorV2::Usage { key: quantity.key };
    if quantity.key == IMAGE_OUTPUT_FINAL
        && matches!(quantity.value, UsageQuantityValue::Unknown { .. })
        && matches!(
            pricing.select_price(selector, basis_quantity, None),
            Err(PriceSelectionError::UnknownSpec)
        )
    {
        issues.push(issue(CostIssueCodeV4::MissingUsage, Some(selector)));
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
            issues.push(issue(CostIssueCodeV4::UnknownSpec, Some(selector)));
        }
        return Ok(());
    }
    let UsageQuantityValue::Known { quantity, .. } = quantity.value else {
        if matches!(quantity.value, UsageQuantityValue::Unknown { .. }) {
            issues.push(issue(CostIssueCodeV4::MissingUsage, Some(selector)));
        }
        return Ok(());
    };
    if quantity == 0
        && !(selector
            == (PriceSelectorV2::Usage {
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
                if final_results.is_empty() {
                    issues.push(issue(CostIssueCodeV4::UnknownSpec, Some(selector)));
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
    pricing: &PriceProfileV5,
    _pricing_at: i64,
    selector: PriceSelectorV2,
    quantity: u64,
    basis_quantity: Option<u64>,
    image_spec: Option<&crate::usage::v2::ImageSpec>,
    image_result_native_id: Option<&str>,
    lines: &mut Vec<PriceLineV5>,
    issues: &mut Vec<PriceCalculationIssue>,
) -> Result<(), RatingV4Error> {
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
            issues.push(issue(CostIssueCodeV4::Overflow, Some(selector)));
            return Ok(());
        }
    };
    lines.push(PriceLineV5 {
        selector,
        quantity,
        unit_amount_picos: selected.amount_picos,
        amount_picos,
        price_source: selected.source,
        image_result_native_id: image_result_native_id.map(str::to_owned),
    });
    Ok(())
}
