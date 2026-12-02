use super::*;
use crate::usage::observation::{
    UsageCache, UsageDirection, UsageMeasure, UsageModality, UsagePurpose,
};
use std::collections::BTreeSet;

#[derive(PartialEq, Eq)]
enum UnitShape {
    Flat,
    SpecTable(ImageSpecDimensions, Vec<ImageSpecKey>, bool),
}
fn unit_shape(price: &UnitPrice) -> UnitShape {
    match price {
        UnitPrice::Flat { .. } => UnitShape::Flat,
        UnitPrice::SpecTable {
            dimensions,
            rows,
            unmatched_spec_default_price,
        } => UnitShape::SpecTable(
            *dimensions,
            rows.iter().map(|row| row.spec.clone()).collect(),
            unmatched_spec_default_price.is_some(),
        ),
    }
}
fn same_band_shape(a: &PriceBand, b: &PriceBand) -> bool {
    a.min_basis_quantity == b.min_basis_quantity && same_item_shape(a, b)
}
fn same_item_shape(a: &PriceBand, b: &PriceBand) -> bool {
    a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|(a, b)| {
            a.selector == b.selector
                && a.charge_trigger == b.charge_trigger
                && unit_shape(&a.unit_price) == unit_shape(&b.unit_price)
        })
}
pub(super) fn price_profiles_have_same_shape(a: &PriceProfile, b: &PriceProfile) -> bool {
    a.tier_mode == b.tier_mode
        && a.tiers.len() == b.tiers.len()
        && same_band_shape(&a.base, &b.base)
        && a.tiers
            .iter()
            .zip(&b.tiers)
            .all(|(a, b)| same_band_shape(a, b))
}
fn overlaps<T: Eq>(a: T, b: T, aggregate: T) -> bool {
    a == b || a == aggregate || b == aggregate
}
fn selectors_overlap(a: PriceSelector, b: PriceSelector) -> bool {
    let (PriceSelector::Usage { key: a }, PriceSelector::Usage { key: b }) = (a, b) else {
        return false;
    };
    a.measure == b.measure
        && overlaps(a.direction, b.direction, UsageDirection::Total)
        && overlaps(a.modality, b.modality, UsageModality::All)
        && overlaps(a.cache, b.cache, UsageCache::Aggregate)
        && overlaps(a.purpose, b.purpose, UsagePurpose::ProviderTotal)
}
fn normalize_band(scene: BillingScene, band: &mut PriceBand) -> Result<(), RateCardError> {
    if band.items.is_empty() || band.items.len() > MAX_PRICE_ITEMS {
        return Err(RateCardError::InvalidProfile);
    }
    let mut selectors = BTreeSet::new();
    for item in &mut band.items {
        item.selector.validate_for_scene(scene)?;
        if !selectors.insert(item.selector)
            || (item.selector == PriceSelector::RequestCount) != item.charge_trigger.is_some()
        {
            return Err(RateCardError::InvalidProfile);
        }
        match &mut item.unit_price {
            UnitPrice::Flat { amount_picos } if *amount_picos >= 0 => {}
            UnitPrice::Flat { .. } => return Err(RateCardError::InvalidPricing),
            UnitPrice::SpecTable {
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => {
                let PriceSelector::Usage { key } = item.selector else {
                    return Err(RateCardError::InvalidPricing);
                };
                if key.measure != UsageMeasure::Image
                    || key.direction != UsageDirection::Output
                    || key.purpose != UsagePurpose::FinalImage
                    || rows.is_empty()
                    || rows.len() > MAX_IMAGE_SPEC_ROWS
                    || unmatched_spec_default_price.is_some_and(|price| price < 0)
                {
                    return Err(RateCardError::InvalidPricing);
                }
                dimensions.validate()?;
                let mut keys = BTreeSet::new();
                for row in rows.iter() {
                    row.spec.validate(*dimensions)?;
                    if row.amount_picos < 0 || !keys.insert(row.spec.clone()) {
                        return Err(RateCardError::InvalidPricing);
                    }
                }
                rows.sort_by(|a, b| a.spec.cmp(&b.spec));
            }
        }
    }
    let selectors: Vec<_> = selectors.into_iter().collect();
    if selectors
        .iter()
        .enumerate()
        .any(|(i, a)| selectors[i + 1..].iter().any(|b| selectors_overlap(*a, *b)))
    {
        return Err(RateCardError::InvalidProfile);
    }
    band.items.sort_by_key(|item| item.selector);
    Ok(())
}
pub(super) fn normalize_profile(
    scene: BillingScene,
    profile: &mut PriceProfile,
) -> Result<(), RateCardError> {
    if profile.base.min_basis_quantity != 0
        || profile.tiers.len() > MAX_PRICE_TIERS
        || (profile.tier_mode == TierMode::None && !profile.tiers.is_empty())
    {
        return Err(RateCardError::InvalidProfile);
    }
    normalize_band(scene, &mut profile.base)?;
    let mut previous = 0;
    for tier in &mut profile.tiers {
        if tier.min_basis_quantity <= previous {
            return Err(RateCardError::InvalidProfile);
        }
        normalize_band(scene, tier)?;
        if !same_item_shape(&profile.base, tier) {
            return Err(RateCardError::InvalidProfile);
        }
        previous = tier.min_basis_quantity;
    }
    Ok(())
}
