//! Fixed-unit prices: one million Tokens or one image/request.
use crate::cost::rate_card::{
    ImageSpecDimensions, ImageSpecKey, ImageSpecPriceRow, PriceDefinitionError,
    PriceSelectionError, PriceSelector, SelectedUnitPriceSource,
};
use crate::request_evidence::facts::OwnedBytes;
mod lifecycle;
mod validation;
pub use lifecycle::*;
use validation::{normalize_profile, price_profiles_have_same_shape};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{ChargeTrigger, CurrencyCode};
use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, MAX_CANONICAL_JSON_DEPTH},
    model::BillingScene,
    usage::observation::ImageSpec,
};

pub const MAX_PRICING_PAYLOAD_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_PRICE_ITEMS: usize = 32;
pub const MAX_PRICE_TIERS: usize = 32;
pub const MAX_IMAGE_SPEC_ROWS: usize = 128;
pub const MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TierMode {
    None,
    InputTotalTokens,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceProfile {
    pub tier_mode: TierMode,
    pub base: PriceBand,
    pub tiers: Vec<PriceBand>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledPricing {
    pub default_profile: PriceProfile,
    pub alternate_profile: PriceProfile,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingPayload {
    pub standard: Option<PriceProfile>,
    pub scheduled: Option<ScheduledPricing>,
}

/// Basis is inferred from the dimension and cannot be supplied by callers.
pub const fn fixed_pricing_quantity(selector: PriceSelector) -> i64 {
    match selector {
        PriceSelector::Usage { key }
            if matches!(key.measure, crate::usage::observation::UsageMeasure::Token) =>
        {
            1_000_000
        }
        _ => 1,
    }
}
pub fn validate_pricing_currency(currency: &CurrencyCode) -> Result<(), RateCardError> {
    if matches!(currency.as_str(), "USD" | "CNY") {
        Ok(())
    } else {
        Err(RateCardError::UnsupportedCurrency)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum UnitPrice {
    Flat {
        amount_picos: i64,
    },
    SpecTable {
        dimensions: ImageSpecDimensions,
        rows: Vec<ImageSpecPriceRow>,
        unmatched_spec_default_price: Option<i64>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceItem {
    pub selector: PriceSelector,
    pub unit_price: UnitPrice,
    pub charge_trigger: Option<ChargeTrigger>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceBand {
    pub min_basis_quantity: i64,
    pub items: Vec<PriceItem>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedUnitPrice {
    pub amount_picos: i64,
    pub source: SelectedUnitPriceSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RateCardError {
    #[error("pricing supports USD/CNY only")]
    UnsupportedCurrency,
    #[error("pricing payload is invalid")]
    InvalidPricing,
    #[error("pricing profile is invalid")]
    InvalidProfile,
    #[error("schedule binding does not match the price branch")]
    InvalidSchedule,
    #[error("pricing payload exceeds a configured limit")]
    PayloadTooLarge,
}

impl From<PriceDefinitionError> for RateCardError {
    fn from(value: PriceDefinitionError) -> Self {
        match value {
            PriceDefinitionError::PayloadTooLarge => Self::PayloadTooLarge,
            _ => Self::InvalidPricing,
        }
    }
}
impl From<CanonicalJsonError> for RateCardError {
    fn from(value: CanonicalJsonError) -> Self {
        match value {
            CanonicalJsonError::InputTooLarge | CanonicalJsonError::OutputTooLarge => {
                Self::PayloadTooLarge
            }
            _ => Self::InvalidPricing,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelectedPriceProfile {
    Standard,
    PeriodicDefault,
    PeriodicAlternate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingPayload {
    scene: BillingScene,
    schedule_id: Option<i64>,
    payload: PricingPayload,
    canonical: String,
}

impl ValidatedPricingPayload {
    /// Includes canonical bytes and every retained vector/string capacity.
    pub fn owned_size_bytes(&self) -> Result<usize, crate::request_evidence::facts::EvidenceError> {
        let mut size = OwnedBytes::new::<Self>();
        size.string(&self.canonical)?;
        let profiles = self.payload.standard.iter().chain(
            self.payload
                .scheduled
                .iter()
                .flat_map(|p| [&p.default_profile, &p.alternate_profile]),
        );
        for profile in profiles {
            size.vec(&profile.tiers)?;
            for band in std::iter::once(&profile.base).chain(profile.tiers.iter()) {
                size.vec(&band.items)?;
                for item in &band.items {
                    if let UnitPrice::SpecTable { rows, .. } = &item.unit_price {
                        size.vec(rows)?;
                        for row in rows {
                            for label in [&row.spec.resolution_tier, &row.spec.quality]
                                .into_iter()
                                .flatten()
                            {
                                size.string(&label.namespace)?;
                                size.string(&label.value)?;
                            }
                        }
                    }
                }
            }
        }
        Ok(size.finish())
    }
}

fn codec(max_bytes: usize) -> Result<CanonicalJsonCodec, RateCardError> {
    Ok(CanonicalJsonCodec::try_new(
        max_bytes,
        MAX_CANONICAL_JSON_DEPTH,
    )?)
}

impl PriceProfile {
    fn normalize(&mut self, scene: BillingScene) -> Result<(), RateCardError> {
        normalize_profile(scene, self)
    }

    /// Select one whole-usage band. Missing/overflowing totals cannot select base.
    pub fn select_band(&self, input_total: Option<u64>) -> Result<&PriceBand, PriceSelectionError> {
        if self.tier_mode == TierMode::None {
            return Ok(&self.base);
        }
        let quantity = input_total
            .and_then(|v| i64::try_from(v).ok())
            .ok_or(PriceSelectionError::UnknownTierBasis)?;
        Ok(self
            .tiers
            .iter()
            .rev()
            .find(|t| t.min_basis_quantity <= quantity)
            .unwrap_or(&self.base))
    }

    pub fn select_price(
        &self,
        selector: PriceSelector,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPrice, PriceSelectionError> {
        self.select_price_with_spec_source(selector, input_total, image_spec, false)
    }
    pub fn select_price_for_dispatch(
        &self,
        selector: PriceSelector,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPrice, PriceSelectionError> {
        self.select_price_with_spec_source(selector, input_total, image_spec, true)
    }
    fn select_price_with_spec_source(
        &self,
        selector: PriceSelector,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
        accept_request_declared: bool,
    ) -> Result<SelectedUnitPrice, PriceSelectionError> {
        let item = self
            .select_band(input_total)?
            .items
            .iter()
            .find(|i| i.selector == selector)
            .ok_or(PriceSelectionError::MissingPrice)?;
        match &item.unit_price {
            UnitPrice::Flat { amount_picos } => Ok(SelectedUnitPrice {
                amount_picos: *amount_picos,
                source: SelectedUnitPriceSource::Flat,
            }),
            UnitPrice::SpecTable {
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => {
                let key = ImageSpecKey::from_observation(
                    image_spec.ok_or(PriceSelectionError::UnknownSpec)?,
                    *dimensions,
                    accept_request_declared,
                )?;
                if let Some(row) = rows.iter().find(|r| r.spec == key) {
                    Ok(SelectedUnitPrice {
                        amount_picos: row.amount_picos,
                        source: SelectedUnitPriceSource::SpecRow,
                    })
                } else {
                    unmatched_spec_default_price
                        .map(|amount_picos| SelectedUnitPrice {
                            amount_picos,
                            source: SelectedUnitPriceSource::UnmatchedSpecDefault,
                        })
                        .ok_or(PriceSelectionError::UnmatchedSpec)
                }
            }
        }
    }
}

fn check_counts(payload: &PricingPayload) -> Result<(), RateCardError> {
    let mut specs = 0usize;
    for profile in payload.standard.iter().chain(
        payload
            .scheduled
            .iter()
            .flat_map(|s| [&s.default_profile, &s.alternate_profile]),
    ) {
        if profile.tiers.len() > MAX_PRICE_TIERS {
            return Err(RateCardError::PayloadTooLarge);
        }
        for band in std::iter::once(&profile.base).chain(&profile.tiers) {
            if band.items.len() > MAX_PRICE_ITEMS {
                return Err(RateCardError::PayloadTooLarge);
            }
            for item in &band.items {
                if let UnitPrice::SpecTable { rows, .. } = &item.unit_price {
                    if rows.len() > MAX_IMAGE_SPEC_ROWS {
                        return Err(RateCardError::PayloadTooLarge);
                    }
                    specs = specs
                        .checked_add(rows.len())
                        .ok_or(RateCardError::PayloadTooLarge)?;
                    if specs > MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD {
                        return Err(RateCardError::PayloadTooLarge);
                    }
                }
            }
        }
    }
    Ok(())
}

impl ValidatedPricingPayload {
    pub fn try_new(
        scene: BillingScene,
        schedule_id: Option<i64>,
        mut payload: PricingPayload,
    ) -> Result<Self, RateCardError> {
        check_counts(&payload)?;
        match (&mut payload.standard, &mut payload.scheduled, schedule_id) {
            (Some(profile), None, None) => profile.normalize(scene)?,
            (None, Some(scheduled), Some(id)) if id > 0 => {
                scheduled.default_profile.normalize(scene)?;
                scheduled.alternate_profile.normalize(scene)?;
                if scheduled.default_profile.tier_mode != scheduled.alternate_profile.tier_mode
                    || !price_profiles_have_same_shape(
                        &scheduled.default_profile,
                        &scheduled.alternate_profile,
                    )
                {
                    return Err(RateCardError::InvalidSchedule);
                }
            }
            _ => return Err(RateCardError::InvalidSchedule),
        }
        let bytes = codec(MAX_PRICING_PAYLOAD_BYTES)?.encode(&payload)?;
        Ok(Self {
            scene,
            schedule_id,
            payload,
            canonical: String::from_utf8(bytes.into_vec())
                .map_err(|_| RateCardError::InvalidPricing)?,
        })
    }
    /// Both management and storage validate the complete typed content and binding.
    pub fn from_json(
        scene: BillingScene,
        schedule_id: Option<i64>,
        input: &str,
    ) -> Result<Self, RateCardError> {
        Self::try_new(
            scene,
            schedule_id,
            codec(MAX_PRICING_PAYLOAD_BYTES)?.decode(input.as_bytes())?,
        )
    }

    pub const fn scene(&self) -> BillingScene {
        self.scene
    }
    pub const fn schedule_id(&self) -> Option<i64> {
        self.schedule_id
    }
    pub fn payload(&self) -> &PricingPayload {
        &self.payload
    }
    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    pub fn selected_profile(
        &self,
        schedule_match: Option<bool>,
    ) -> Result<(SelectedPriceProfile, &PriceProfile), RateCardError> {
        match (
            &self.payload.standard,
            &self.payload.scheduled,
            schedule_match,
        ) {
            (Some(profile), None, None) => Ok((SelectedPriceProfile::Standard, profile)),
            (None, Some(scheduled), Some(true)) => Ok((
                SelectedPriceProfile::PeriodicAlternate,
                &scheduled.alternate_profile,
            )),
            (None, Some(scheduled), Some(false)) => Ok((
                SelectedPriceProfile::PeriodicDefault,
                &scheduled.default_profile,
            )),
            _ => Err(RateCardError::InvalidSchedule),
        }
    }
}

#[cfg(test)]
mod tests;
