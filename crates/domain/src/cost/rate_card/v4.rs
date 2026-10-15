//! Closed Pricing V4: input-total tiers and an independently bound calendar.
mod lifecycle;
pub use lifecycle::*;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::v2::{
    ImageSpecKeyV2, MAX_IMAGE_SPEC_ROWS, MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD, MAX_PRICE_ITEMS_V2,
    MAX_PRICE_TIERS_V2, PriceBandV2, PriceProfileV2, PriceSelectionError, PriceSelectorV2,
    RateCardV2Error, SelectedUnitPriceSourceV2, SelectedUnitPriceV2, UnitPriceV2,
    normalize_standard_profile, price_profiles_have_same_shape,
};
use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    model::BillingScene,
    usage::v2::{ImageSpec, TOKEN_INPUT_TOTAL},
};

pub const PRICING_V4_SCHEMA_VERSION: u32 = 4;
pub const PRICING_V4_DIGEST_DOMAIN: &str = "rate_card.pricing.v4";
pub const MAX_PRICING_V4_PAYLOAD_BYTES: usize = 3 * 1024 * 1024;
const BINDING_ENVELOPE_OVERHEAD: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TierModeV4 {
    None,
    InputTotalTokens,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceProfileV4 {
    pub tier_mode: TierModeV4,
    pub base: PriceBandV2,
    pub tiers: Vec<PriceBandV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledPricingV4 {
    pub default_profile: PriceProfileV4,
    pub alternate_profile: PriceProfileV4,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingPayloadV4 {
    pub standard: Option<PriceProfileV4>,
    pub scheduled: Option<ScheduledPricingV4>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RateCardV4Error {
    #[error("V4 pricing payload is invalid")]
    InvalidPricing,
    #[error("V4 pricing profile is invalid")]
    InvalidProfile,
    #[error("V4 schedule binding does not match the price branch")]
    InvalidSchedule,
    #[error("V4 pricing payload exceeds a configured limit")]
    PayloadTooLarge,
    #[error("V4 pricing format version is unsupported")]
    UnsupportedVersion,
    #[error("V4 pricing content or binding digest is inconsistent")]
    DigestMismatch,
}

impl From<RateCardV2Error> for RateCardV4Error {
    fn from(value: RateCardV2Error) -> Self {
        match value {
            RateCardV2Error::PayloadTooLarge => Self::PayloadTooLarge,
            _ => Self::InvalidPricing,
        }
    }
}
impl From<CanonicalJsonError> for RateCardV4Error {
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
pub enum SelectedPriceProfileV4 {
    Standard,
    PeriodicDefault,
    PeriodicAlternate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingPayloadV4 {
    scene: BillingScene,
    schedule_id: Option<i64>,
    payload: PricingPayloadV4,
    canonical: String,
    digest: ContentDigest,
}

#[derive(Serialize)]
struct BindingEnvelope<'a> {
    schedule_id: Option<i64>,
    pricing_payload: &'a PricingPayloadV4,
}

fn codec(max_bytes: usize) -> Result<CanonicalJsonCodec, RateCardV4Error> {
    Ok(CanonicalJsonCodec::try_new(
        max_bytes,
        MAX_CANONICAL_JSON_DEPTH,
    )?)
}

impl PriceProfileV4 {
    fn item_contract(&self) -> PriceProfileV2 {
        PriceProfileV2 {
            tier_basis: (!self.tiers.is_empty()).then_some(TOKEN_INPUT_TOTAL),
            base: self.base.clone(),
            tiers: self.tiers.clone(),
        }
    }
    fn normalize(&mut self, scene: BillingScene) -> Result<(), RateCardV4Error> {
        if self.base.min_basis_quantity != 0
            || (self.tier_mode == TierModeV4::None && !self.tiers.is_empty())
        {
            return Err(RateCardV4Error::InvalidProfile);
        }
        // Input thresholds are validated before shared item normalization,
        // which must not silently repair an invalid tier sequence.
        let mut previous = 0;
        for tier in &self.tiers {
            if tier.min_basis_quantity <= previous {
                return Err(RateCardV4Error::InvalidProfile);
            }
            previous = tier.min_basis_quantity;
        }
        let normalized = normalize_standard_profile(scene, self.item_contract())?;
        self.base = normalized.base;
        self.tiers = normalized.tiers;
        Ok(())
    }

    /// Select one whole-usage band. Missing/overflowing totals cannot select base.
    pub fn select_band(
        &self,
        input_total: Option<u64>,
    ) -> Result<&PriceBandV2, PriceSelectionError> {
        if self.tier_mode == TierModeV4::None {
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
        selector: PriceSelectorV2,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPriceV2, PriceSelectionError> {
        self.select_price_with_spec_source(selector, input_total, image_spec, false)
    }
    pub fn select_price_for_dispatch(
        &self,
        selector: PriceSelectorV2,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPriceV2, PriceSelectionError> {
        self.select_price_with_spec_source(selector, input_total, image_spec, true)
    }
    fn select_price_with_spec_source(
        &self,
        selector: PriceSelectorV2,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
        accept_request_declared: bool,
    ) -> Result<SelectedUnitPriceV2, PriceSelectionError> {
        let item = self
            .select_band(input_total)?
            .items
            .iter()
            .find(|i| i.selector == selector)
            .ok_or(PriceSelectionError::MissingPrice)?;
        match &item.unit_price {
            UnitPriceV2::Flat {
                amount_picos,
                pricing_quantity,
            } => Ok(SelectedUnitPriceV2 {
                amount_picos: *amount_picos,
                pricing_quantity: *pricing_quantity,
                source: SelectedUnitPriceSourceV2::Flat,
            }),
            UnitPriceV2::SpecTable {
                pricing_quantity,
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => {
                let key = ImageSpecKeyV2::from_observation(
                    image_spec.ok_or(PriceSelectionError::UnknownSpec)?,
                    *dimensions,
                    accept_request_declared,
                )?;
                if let Some(row) = rows.iter().find(|r| r.spec == key) {
                    Ok(SelectedUnitPriceV2 {
                        amount_picos: row.amount_picos,
                        pricing_quantity: *pricing_quantity,
                        source: SelectedUnitPriceSourceV2::SpecRow,
                    })
                } else {
                    unmatched_spec_default_price
                        .map(|amount_picos| SelectedUnitPriceV2 {
                            amount_picos,
                            pricing_quantity: *pricing_quantity,
                            source: SelectedUnitPriceSourceV2::UnmatchedSpecDefault,
                        })
                        .ok_or(PriceSelectionError::UnmatchedSpec)
                }
            }
        }
    }
}

fn check_counts(payload: &PricingPayloadV4) -> Result<(), RateCardV4Error> {
    let mut specs = 0usize;
    for profile in payload.standard.iter().chain(
        payload
            .scheduled
            .iter()
            .flat_map(|s| [&s.default_profile, &s.alternate_profile]),
    ) {
        if profile.tiers.len() > MAX_PRICE_TIERS_V2 {
            return Err(RateCardV4Error::PayloadTooLarge);
        }
        for band in std::iter::once(&profile.base).chain(&profile.tiers) {
            if band.items.len() > MAX_PRICE_ITEMS_V2 {
                return Err(RateCardV4Error::PayloadTooLarge);
            }
            for item in &band.items {
                if let UnitPriceV2::SpecTable { rows, .. } = &item.unit_price {
                    if rows.len() > MAX_IMAGE_SPEC_ROWS {
                        return Err(RateCardV4Error::PayloadTooLarge);
                    }
                    specs = specs
                        .checked_add(rows.len())
                        .ok_or(RateCardV4Error::PayloadTooLarge)?;
                    if specs > MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD {
                        return Err(RateCardV4Error::PayloadTooLarge);
                    }
                }
            }
        }
    }
    Ok(())
}

impl ValidatedPricingPayloadV4 {
    pub fn try_new(
        scene: BillingScene,
        schedule_id: Option<i64>,
        mut payload: PricingPayloadV4,
    ) -> Result<Self, RateCardV4Error> {
        check_counts(&payload)?;
        match (&mut payload.standard, &mut payload.scheduled, schedule_id) {
            (Some(profile), None, None) => profile.normalize(scene)?,
            (None, Some(scheduled), Some(id)) if id > 0 => {
                scheduled.default_profile.normalize(scene)?;
                scheduled.alternate_profile.normalize(scene)?;
                if scheduled.default_profile.tier_mode != scheduled.alternate_profile.tier_mode
                    || !price_profiles_have_same_shape(
                        &scheduled.default_profile.item_contract(),
                        &scheduled.alternate_profile.item_contract(),
                    )
                {
                    return Err(RateCardV4Error::InvalidSchedule);
                }
            }
            _ => return Err(RateCardV4Error::InvalidSchedule),
        }
        let bytes = codec(MAX_PRICING_V4_PAYLOAD_BYTES)?.encode(&payload)?;
        let envelope = codec(MAX_PRICING_V4_PAYLOAD_BYTES + BINDING_ENVELOPE_OVERHEAD)?.encode(
            &BindingEnvelope {
                schedule_id,
                pricing_payload: &payload,
            },
        )?;
        let digest = ContentDigest::compute(
            PRICING_V4_DIGEST_DOMAIN,
            PRICING_V4_SCHEMA_VERSION,
            &envelope,
        )
        .map_err(|_| RateCardV4Error::InvalidPricing)?;
        Ok(Self {
            scene,
            schedule_id,
            payload,
            canonical: String::from_utf8(bytes.into_vec())
                .map_err(|_| RateCardV4Error::InvalidPricing)?,
            digest,
        })
    }
    /// Management input is normalized; persistent input additionally checks canonical bytes and digest.
    pub fn from_json(
        scene: BillingScene,
        schedule_id: Option<i64>,
        input: &str,
    ) -> Result<Self, RateCardV4Error> {
        Self::try_new(
            scene,
            schedule_id,
            codec(MAX_PRICING_V4_PAYLOAD_BYTES)?.decode(input.as_bytes())?,
        )
    }
    pub fn decode(
        scene: BillingScene,
        schema_version: u32,
        schedule_id: Option<i64>,
        canonical: &str,
        digest: ContentDigest,
    ) -> Result<Self, RateCardV4Error> {
        if schema_version != PRICING_V4_SCHEMA_VERSION {
            return Err(RateCardV4Error::UnsupportedVersion);
        }
        let expected = Self::from_json(scene, schedule_id, canonical)?;
        if expected.canonical != canonical || expected.digest != digest {
            return Err(RateCardV4Error::DigestMismatch);
        }
        Ok(expected)
    }
    pub const fn scene(&self) -> BillingScene {
        self.scene
    }
    pub const fn schedule_id(&self) -> Option<i64> {
        self.schedule_id
    }
    pub fn payload(&self) -> &PricingPayloadV4 {
        &self.payload
    }
    pub fn canonical(&self) -> &str {
        &self.canonical
    }
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
    pub fn selected_profile(
        &self,
        schedule_match: Option<bool>,
    ) -> Result<(SelectedPriceProfileV4, &PriceProfileV4), RateCardV4Error> {
        match (
            &self.payload.standard,
            &self.payload.scheduled,
            schedule_match,
        ) {
            (Some(profile), None, None) => Ok((SelectedPriceProfileV4::Standard, profile)),
            (None, Some(scheduled), Some(true)) => Ok((
                SelectedPriceProfileV4::PeriodicAlternate,
                &scheduled.alternate_profile,
            )),
            (None, Some(scheduled), Some(false)) => Ok((
                SelectedPriceProfileV4::PeriodicDefault,
                &scheduled.default_profile,
            )),
            _ => Err(RateCardV4Error::InvalidSchedule),
        }
    }
}

#[cfg(test)]
#[path = "v4_tests.rs"]
mod phase1_pricing_v4;
