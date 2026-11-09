use super::*;
use crate::cost::rating::FrozenOwnerPricing;
use crate::request_evidence::facts::Nonnegative;

/// Keep distinct rows whenever their captured evidence cannot be combined losslessly.
fn merge(left: &mut RatedTool, right: &RatedTool) -> Option<()> {
    let (a, b) = (&left.owner, &right.owner);
    if left.model_version_id != right.model_version_id
        || left.producer_profile != right.producer_profile
        || left.call_count.is_some() != right.call_count.is_some()
        || a.money.accounting_flags != b.money.accounting_flags
        || a.money.pricing_currency != b.money.pricing_currency
        || a.money.wallet_currency != b.money.wallet_currency
        || a.usage.flags != b.usage.flags
        || a.pricing_flags != b.pricing_flags
        || a.pricing_status != b.pricing_status
        || a.cost_status != b.cost_status
        || a.wallet_settlement_status != b.wallet_settlement_status
        || a.billing.usage.len() != b.billing.usage.len()
        || a.billing.images.len().checked_add(b.billing.images.len())?
            > crate::usage::observation::MAX_IMAGE_RESULTS_PER_COMPONENT
    {
        return None;
    }
    let mut next = left.clone();
    let add = |a: Nonnegative, b: Nonnegative| a.get().checked_add(b.get()).map(n);
    next.call_count = match (left.call_count, right.call_count) {
        (Some(a), Some(b)) => Some(add(a, b)?),
        (None, None) => None,
        _ => return None,
    };
    let (a, b) = (&mut next.owner, &right.owner);
    a.money.amount_picos = add(a.money.amount_picos, b.money.amount_picos)?;
    a.money.usd_amount_picos = add(a.money.usd_amount_picos, b.money.usd_amount_picos)?;
    a.money.wallet_amount_picos = add(a.money.wallet_amount_picos, b.money.wallet_amount_picos)?;
    for (to, from) in a.usage.values.iter_mut().zip(b.usage.values) {
        *to = add(*to, from)?;
    }
    for (to, from) in a.billing.usage.iter_mut().zip(&b.billing.usage) {
        if to.dimension() != from.dimension()
            || to.accounting_role != from.accounting_role
            || to.source != from.source
            || to.unknown_reason != from.unknown_reason
            || to.issues != from.issues
            || to.quantity.is_some() != from.quantity.is_some()
            || to.price.is_some() != from.price.is_some()
        {
            return None;
        }
        if let (Some(a), Some(b)) = (to.quantity, from.quantity) {
            to.quantity = Some(add(a, b)?);
        }
        if let (Some(a), Some(b)) = (&mut to.price, &from.price) {
            if a.unit_amount_picos != b.unit_amount_picos {
                return None;
            }
            a.amount_picos = add(a.amount_picos, b.amount_picos)?;
        }
    }
    for image in &b.billing.images {
        if a.billing
            .images
            .iter()
            .any(|i| i.result_id == image.result_id)
        {
            return None;
        }
        a.billing.images.push(image.clone());
    }
    match (&mut a.billing.request_charge, &b.billing.request_charge) {
        (Some(a), Some(b))
            if a.unit_amount_picos == b.unit_amount_picos && a.issues == b.issues =>
        {
            a.amount_picos = add(a.amount_picos, b.amount_picos)?;
        }
        (None, None) => {}
        _ => return None,
    }
    for issue in &b.billing.issues {
        if !a.billing.issues.contains(issue) {
            a.billing.issues.push(issue.clone());
        }
    }
    if a.billing.validate().is_err() {
        return None;
    }
    *left = next;
    Some(())
}

pub(super) fn push(
    tools: &mut Vec<(FrozenOwnerPricing, RatedTool)>,
    context: &FrozenOwnerPricing,
    tool: RatedTool,
) -> u32 {
    for (previous, saved) in tools.iter_mut() {
        if previous == context && merge(saved, &tool).is_some() {
            return saved.tool_ordinal;
        }
    }
    let ordinal = tool.tool_ordinal;
    tools.push((context.clone(), tool));
    ordinal
}
