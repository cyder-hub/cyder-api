//! Pricing V5 fixes the unit by selector: one million Tokens or one image/request.
//! V4 remains frozen for Source28 and historical decoding.
mod lifecycle;
pub use lifecycle::*;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::v2::{
    ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2, MAX_IMAGE_SPEC_ROWS,
    MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD, MAX_PRICE_ITEMS_V2, MAX_PRICE_TIERS_V2, PriceBandV2,
    PriceItemV2, PriceProfileV2, PriceSelectionError, PriceSelectorV2, RateCardV2Error,
    SelectedUnitPriceSourceV2, UnitPriceV2, normalize_standard_profile,
    price_profiles_have_same_shape,
};
use super::{ChargeTrigger, CurrencyCode};
use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    model::BillingScene,
    usage::v2::{ImageSpec, TOKEN_INPUT_TOTAL},
};

pub const PRICING_V5_SCHEMA_VERSION: u32 = 5;
pub const PRICING_V5_DIGEST_DOMAIN: &str = "rate_card.pricing.v5";
pub const MAX_PRICING_V5_PAYLOAD_BYTES: usize = 3 * 1024 * 1024;
const BINDING_ENVELOPE_OVERHEAD: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TierModeV5 {
    None,
    InputTotalTokens,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceProfileV5 {
    pub tier_mode: TierModeV5,
    pub base: PriceBandV5,
    pub tiers: Vec<PriceBandV5>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledPricingV5 {
    pub default_profile: PriceProfileV5,
    pub alternate_profile: PriceProfileV5,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingPayloadV5 {
    pub standard: Option<PriceProfileV5>,
    pub scheduled: Option<ScheduledPricingV5>,
}

/// Basis is inferred from the dimension and cannot be supplied by callers.
pub const fn fixed_pricing_quantity(selector: PriceSelectorV2) -> i64 {
    match selector {
        PriceSelectorV2::Usage { key }
            if matches!(key.measure, crate::usage::v2::UsageMeasure::Token) =>
        {
            1_000_000
        }
        _ => 1,
    }
}
pub fn validate_pricing_currency(currency: &CurrencyCode) -> Result<(), RateCardV5Error> {
    if matches!(currency.as_str(), "USD" | "CNY") {
        Ok(())
    } else {
        Err(RateCardV5Error::UnsupportedCurrency)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum UnitPriceV5 {
    Flat {
        amount_picos: i64,
    },
    SpecTable {
        dimensions: ImageSpecDimensionsV2,
        rows: Vec<ImageSpecPriceRowV2>,
        unmatched_spec_default_price: Option<i64>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceItemV5 {
    pub selector: PriceSelectorV2,
    pub unit_price: UnitPriceV5,
    pub charge_trigger: Option<ChargeTrigger>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceBandV5 {
    pub min_basis_quantity: i64,
    pub items: Vec<PriceItemV5>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedUnitPriceV5 {
    pub amount_picos: i64,
    pub source: SelectedUnitPriceSourceV2,
}
impl PriceBandV5 {
    // Reuse the scene/selector/spec validation and canonical ordering shared by
    // historical formats. Fixed bases are introduced internally, never parsed.
    fn item_contract(&self) -> PriceBandV2 {
        PriceBandV2 {
            min_basis_quantity: self.min_basis_quantity,
            items: self
                .items
                .iter()
                .map(|item| PriceItemV2 {
                    selector: item.selector,
                    charge_trigger: item.charge_trigger,
                    unit_price: match &item.unit_price {
                        UnitPriceV5::Flat { amount_picos } => UnitPriceV2::Flat {
                            amount_picos: *amount_picos,
                            pricing_quantity: fixed_pricing_quantity(item.selector),
                        },
                        UnitPriceV5::SpecTable {
                            dimensions,
                            rows,
                            unmatched_spec_default_price,
                        } => UnitPriceV2::SpecTable {
                            dimensions: *dimensions,
                            rows: rows.clone(),
                            unmatched_spec_default_price: *unmatched_spec_default_price,
                            pricing_quantity: 1,
                        },
                    },
                })
                .collect(),
        }
    }
    fn from_validated(band: PriceBandV2) -> Self {
        Self {
            min_basis_quantity: band.min_basis_quantity,
            items: band
                .items
                .into_iter()
                .map(|item| PriceItemV5 {
                    selector: item.selector,
                    charge_trigger: item.charge_trigger,
                    unit_price: match item.unit_price {
                        UnitPriceV2::Flat { amount_picos, .. } => {
                            UnitPriceV5::Flat { amount_picos }
                        }
                        UnitPriceV2::SpecTable {
                            dimensions,
                            rows,
                            unmatched_spec_default_price,
                            ..
                        } => UnitPriceV5::SpecTable {
                            dimensions,
                            rows,
                            unmatched_spec_default_price,
                        },
                    },
                })
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RateCardV5Error {
    #[error("V5 pricing supports USD/CNY only")]
    UnsupportedCurrency,
    #[error("V5 pricing payload is invalid")]
    InvalidPricing,
    #[error("V5 pricing profile is invalid")]
    InvalidProfile,
    #[error("V5 schedule binding does not match the price branch")]
    InvalidSchedule,
    #[error("V5 pricing payload exceeds a configured limit")]
    PayloadTooLarge,
    #[error("V5 pricing format version is unsupported")]
    UnsupportedVersion,
    #[error("V5 pricing content or binding digest is inconsistent")]
    DigestMismatch,
}

impl From<RateCardV2Error> for RateCardV5Error {
    fn from(value: RateCardV2Error) -> Self {
        match value {
            RateCardV2Error::PayloadTooLarge => Self::PayloadTooLarge,
            _ => Self::InvalidPricing,
        }
    }
}
impl From<CanonicalJsonError> for RateCardV5Error {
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
pub enum SelectedPriceProfileV5 {
    Standard,
    PeriodicDefault,
    PeriodicAlternate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingPayloadV5 {
    scene: BillingScene,
    schedule_id: Option<i64>,
    payload: PricingPayloadV5,
    canonical: String,
    digest: ContentDigest,
}

impl ValidatedPricingPayloadV5 {
    /// Includes canonical bytes and every retained vector/string capacity.
    pub fn owned_size_bytes(
        &self,
    ) -> Result<usize, crate::request_evidence::v22::EvidenceV22Error> {
        use crate::request_evidence::v22::memory::OwnedBytesV22;
        let mut size = OwnedBytesV22::new::<Self>();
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
                    if let UnitPriceV5::SpecTable { rows, .. } = &item.unit_price {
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

#[derive(Serialize)]
struct BindingEnvelope<'a> {
    schedule_id: Option<i64>,
    pricing_payload: &'a PricingPayloadV5,
}

fn codec(max_bytes: usize) -> Result<CanonicalJsonCodec, RateCardV5Error> {
    Ok(CanonicalJsonCodec::try_new(
        max_bytes,
        MAX_CANONICAL_JSON_DEPTH,
    )?)
}

impl PriceProfileV5 {
    fn item_contract(&self) -> PriceProfileV2 {
        PriceProfileV2 {
            tier_basis: (!self.tiers.is_empty()).then_some(TOKEN_INPUT_TOTAL),
            base: self.base.item_contract(),
            tiers: self.tiers.iter().map(PriceBandV5::item_contract).collect(),
        }
    }
    fn normalize(&mut self, scene: BillingScene) -> Result<(), RateCardV5Error> {
        if self.base.min_basis_quantity != 0
            || (self.tier_mode == TierModeV5::None && !self.tiers.is_empty())
        {
            return Err(RateCardV5Error::InvalidProfile);
        }
        // Input thresholds are validated before shared item normalization,
        // which must not silently repair an invalid tier sequence.
        let mut previous = 0;
        for tier in &self.tiers {
            if tier.min_basis_quantity <= previous {
                return Err(RateCardV5Error::InvalidProfile);
            }
            previous = tier.min_basis_quantity;
        }
        let normalized = normalize_standard_profile(scene, self.item_contract())?;
        self.base = PriceBandV5::from_validated(normalized.base);
        self.tiers = normalized
            .tiers
            .into_iter()
            .map(PriceBandV5::from_validated)
            .collect();
        Ok(())
    }

    /// Select one whole-usage band. Missing/overflowing totals cannot select base.
    pub fn select_band(
        &self,
        input_total: Option<u64>,
    ) -> Result<&PriceBandV5, PriceSelectionError> {
        if self.tier_mode == TierModeV5::None {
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
    ) -> Result<SelectedUnitPriceV5, PriceSelectionError> {
        self.select_price_with_spec_source(selector, input_total, image_spec, false)
    }
    pub fn select_price_for_dispatch(
        &self,
        selector: PriceSelectorV2,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPriceV5, PriceSelectionError> {
        self.select_price_with_spec_source(selector, input_total, image_spec, true)
    }
    fn select_price_with_spec_source(
        &self,
        selector: PriceSelectorV2,
        input_total: Option<u64>,
        image_spec: Option<&ImageSpec>,
        accept_request_declared: bool,
    ) -> Result<SelectedUnitPriceV5, PriceSelectionError> {
        let item = self
            .select_band(input_total)?
            .items
            .iter()
            .find(|i| i.selector == selector)
            .ok_or(PriceSelectionError::MissingPrice)?;
        match &item.unit_price {
            UnitPriceV5::Flat { amount_picos } => Ok(SelectedUnitPriceV5 {
                amount_picos: *amount_picos,
                source: SelectedUnitPriceSourceV2::Flat,
            }),
            UnitPriceV5::SpecTable {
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
                    Ok(SelectedUnitPriceV5 {
                        amount_picos: row.amount_picos,
                        source: SelectedUnitPriceSourceV2::SpecRow,
                    })
                } else {
                    unmatched_spec_default_price
                        .map(|amount_picos| SelectedUnitPriceV5 {
                            amount_picos,
                            source: SelectedUnitPriceSourceV2::UnmatchedSpecDefault,
                        })
                        .ok_or(PriceSelectionError::UnmatchedSpec)
                }
            }
        }
    }
}

fn check_counts(payload: &PricingPayloadV5) -> Result<(), RateCardV5Error> {
    let mut specs = 0usize;
    for profile in payload.standard.iter().chain(
        payload
            .scheduled
            .iter()
            .flat_map(|s| [&s.default_profile, &s.alternate_profile]),
    ) {
        if profile.tiers.len() > MAX_PRICE_TIERS_V2 {
            return Err(RateCardV5Error::PayloadTooLarge);
        }
        for band in std::iter::once(&profile.base).chain(&profile.tiers) {
            if band.items.len() > MAX_PRICE_ITEMS_V2 {
                return Err(RateCardV5Error::PayloadTooLarge);
            }
            for item in &band.items {
                if let UnitPriceV5::SpecTable { rows, .. } = &item.unit_price {
                    if rows.len() > MAX_IMAGE_SPEC_ROWS {
                        return Err(RateCardV5Error::PayloadTooLarge);
                    }
                    specs = specs
                        .checked_add(rows.len())
                        .ok_or(RateCardV5Error::PayloadTooLarge)?;
                    if specs > MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD {
                        return Err(RateCardV5Error::PayloadTooLarge);
                    }
                }
            }
        }
    }
    Ok(())
}

impl ValidatedPricingPayloadV5 {
    pub fn try_new(
        scene: BillingScene,
        schedule_id: Option<i64>,
        mut payload: PricingPayloadV5,
    ) -> Result<Self, RateCardV5Error> {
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
                    return Err(RateCardV5Error::InvalidSchedule);
                }
            }
            _ => return Err(RateCardV5Error::InvalidSchedule),
        }
        let bytes = codec(MAX_PRICING_V5_PAYLOAD_BYTES)?.encode(&payload)?;
        let envelope = codec(MAX_PRICING_V5_PAYLOAD_BYTES + BINDING_ENVELOPE_OVERHEAD)?.encode(
            &BindingEnvelope {
                schedule_id,
                pricing_payload: &payload,
            },
        )?;
        let digest = ContentDigest::compute(
            PRICING_V5_DIGEST_DOMAIN,
            PRICING_V5_SCHEMA_VERSION,
            &envelope,
        )
        .map_err(|_| RateCardV5Error::InvalidPricing)?;
        Ok(Self {
            scene,
            schedule_id,
            payload,
            canonical: String::from_utf8(bytes.into_vec())
                .map_err(|_| RateCardV5Error::InvalidPricing)?,
            digest,
        })
    }
    /// Management input is normalized; persistent input additionally checks canonical bytes and digest.
    pub fn from_json(
        scene: BillingScene,
        schedule_id: Option<i64>,
        input: &str,
    ) -> Result<Self, RateCardV5Error> {
        Self::try_new(
            scene,
            schedule_id,
            codec(MAX_PRICING_V5_PAYLOAD_BYTES)?.decode(input.as_bytes())?,
        )
    }
    pub fn decode(
        scene: BillingScene,
        schema_version: u32,
        schedule_id: Option<i64>,
        canonical: &str,
        digest: ContentDigest,
    ) -> Result<Self, RateCardV5Error> {
        if schema_version != PRICING_V5_SCHEMA_VERSION {
            return Err(RateCardV5Error::UnsupportedVersion);
        }
        let expected = Self::from_json(scene, schedule_id, canonical)?;
        if expected.canonical != canonical || expected.digest != digest {
            return Err(RateCardV5Error::DigestMismatch);
        }
        Ok(expected)
    }
    pub const fn scene(&self) -> BillingScene {
        self.scene
    }
    pub const fn schedule_id(&self) -> Option<i64> {
        self.schedule_id
    }
    pub fn payload(&self) -> &PricingPayloadV5 {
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
    ) -> Result<(SelectedPriceProfileV5, &PriceProfileV5), RateCardV5Error> {
        match (
            &self.payload.standard,
            &self.payload.scheduled,
            schedule_match,
        ) {
            (Some(profile), None, None) => Ok((SelectedPriceProfileV5::Standard, profile)),
            (None, Some(scheduled), Some(true)) => Ok((
                SelectedPriceProfileV5::PeriodicAlternate,
                &scheduled.alternate_profile,
            )),
            (None, Some(scheduled), Some(false)) => Ok((
                SelectedPriceProfileV5::PeriodicDefault,
                &scheduled.default_profile,
            )),
            _ => Err(RateCardV5Error::InvalidSchedule),
        }
    }
}

#[cfg(test)]
#[path = "v5_tests.rs"]
mod phase2_pricing_v5;
