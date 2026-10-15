//! Scene-owned Pricing V2 contracts for multi-capability models.

use std::collections::BTreeSet;

use chrono::{DateTime, Datelike, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    model::BillingScene,
    usage::v2::{
        ImageSpec, ImageSpecSource, UsageCache, UsageDirection, UsageMeasure, UsageModality,
        UsagePurpose, UsageQuantityKey,
    },
};

use super::{ChargeTrigger, CurrencyCode};

pub const PRICING_V2_SCHEMA_VERSION: u32 = 2;
pub const PRICING_V2_DIGEST_DOMAIN: &str = "rate_card.pricing.v2";
pub const MAX_PRICE_ITEMS_V2: usize = 32;
pub const MAX_PRICE_TIERS_V2: usize = 32;
pub const MAX_IMAGE_SPEC_ROWS: usize = 128;
pub const MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD: usize = 512;
pub const MAX_SCHEDULE_WINDOWS_V2: usize = 64;
pub const MAX_PRICING_V2_PAYLOAD_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_SPEC_LABEL_BYTES: usize = 64;
pub const MAX_ADJUSTMENT_FACTOR_PPM_V2: i64 = 10_000_000;
const MAX_PRICE_ITEM_CANONICAL_BYTES: usize = 768;
const MAX_PRICE_BAND_FIXED_CANONICAL_BYTES: usize = 1_024;
const MAX_SPEC_ROW_CANONICAL_BYTES: usize = 768;
const MAX_SCHEDULE_WINDOW_CANONICAL_BYTES: usize = 256;
pub const MAX_PRICING_V2_WORST_CASE_BYTES: usize = 4_096
    + 2 * (1 + MAX_PRICE_TIERS_V2)
        * (MAX_PRICE_BAND_FIXED_CANONICAL_BYTES
            + MAX_PRICE_ITEMS_V2 * MAX_PRICE_ITEM_CANONICAL_BYTES)
    + MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD * MAX_SPEC_ROW_CANONICAL_BYTES
    + MAX_SCHEDULE_WINDOWS_V2 * MAX_SCHEDULE_WINDOW_CANONICAL_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum PriceSelectorV2 {
    RequestCount,
    Usage { key: UsageQuantityKey },
}

impl PriceSelectorV2 {
    pub fn validate_for_scene(self, scene: BillingScene) -> Result<(), RateCardV2Error> {
        match self {
            Self::RequestCount if scene == BillingScene::HostedImageTool => {
                Err(RateCardV2Error::RequestCountOwnedByPrimary)
            }
            Self::RequestCount => Ok(()),
            Self::Usage { key } => {
                key.validate()
                    .map_err(|_| RateCardV2Error::InvalidSelector)?;
                let allowed = match scene {
                    // A conversation may price its token usage, its input
                    // references and the platform's native final image output
                    // (per image). A non-final image output stays unpriced
                    // here because no conversation producer records one.
                    BillingScene::Conversation => {
                        key.measure == UsageMeasure::Token
                            || (key.measure == UsageMeasure::Image
                                && (key.direction == UsageDirection::Input
                                    || key.purpose == UsagePurpose::FinalImage))
                    }
                    BillingScene::ImageGeneration | BillingScene::ImageEdit => true,
                    BillingScene::HostedImageTool => true,
                    BillingScene::Embedding | BillingScene::Rerank | BillingScene::CountTokens => {
                        key.measure == UsageMeasure::Token
                            && key.direction == UsageDirection::Input
                            && key.purpose != UsagePurpose::Reasoning
                    }
                };
                if allowed {
                    Ok(())
                } else {
                    Err(RateCardV2Error::InvalidSelector)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecDimensionsV2 {
    pub pixel_size: bool,
    pub resolution_tier: bool,
    pub quality: bool,
}

impl ImageSpecDimensionsV2 {
    fn validate(self) -> Result<(), RateCardV2Error> {
        if self.pixel_size || self.resolution_tier || self.quality {
            Ok(())
        } else {
            Err(RateCardV2Error::InvalidSpecDimensions)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecLabelV2 {
    pub namespace: String,
    pub value: String,
}

impl SpecLabelV2 {
    pub fn new(
        namespace: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Self, RateCardV2Error> {
        let value = Self {
            namespace: namespace.into(),
            value: value.into(),
        };
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<(), RateCardV2Error> {
        for value in [&self.namespace, &self.value] {
            if value.is_empty()
                || value.len() > MAX_SPEC_LABEL_BYTES
                || value.trim() != value
                || value.chars().any(char::is_control)
            {
                return Err(RateCardV2Error::InvalidSpecLabel);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecKeyV2 {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub resolution_tier: Option<SpecLabelV2>,
    pub quality: Option<SpecLabelV2>,
}

impl ImageSpecKeyV2 {
    fn validate(&self, dimensions: ImageSpecDimensionsV2) -> Result<(), RateCardV2Error> {
        dimensions.validate()?;
        if self.width.is_some() != dimensions.pixel_size
            || self.height.is_some() != dimensions.pixel_size
            || self.resolution_tier.is_some() != dimensions.resolution_tier
            || self.quality.is_some() != dimensions.quality
            || self.width == Some(0)
            || self.height == Some(0)
        {
            return Err(RateCardV2Error::InvalidSpecKey);
        }
        if let Some(value) = &self.resolution_tier {
            value.validate()?;
        }
        if let Some(value) = &self.quality {
            value.validate()?;
        }
        Ok(())
    }

    pub(crate) fn from_observation(
        spec: &ImageSpec,
        dimensions: ImageSpecDimensionsV2,
        accept_request_declared: bool,
    ) -> Result<Self, PriceSelectionError> {
        let (width, height) = if dimensions.pixel_size {
            let width = spec
                .width
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            let height = spec
                .height
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            (Some(width.value), Some(height.value))
        } else {
            (None, None)
        };
        let resolution_tier = if dimensions.resolution_tier {
            let value = spec
                .resolution_tier
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            Some(SpecLabelV2 {
                namespace: value.namespace.as_str().to_owned(),
                value: value.value.as_str().to_owned(),
            })
        } else {
            None
        };
        let quality = if dimensions.quality {
            let value = spec
                .quality
                .as_ref()
                .filter(|value| {
                    accept_request_declared || value.source != ImageSpecSource::RequestDeclared
                })
                .ok_or(PriceSelectionError::UnknownSpec)?;
            Some(SpecLabelV2 {
                namespace: value.namespace.as_str().to_owned(),
                value: value.value.as_str().to_owned(),
            })
        } else {
            None
        };
        Ok(Self {
            width,
            height,
            resolution_tier,
            quality,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecPriceRowV2 {
    pub spec: ImageSpecKeyV2,
    pub amount_picos: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum UnitPriceV2 {
    Flat {
        amount_picos: i64,
        pricing_quantity: i64,
    },
    SpecTable {
        pricing_quantity: i64,
        dimensions: ImageSpecDimensionsV2,
        rows: Vec<ImageSpecPriceRowV2>,
        unmatched_spec_default_price: Option<i64>,
    },
}

impl UnitPriceV2 {
    fn validate(&self, selector: PriceSelectorV2) -> Result<(), RateCardV2Error> {
        match self {
            Self::Flat {
                amount_picos,
                pricing_quantity,
            } if *amount_picos >= 0 && *pricing_quantity > 0 => Ok(()),
            Self::Flat { .. } => Err(RateCardV2Error::InvalidPrice),
            Self::SpecTable {
                pricing_quantity,
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => {
                let PriceSelectorV2::Usage { key } = selector else {
                    return Err(RateCardV2Error::SpecTableRequiresImageCount);
                };
                if key.measure != UsageMeasure::Image
                    || key.direction != UsageDirection::Output
                    || key.purpose != UsagePurpose::FinalImage
                    || *pricing_quantity <= 0
                    || rows.is_empty()
                    || rows.len() > MAX_IMAGE_SPEC_ROWS
                    || unmatched_spec_default_price.is_some_and(|price| price < 0)
                {
                    return Err(RateCardV2Error::SpecTableRequiresImageCount);
                }
                dimensions.validate()?;
                let mut keys = BTreeSet::new();
                for row in rows {
                    row.spec.validate(*dimensions)?;
                    if row.amount_picos < 0 || !keys.insert(row.spec.clone()) {
                        return Err(RateCardV2Error::InvalidSpecRow);
                    }
                }
                Ok(())
            }
        }
    }

    fn shape(&self) -> UnitPriceShapeV2 {
        match self {
            Self::Flat {
                pricing_quantity, ..
            } => UnitPriceShapeV2::Flat {
                pricing_quantity: *pricing_quantity,
            },
            Self::SpecTable {
                pricing_quantity,
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => UnitPriceShapeV2::SpecTable {
                pricing_quantity: *pricing_quantity,
                dimensions: *dimensions,
                row_keys: rows.iter().map(|row| row.spec.clone()).collect(),
                has_unmatched_default: unmatched_spec_default_price.is_some(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UnitPriceShapeV2 {
    Flat {
        pricing_quantity: i64,
    },
    SpecTable {
        pricing_quantity: i64,
        dimensions: ImageSpecDimensionsV2,
        row_keys: Vec<ImageSpecKeyV2>,
        has_unmatched_default: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceItemV2 {
    pub selector: PriceSelectorV2,
    pub unit_price: UnitPriceV2,
    pub charge_trigger: Option<ChargeTrigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceBandV2 {
    pub min_basis_quantity: i64,
    pub items: Vec<PriceItemV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceProfileV2 {
    pub tier_basis: Option<UsageQuantityKey>,
    pub base: PriceBandV2,
    pub tiers: Vec<PriceBandV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleWindowV2 {
    pub day_selector: DaySelectorV2,
    pub start_minute: i16,
    pub end_minute: i16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum DaySelectorV2 {
    EveryDay,
    Weekdays,
    Weekends,
    ExplicitDays { weekdays: Vec<i16> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledPricingV2 {
    pub default_profile: PriceProfileV2,
    pub alternate_profile: PriceProfileV2,
    pub timezone: String,
    pub windows: Vec<ScheduleWindowV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingPayloadV2 {
    pub standard: Option<PriceProfileV2>,
    pub scheduled: Option<ScheduledPricingV2>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingPayloadV2 {
    scene: BillingScene,
    payload: PricingPayloadV2,
    canonical: String,
    digest: ContentDigest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectedPriceProfileV2 {
    Standard,
    PeriodicAlternate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelectedUnitPriceSourceV2 {
    Flat,
    SpecRow,
    UnmatchedSpecDefault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedUnitPriceV2 {
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub source: SelectedUnitPriceSourceV2,
}

impl ValidatedPricingPayloadV2 {
    pub fn try_new(
        scene: BillingScene,
        mut payload: PricingPayloadV2,
    ) -> Result<Self, RateCardV2Error> {
        canonicalize_pricing(&mut payload);
        validate_pricing(scene, &payload)?;
        let canonical = pricing_codec()?
            .encode(&payload)
            .map_err(|error| match error {
                CanonicalJsonError::OutputTooLarge => RateCardV2Error::PayloadTooLarge,
                _ => RateCardV2Error::InvalidPricing,
            })?;
        let digest = ContentDigest::compute(
            PRICING_V2_DIGEST_DOMAIN,
            PRICING_V2_SCHEMA_VERSION,
            &canonical,
        )
        .map_err(|_| RateCardV2Error::InvalidPricing)?;
        Ok(Self {
            scene,
            payload,
            canonical: String::from_utf8(canonical.into_vec())
                .map_err(|_| RateCardV2Error::InvalidPricing)?,
            digest,
        })
    }

    pub fn decode(
        scene: BillingScene,
        canonical: &str,
        digest: ContentDigest,
    ) -> Result<Self, RateCardV2Error> {
        let codec = pricing_codec()?;
        let canonicalized = codec
            .canonicalize(canonical.as_bytes())
            .map_err(|_| RateCardV2Error::InvalidPricing)?;
        let payload = codec
            .decode::<PricingPayloadV2>(canonical.as_bytes())
            .map_err(|_| RateCardV2Error::InvalidPricing)?;
        let expected = Self::try_new(scene, payload)?;
        if canonicalized.as_slice() != canonical.as_bytes()
            || expected.canonical != canonical
            || expected.digest != digest
        {
            return Err(RateCardV2Error::InvalidPricing);
        }
        Ok(expected)
    }

    pub const fn scene(&self) -> BillingScene {
        self.scene
    }

    pub fn payload(&self) -> &PricingPayloadV2 {
        &self.payload
    }

    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    pub fn profile_at(
        &self,
        pricing_at: i64,
    ) -> Result<(SelectedPriceProfileV2, &PriceProfileV2), PriceSelectionError> {
        if pricing_at < 0 {
            return Err(PriceSelectionError::InvalidTimestamp);
        }
        if let Some(profile) = &self.payload.standard {
            return Ok((SelectedPriceProfileV2::Standard, profile));
        }
        let scheduled = self
            .payload
            .scheduled
            .as_ref()
            .ok_or(PriceSelectionError::InvalidTimestamp)?;
        let timezone = scheduled
            .timezone
            .parse::<Tz>()
            .map_err(|_| PriceSelectionError::InvalidTimestamp)?;
        let utc = DateTime::<Utc>::from_timestamp_millis(pricing_at)
            .ok_or(PriceSelectionError::InvalidTimestamp)?;
        let local = utc.with_timezone(&timezone);
        let weekday = i16::try_from(local.weekday().number_from_monday())
            .map_err(|_| PriceSelectionError::InvalidTimestamp)?;
        let minute = i16::try_from(local.hour() * 60 + local.minute())
            .map_err(|_| PriceSelectionError::InvalidTimestamp)?;
        if scheduled.windows.iter().any(|window| {
            window.start_minute <= minute
                && minute < window.end_minute
                && selector_contains(&window.day_selector, weekday)
        }) {
            Ok((
                SelectedPriceProfileV2::PeriodicAlternate,
                &scheduled.alternate_profile,
            ))
        } else {
            Ok((SelectedPriceProfileV2::Standard, &scheduled.default_profile))
        }
    }

    pub fn select_price(
        &self,
        pricing_at: i64,
        selector: PriceSelectorV2,
        tier_basis_quantity: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPriceV2, PriceSelectionError> {
        let (_, profile) = self.profile_at(pricing_at)?;
        let band = profile.select_band(tier_basis_quantity)?;
        let item = band
            .items
            .iter()
            .find(|item| item.selector == selector)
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
                let spec = image_spec.ok_or(PriceSelectionError::UnknownSpec)?;
                let key = ImageSpecKeyV2::from_observation(spec, *dimensions, false)?;
                if let Some(row) = rows.iter().find(|row| row.spec == key) {
                    return Ok(SelectedUnitPriceV2 {
                        amount_picos: row.amount_picos,
                        pricing_quantity: *pricing_quantity,
                        source: SelectedUnitPriceSourceV2::SpecRow,
                    });
                }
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

    /// Dispatch-time price admission may use dimensions fixed by the final
    /// materialized request. Terminal rating still requires provider-reported,
    /// decoded, or contract-guaranteed facts and therefore uses `select_price`.
    pub fn select_price_for_dispatch(
        &self,
        pricing_at: i64,
        selector: PriceSelectorV2,
        tier_basis_quantity: Option<u64>,
        image_spec: Option<&ImageSpec>,
    ) -> Result<SelectedUnitPriceV2, PriceSelectionError> {
        let (_, profile) = self.profile_at(pricing_at)?;
        let band = profile.select_band(tier_basis_quantity)?;
        let item = band
            .items
            .iter()
            .find(|item| item.selector == selector)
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
                let spec = image_spec.ok_or(PriceSelectionError::UnknownSpec)?;
                let key = ImageSpecKeyV2::from_observation(spec, *dimensions, true)?;
                if let Some(row) = rows.iter().find(|row| row.spec == key) {
                    return Ok(SelectedUnitPriceV2 {
                        amount_picos: row.amount_picos,
                        pricing_quantity: *pricing_quantity,
                        source: SelectedUnitPriceSourceV2::SpecRow,
                    });
                }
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

    pub fn tier_basis_at(
        &self,
        pricing_at: i64,
    ) -> Result<Option<UsageQuantityKey>, PriceSelectionError> {
        self.profile_at(pricing_at)
            .map(|(_, profile)| profile.tier_basis)
    }

    pub fn selected_items(
        &self,
        pricing_at: i64,
        tier_basis_quantity: Option<u64>,
    ) -> Result<&[PriceItemV2], PriceSelectionError> {
        let (_, profile) = self.profile_at(pricing_at)?;
        profile
            .select_band(tier_basis_quantity)
            .map(|band| band.items.as_slice())
    }
}

impl PriceProfileV2 {
    pub(crate) fn select_band(
        &self,
        tier_basis_quantity: Option<u64>,
    ) -> Result<&PriceBandV2, PriceSelectionError> {
        if self.tiers.is_empty() {
            return Ok(&self.base);
        }
        let basis = tier_basis_quantity.ok_or(PriceSelectionError::UnknownTierBasis)?;
        let basis = i64::try_from(basis).map_err(|_| PriceSelectionError::UnknownTierBasis)?;
        Ok(self
            .tiers
            .iter()
            .filter(|band| band.min_basis_quantity <= basis)
            .max_by_key(|band| band.min_basis_quantity)
            .unwrap_or(&self.base))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateCardRootV2 {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: CurrencyCode,
    pub archived_at: Option<i64>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersionV2 {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub pricing_payload: String,
    pub payload_hash: ContentDigest,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardAggregateV2 {
    pub root: RateCardRootV2,
    pub versions: Vec<RateCardVersionV2>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateCardDeleteReferencesV2 {
    pub current_model_binding_count: usize,
    pub cost_fact_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardVersionPlanV2 {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: RateCardVersionV2,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardCancellationPlanV2 {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}

impl RateCardAggregateV2 {
    pub fn validate(&self, now: i64) -> Result<(), RateCardV2Error> {
        validate_root(&self.root)?;
        if now < 0 {
            return Err(RateCardV2Error::InvalidTimeline);
        }
        let mut ids = BTreeSet::new();
        let mut version_nos = BTreeSet::new();
        let mut live_effective = BTreeSet::new();
        let mut future_count = 0;
        for version in &self.versions {
            if version.id <= 0
                || version.rate_card_id != self.root.id
                || version.version_no <= 0
                || version.effective_from < 0
                || version.created_at < 0
                || !ids.insert(version.id)
                || !version_nos.insert(version.version_no)
                || version.cancelled_at.is_some() != version.cancellation_reason.is_some()
                || version.cancellation_reason.as_ref().is_some_and(|reason| {
                    reason.is_empty()
                        || reason.chars().count() > 500
                        || reason.chars().any(char::is_control)
                })
            {
                return Err(RateCardV2Error::InvalidTimeline);
            }
            if let Some(cancelled_at) = version.cancelled_at {
                if cancelled_at < version.created_at || cancelled_at >= version.effective_from {
                    return Err(RateCardV2Error::InvalidTimeline);
                }
            } else {
                if !live_effective.insert(version.effective_from) {
                    return Err(RateCardV2Error::InvalidTimeline);
                }
                future_count += usize::from(version.effective_from > now);
            }
            if version.pricing_schema_version != PRICING_V2_SCHEMA_VERSION {
                return Err(RateCardV2Error::InvalidPricing);
            }
            ValidatedPricingPayloadV2::decode(
                self.root.scene,
                &version.pricing_payload,
                version.payload_hash,
            )?;
        }
        if future_count > 1 {
            return Err(RateCardV2Error::FutureVersionExists);
        }
        Ok(())
    }

    pub fn plan_version(
        &self,
        expected_revision: i64,
        version_id: i64,
        effective_from: i64,
        pricing: ValidatedPricingPayloadV2,
        now: i64,
    ) -> Result<RateCardVersionPlanV2, RateCardV2Error> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardV2Error::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(RateCardV2Error::Archived);
        }
        if pricing.scene != self.root.scene || version_id <= 0 || effective_from < now {
            return Err(RateCardV2Error::InvalidTimeline);
        }
        if effective_from > now
            && self
                .versions
                .iter()
                .any(|version| version.cancelled_at.is_none() && version.effective_from > now)
        {
            return Err(RateCardV2Error::FutureVersionExists);
        }
        let version_no = self
            .versions
            .iter()
            .map(|version| version.version_no)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(RateCardV2Error::Overflow)?;
        Ok(RateCardVersionPlanV2::Create {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardV2Error::Overflow)?,
            version: RateCardVersionV2 {
                id: version_id,
                rate_card_id: self.root.id,
                version_no,
                effective_from,
                pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
                pricing_payload: pricing.canonical,
                payload_hash: pricing.digest,
                cancelled_at: None,
                cancellation_reason: None,
                created_at: now,
            },
        })
    }

    pub fn plan_cancel(
        &self,
        expected_revision: i64,
        version_id: i64,
        now: i64,
        reason: String,
    ) -> Result<RateCardCancellationPlanV2, RateCardV2Error> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardV2Error::RevisionConflict);
        }
        let version = self
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or(RateCardV2Error::CancellationNotAllowed)?;
        let reason = reason.trim().to_owned();
        if version.cancelled_at.is_some()
            || now < version.created_at
            || now >= version.effective_from
            || reason.is_empty()
            || reason.chars().count() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(RateCardV2Error::CancellationNotAllowed);
        }
        Ok(RateCardCancellationPlanV2::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardV2Error::Overflow)?,
            version_id,
            cancelled_at: now,
            reason,
        })
    }

    pub fn effective_version(&self, pricing_at: i64) -> Option<&RateCardVersionV2> {
        self.versions
            .iter()
            .filter(|version| {
                version.cancelled_at.is_none() && version.effective_from <= pricing_at
            })
            .max_by_key(|version| (version.effective_from, version.id))
    }

    pub fn validate_physical_delete(
        &self,
        now: i64,
        references: RateCardDeleteReferencesV2,
    ) -> Result<(), RateCardV2Error> {
        self.validate(now)?;
        let any_effective = self
            .versions
            .iter()
            .any(|version| version.cancelled_at.is_none() && version.effective_from <= now);
        let all_future_cancelled = self
            .versions
            .iter()
            .filter(|version| version.effective_from > now)
            .all(|version| version.cancelled_at.is_some());
        if any_effective
            || !all_future_cancelled
            || references.current_model_binding_count != 0
            || references.cost_fact_count != 0
        {
            Err(RateCardV2Error::DeleteNotAllowed)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingAdjustmentV2 {
    pub id: i64,
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
    pub created_at: i64,
}

impl PricingAdjustmentV2 {
    pub fn validate(&self) -> Result<(), RateCardV2Error> {
        if self.id <= 0
            || self.model_id <= 0
            || self.name.trim().is_empty()
            || self.name.trim() != self.name
            || self.name.len() > 120
            || self.name.chars().any(char::is_control)
            || self.description.as_ref().is_some_and(|description| {
                description.len() > 1_000 || description.chars().any(char::is_control)
            })
            || !(0..=MAX_ADJUSTMENT_FACTOR_PPM_V2).contains(&self.factor_ppm)
            || self.created_at < 0
            || self.starts_at < self.created_at
            || self.ends_at <= self.starts_at
            || self
                .stopped_at
                .is_some_and(|stopped| stopped < self.starts_at || stopped >= self.ends_at)
        {
            Err(RateCardV2Error::InvalidAdjustment)
        } else {
            Ok(())
        }
    }
}

pub fn validate_pricing_adjustments_v2(
    adjustments: &[PricingAdjustmentV2],
) -> Result<(), RateCardV2Error> {
    for adjustment in adjustments {
        adjustment.validate()?;
    }
    for (index, current) in adjustments.iter().enumerate() {
        if adjustments[..index].iter().any(|previous| {
            previous.model_id == current.model_id
                && current.starts_at < previous.stopped_at.unwrap_or(previous.ends_at)
                && previous.starts_at < current.stopped_at.unwrap_or(current.ends_at)
        }) {
            return Err(RateCardV2Error::InvalidAdjustment);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RateCardV2Error {
    #[error("Pricing V2 payload is invalid")]
    InvalidPricing,
    #[error("Pricing V2 payload exceeds its canonical byte budget")]
    PayloadTooLarge,
    #[error("price selector is invalid for the BillingScene")]
    InvalidSelector,
    #[error("HOSTED_IMAGE_TOOL cannot own REQUEST_COUNT")]
    RequestCountOwnedByPrimary,
    #[error("price selectors overlap and could charge the same quantity twice")]
    OverlappingSelector,
    #[error("price value or pricing quantity is invalid")]
    InvalidPrice,
    #[error("image specification dimensions are empty")]
    InvalidSpecDimensions,
    #[error("image specification label is invalid")]
    InvalidSpecLabel,
    #[error("image specification key is incomplete or contains an unselected dimension")]
    InvalidSpecKey,
    #[error("image specification row is invalid or duplicated")]
    InvalidSpecRow,
    #[error("SPEC_TABLE requires a final image output count selector")]
    SpecTableRequiresImageCount,
    #[error("price profile or tier shape is invalid")]
    InvalidProfile,
    #[error("scheduled pricing is invalid")]
    InvalidSchedule,
    #[error("Rate Card metadata is invalid")]
    InvalidMetadata,
    #[error("Rate Card timeline is invalid")]
    InvalidTimeline,
    #[error("Rate Card revision conflict")]
    RevisionConflict,
    #[error("Rate Card already has a live future Version")]
    FutureVersionExists,
    #[error("Rate Card is archived")]
    Archived,
    #[error("Rate Card Version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("Rate Card cannot be physically deleted")]
    DeleteNotAllowed,
    #[error("Pricing Adjustment is invalid or overlaps")]
    InvalidAdjustment,
    #[error("Rate Card revision or version overflow")]
    Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceSelectionError {
    #[error("pricing_at is invalid")]
    InvalidTimestamp,
    #[error("tier basis is unknown")]
    UnknownTierBasis,
    #[error("the selected quantity has no configured price")]
    MissingPrice,
    #[error("the actual image specification lacks a required dimension")]
    UnknownSpec,
    #[error("the complete image specification has no matching row or explicit default")]
    UnmatchedSpec,
}

fn validate_pricing(
    scene: BillingScene,
    payload: &PricingPayloadV2,
) -> Result<(), RateCardV2Error> {
    if pricing_spec_row_count(payload)? > MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD {
        return Err(RateCardV2Error::PayloadTooLarge);
    }
    match (&payload.standard, &payload.scheduled) {
        (Some(profile), None) => validate_profile(scene, profile),
        (None, Some(scheduled)) => {
            validate_profile(scene, &scheduled.default_profile)?;
            validate_profile(scene, &scheduled.alternate_profile)?;
            if profile_shape(&scheduled.default_profile)
                != profile_shape(&scheduled.alternate_profile)
                || scheduled.timezone.parse::<Tz>().is_err()
                || scheduled.windows.is_empty()
                || scheduled.windows.len() > MAX_SCHEDULE_WINDOWS_V2
            {
                return Err(RateCardV2Error::InvalidSchedule);
            }
            validate_schedule(&scheduled.windows)
        }
        _ => Err(RateCardV2Error::InvalidPricing),
    }
}

fn pricing_spec_row_count(payload: &PricingPayloadV2) -> Result<usize, RateCardV2Error> {
    let profiles = payload.standard.iter().chain(
        payload
            .scheduled
            .iter()
            .flat_map(|scheduled| [&scheduled.default_profile, &scheduled.alternate_profile]),
    );
    profiles
        .flat_map(|profile| std::iter::once(&profile.base).chain(&profile.tiers))
        .flat_map(|band| &band.items)
        .try_fold(0_usize, |total, item| {
            let rows = match &item.unit_price {
                UnitPriceV2::Flat { .. } => 0,
                UnitPriceV2::SpecTable { rows, .. } => rows.len(),
            };
            total.checked_add(rows).ok_or(RateCardV2Error::Overflow)
        })
}

fn validate_profile(scene: BillingScene, profile: &PriceProfileV2) -> Result<(), RateCardV2Error> {
    if profile.base.min_basis_quantity != 0 || profile.tiers.len() > MAX_PRICE_TIERS_V2 {
        return Err(RateCardV2Error::InvalidProfile);
    }
    match (profile.tiers.is_empty(), profile.tier_basis) {
        (true, None) => {}
        (false, Some(key)) if key.measure == UsageMeasure::Token => {
            key.validate()
                .map_err(|_| RateCardV2Error::InvalidProfile)?;
        }
        _ => return Err(RateCardV2Error::InvalidProfile),
    }
    validate_band(scene, &profile.base)?;
    let shape = band_shape(&profile.base);
    let mut previous = 0;
    for tier in &profile.tiers {
        if tier.min_basis_quantity <= previous || band_shape(tier) != shape {
            return Err(RateCardV2Error::InvalidProfile);
        }
        validate_band(scene, tier)?;
        previous = tier.min_basis_quantity;
    }
    Ok(())
}

fn validate_band(scene: BillingScene, band: &PriceBandV2) -> Result<(), RateCardV2Error> {
    if band.items.is_empty() || band.items.len() > MAX_PRICE_ITEMS_V2 {
        return Err(RateCardV2Error::InvalidProfile);
    }
    let mut selectors = BTreeSet::new();
    for item in &band.items {
        item.selector.validate_for_scene(scene)?;
        if !selectors.insert(item.selector) {
            return Err(RateCardV2Error::OverlappingSelector);
        }
        if (item.selector == PriceSelectorV2::RequestCount) != item.charge_trigger.is_some() {
            return Err(RateCardV2Error::InvalidPrice);
        }
        item.unit_price.validate(item.selector)?;
    }
    let selectors = selectors.into_iter().collect::<Vec<_>>();
    for (index, left) in selectors.iter().enumerate() {
        if selectors[index + 1..]
            .iter()
            .any(|right| selectors_overlap(*left, *right))
        {
            return Err(RateCardV2Error::OverlappingSelector);
        }
    }
    Ok(())
}

fn selectors_overlap(left: PriceSelectorV2, right: PriceSelectorV2) -> bool {
    let (PriceSelectorV2::Usage { key: left }, PriceSelectorV2::Usage { key: right }) =
        (left, right)
    else {
        return false;
    };
    if left.measure != right.measure {
        return false;
    }
    dimension_overlaps(left.direction, right.direction, UsageDirection::Total)
        && dimension_overlaps(left.modality, right.modality, UsageModality::All)
        && dimension_overlaps(left.cache, right.cache, UsageCache::Aggregate)
        && dimension_overlaps(left.purpose, right.purpose, UsagePurpose::ProviderTotal)
}

fn dimension_overlaps<T: Copy + Eq>(left: T, right: T, aggregate: T) -> bool {
    left == right || left == aggregate || right == aggregate
}

fn band_shape(
    band: &PriceBandV2,
) -> Vec<(PriceSelectorV2, UnitPriceShapeV2, Option<ChargeTrigger>)> {
    band.items
        .iter()
        .map(|item| (item.selector, item.unit_price.shape(), item.charge_trigger))
        .collect()
}

fn profile_shape(
    profile: &PriceProfileV2,
) -> (
    Option<UsageQuantityKey>,
    Vec<(
        i64,
        Vec<(PriceSelectorV2, UnitPriceShapeV2, Option<ChargeTrigger>)>,
    )>,
) {
    (
        profile.tier_basis,
        std::iter::once(&profile.base)
            .chain(&profile.tiers)
            .map(|band| (band.min_basis_quantity, band_shape(band)))
            .collect(),
    )
}

pub(crate) fn normalize_standard_profile(
    scene: BillingScene,
    profile: PriceProfileV2,
) -> Result<PriceProfileV2, RateCardV2Error> {
    let pricing = ValidatedPricingPayloadV2::try_new(
        scene,
        PricingPayloadV2 {
            standard: Some(profile),
            scheduled: None,
        },
    )?;
    pricing
        .payload
        .standard
        .ok_or(RateCardV2Error::InvalidPricing)
}

pub(crate) fn price_profiles_have_same_shape(
    left: &PriceProfileV2,
    right: &PriceProfileV2,
) -> bool {
    profile_shape(left) == profile_shape(right)
}

fn validate_root(root: &RateCardRootV2) -> Result<(), RateCardV2Error> {
    if root.id <= 0
        || root.name_key.is_empty()
        || root.name_key != root.name_key.trim().to_lowercase()
        || root.name.trim().is_empty()
        || root.name.len() > 120
        || root.name.chars().any(char::is_control)
        || root.description.as_ref().is_some_and(|description| {
            description.len() > 1_000 || description.chars().any(char::is_control)
        })
        || root.revision < 0
        || root.created_at < 0
        || root.updated_at < root.created_at
    {
        Err(RateCardV2Error::InvalidMetadata)
    } else {
        Ok(())
    }
}

fn selector_days(selector: &DaySelectorV2) -> Result<Vec<i16>, RateCardV2Error> {
    Ok(match selector {
        DaySelectorV2::EveryDay => (1..=7).collect(),
        DaySelectorV2::Weekdays => (1..=5).collect(),
        DaySelectorV2::Weekends => vec![6, 7],
        DaySelectorV2::ExplicitDays { weekdays } => {
            let days = weekdays.iter().copied().collect::<BTreeSet<_>>();
            if days.is_empty()
                || days.len() != weekdays.len()
                || days.iter().any(|day| !(1..=7).contains(day))
            {
                return Err(RateCardV2Error::InvalidSchedule);
            }
            days.into_iter().collect()
        }
    })
}

fn selector_contains(selector: &DaySelectorV2, weekday: i16) -> bool {
    match selector {
        DaySelectorV2::EveryDay => true,
        DaySelectorV2::Weekdays => weekday <= 5,
        DaySelectorV2::Weekends => weekday >= 6,
        DaySelectorV2::ExplicitDays { weekdays } => weekdays.contains(&weekday),
    }
}

fn validate_schedule(windows: &[ScheduleWindowV2]) -> Result<(), RateCardV2Error> {
    let mut expanded = Vec::<(i16, i16, i16)>::new();
    for window in windows {
        if window.start_minute < 0
            || window.end_minute > 1_440
            || window.start_minute >= window.end_minute
        {
            return Err(RateCardV2Error::InvalidSchedule);
        }
        for day in selector_days(&window.day_selector)? {
            if expanded.iter().any(|(existing_day, start, end)| {
                *existing_day == day && window.start_minute < *end && *start < window.end_minute
            }) {
                return Err(RateCardV2Error::InvalidSchedule);
            }
            expanded.push((day, window.start_minute, window.end_minute));
        }
    }
    Ok(())
}

fn canonicalize_pricing(payload: &mut PricingPayloadV2) {
    let normalize_profile = |profile: &mut PriceProfileV2| {
        let normalize_band = |band: &mut PriceBandV2| {
            for item in &mut band.items {
                if let UnitPriceV2::SpecTable { rows, .. } = &mut item.unit_price {
                    rows.sort_by(|left, right| left.spec.cmp(&right.spec));
                }
            }
            band.items.sort_by_key(|item| item.selector);
        };
        normalize_band(&mut profile.base);
        profile.tiers.sort_by_key(|band| band.min_basis_quantity);
        for tier in &mut profile.tiers {
            normalize_band(tier);
        }
    };
    if let Some(profile) = &mut payload.standard {
        normalize_profile(profile);
    }
    if let Some(scheduled) = &mut payload.scheduled {
        normalize_profile(&mut scheduled.default_profile);
        normalize_profile(&mut scheduled.alternate_profile);
        for window in &mut scheduled.windows {
            if let DaySelectorV2::ExplicitDays { weekdays } = &mut window.day_selector {
                weekdays.sort_unstable();
            }
        }
        scheduled.windows.sort_by_key(|window| {
            (
                selector_days(&window.day_selector).unwrap_or_default(),
                window.start_minute,
                window.end_minute,
            )
        });
    }
}

fn pricing_codec() -> Result<CanonicalJsonCodec, RateCardV2Error> {
    CanonicalJsonCodec::try_new(MAX_PRICING_V2_PAYLOAD_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| RateCardV2Error::InvalidPricing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageSpecValue, NamespacedImageSpecValue, TOKEN_INPUT_STANDARD,
        TOKEN_OUTPUT_STANDARD, UsageObservationScope,
    };

    fn flat(amount_picos: i64) -> UnitPriceV2 {
        UnitPriceV2::Flat {
            amount_picos,
            pricing_quantity: 1_000_000,
        }
    }

    fn item(selector: PriceSelectorV2, amount_picos: i64) -> PriceItemV2 {
        PriceItemV2 {
            selector,
            unit_price: flat(amount_picos),
            charge_trigger: (selector == PriceSelectorV2::RequestCount)
                .then_some(ChargeTrigger::UpstreamDispatched),
        }
    }

    fn profile(items: Vec<PriceItemV2>) -> PriceProfileV2 {
        PriceProfileV2 {
            tier_basis: None,
            base: PriceBandV2 {
                min_basis_quantity: 0,
                items,
            },
            tiers: Vec::new(),
        }
    }

    fn payload(scene: BillingScene, items: Vec<PriceItemV2>) -> ValidatedPricingPayloadV2 {
        ValidatedPricingPayloadV2::try_new(
            scene,
            PricingPayloadV2 {
                standard: Some(profile(items)),
                scheduled: None,
            },
        )
        .unwrap()
    }

    fn usage(key: UsageQuantityKey) -> PriceSelectorV2 {
        PriceSelectorV2::Usage { key }
    }

    fn image_spec(width: u32, height: u32, tier: &str, quality: &str) -> ImageSpec {
        ImageSpec {
            width: Some(ImageSpecValue {
                value: width,
                source: ImageSpecSource::ProviderReported,
            }),
            height: Some(ImageSpecValue {
                value: height,
                source: ImageSpecSource::ProviderReported,
            }),
            resolution_tier: Some(
                NamespacedImageSpecValue::new(
                    "openai.images",
                    tier,
                    ImageSpecSource::ProviderReported,
                )
                .unwrap(),
            ),
            quality: Some(
                NamespacedImageSpecValue::new(
                    "openai.images",
                    quality,
                    ImageSpecSource::ProviderReported,
                )
                .unwrap(),
            ),
        }
    }

    #[test]
    fn scene_owned_payload_is_canonical_and_independent_of_item_order() {
        let left = payload(
            BillingScene::Conversation,
            vec![
                item(usage(TOKEN_OUTPUT_STANDARD), 2),
                item(usage(TOKEN_INPUT_STANDARD), 1),
            ],
        );
        let right = payload(
            BillingScene::Conversation,
            vec![
                item(usage(TOKEN_INPUT_STANDARD), 1),
                item(usage(TOKEN_OUTPUT_STANDARD), 2),
            ],
        );
        assert_eq!(left.scene(), BillingScene::Conversation);
        assert_eq!(left.canonical(), right.canonical());
        assert_eq!(left.digest(), right.digest());
        let changed = payload(
            BillingScene::Conversation,
            vec![
                item(usage(TOKEN_INPUT_STANDARD), 1),
                item(usage(TOKEN_OUTPUT_STANDARD), 3),
            ],
        );
        assert_ne!(left.digest(), changed.digest());
        assert!(
            ValidatedPricingPayloadV2::decode(
                BillingScene::Conversation,
                left.canonical(),
                left.digest()
            )
            .is_ok()
        );
        assert!(
            ValidatedPricingPayloadV2::decode(
                BillingScene::Embedding,
                left.canonical(),
                left.digest()
            )
            .is_err()
        );
    }

    #[test]
    fn a_conversation_prices_native_final_images_but_not_other_image_output() {
        let image_input = UsageQuantityKey {
            measure: UsageMeasure::Image,
            direction: UsageDirection::Input,
            modality: UsageModality::Image,
            cache: UsageCache::NotApplicable,
            purpose: UsagePurpose::ReferenceImage,
            scope: UsageObservationScope::Component,
        };
        let card = |key| {
            ValidatedPricingPayloadV2::try_new(
                BillingScene::Conversation,
                PricingPayloadV2 {
                    standard: Some(profile(vec![item(usage(key), 7)])),
                    scheduled: None,
                },
            )
        };
        // The primary conversation component may price its tokens, its input
        // references and its native final image output per image.
        assert!(card(TOKEN_INPUT_STANDARD).is_ok());
        assert!(card(image_input).is_ok());
        assert!(card(IMAGE_OUTPUT_FINAL).is_ok());
        // Any other image output is not a conversation fact and stays refused.
        assert_eq!(
            card(UsageQuantityKey {
                purpose: UsagePurpose::Standard,
                ..IMAGE_OUTPUT_FINAL
            }),
            Err(RateCardV2Error::InvalidSelector)
        );
        assert_eq!(
            card(UsageQuantityKey {
                purpose: UsagePurpose::MaskImage,
                ..IMAGE_OUTPUT_FINAL
            }),
            Err(RateCardV2Error::InvalidSelector)
        );
    }

    #[test]
    fn overlapping_token_totals_and_subsets_are_rejected_but_image_and_token_are_distinct() {
        let total = UsageQuantityKey {
            direction: UsageDirection::Input,
            modality: UsageModality::All,
            cache: UsageCache::Aggregate,
            purpose: UsagePurpose::ProviderTotal,
            ..TOKEN_INPUT_STANDARD
        };
        assert_eq!(
            ValidatedPricingPayloadV2::try_new(
                BillingScene::Conversation,
                PricingPayloadV2 {
                    standard: Some(profile(vec![
                        item(usage(total), 1),
                        item(usage(TOKEN_INPUT_STANDARD), 1),
                    ])),
                    scheduled: None,
                }
            ),
            Err(RateCardV2Error::OverlappingSelector)
        );
        assert!(
            ValidatedPricingPayloadV2::try_new(
                BillingScene::ImageGeneration,
                PricingPayloadV2 {
                    standard: Some(profile(vec![
                        item(usage(TOKEN_INPUT_STANDARD), 1),
                        item(usage(IMAGE_OUTPUT_FINAL), 1),
                    ])),
                    scheduled: None,
                }
            )
            .is_ok()
        );
        let invocation = UsageQuantityKey {
            scope: UsageObservationScope::Invocation,
            ..TOKEN_INPUT_STANDARD
        };
        assert_eq!(
            ValidatedPricingPayloadV2::try_new(
                BillingScene::Conversation,
                PricingPayloadV2 {
                    standard: Some(profile(vec![
                        item(usage(TOKEN_INPUT_STANDARD), 1),
                        item(usage(invocation), 1),
                    ])),
                    scheduled: None,
                }
            ),
            Err(RateCardV2Error::OverlappingSelector)
        );
    }

    #[test]
    fn spec_table_requires_complete_exact_namespaced_match_before_using_default() {
        let dimensions = ImageSpecDimensionsV2 {
            pixel_size: true,
            resolution_tier: true,
            quality: true,
        };
        let row = ImageSpecPriceRowV2 {
            spec: ImageSpecKeyV2 {
                width: Some(1024),
                height: Some(1024),
                resolution_tier: Some(SpecLabelV2::new("openai.images", "1K").unwrap()),
                quality: Some(SpecLabelV2::new("openai.images", "high").unwrap()),
            },
            amount_picos: 25,
        };
        let pricing = payload(
            BillingScene::ImageGeneration,
            vec![PriceItemV2 {
                selector: usage(IMAGE_OUTPUT_FINAL),
                unit_price: UnitPriceV2::SpecTable {
                    pricing_quantity: 1,
                    dimensions,
                    rows: vec![row],
                    unmatched_spec_default_price: Some(40),
                },
                charge_trigger: None,
            }],
        );
        assert_eq!(
            pricing
                .select_price(
                    0,
                    usage(IMAGE_OUTPUT_FINAL),
                    None,
                    Some(&image_spec(1024, 1024, "1K", "high"))
                )
                .unwrap(),
            SelectedUnitPriceV2 {
                amount_picos: 25,
                pricing_quantity: 1,
                source: SelectedUnitPriceSourceV2::SpecRow,
            }
        );
        assert_eq!(
            pricing
                .select_price(
                    0,
                    usage(IMAGE_OUTPUT_FINAL),
                    None,
                    Some(&image_spec(2048, 2048, "2K", "high"))
                )
                .unwrap()
                .source,
            SelectedUnitPriceSourceV2::UnmatchedSpecDefault
        );
        let mut other_namespace = image_spec(1024, 1024, "1K", "high");
        other_namespace.resolution_tier = Some(
            NamespacedImageSpecValue::new(
                "gemini.generateContent",
                "1K",
                ImageSpecSource::ProviderReported,
            )
            .unwrap(),
        );
        assert_eq!(
            pricing
                .select_price(0, usage(IMAGE_OUTPUT_FINAL), None, Some(&other_namespace))
                .unwrap()
                .source,
            SelectedUnitPriceSourceV2::UnmatchedSpecDefault
        );
        for namespace in ["xai.images", "newapi.images"] {
            let mut platform_spec = image_spec(1024, 1024, "1K", "high");
            platform_spec.resolution_tier = Some(
                NamespacedImageSpecValue::new(namespace, "1K", ImageSpecSource::ProviderReported)
                    .unwrap(),
            );
            assert_eq!(
                pricing
                    .select_price(0, usage(IMAGE_OUTPUT_FINAL), None, Some(&platform_spec))
                    .unwrap()
                    .source,
                SelectedUnitPriceSourceV2::UnmatchedSpecDefault,
            );
        }
        let mut unknown = image_spec(1024, 1024, "1K", "high");
        unknown.quality = None;
        assert_eq!(
            pricing.select_price(0, usage(IMAGE_OUTPUT_FINAL), None, Some(&unknown)),
            Err(PriceSelectionError::UnknownSpec)
        );
        let mut declared_only = image_spec(1024, 1024, "1K", "high");
        declared_only.quality.as_mut().unwrap().source = ImageSpecSource::RequestDeclared;
        assert_eq!(
            pricing.select_price(0, usage(IMAGE_OUTPUT_FINAL), None, Some(&declared_only)),
            Err(PriceSelectionError::UnknownSpec)
        );
    }

    #[test]
    fn flat_price_needs_no_spec_and_zero_is_different_from_missing() {
        let pricing = payload(
            BillingScene::ImageGeneration,
            vec![item(usage(IMAGE_OUTPUT_FINAL), 0)],
        );
        assert_eq!(
            pricing
                .select_price(0, usage(IMAGE_OUTPUT_FINAL), None, None)
                .unwrap()
                .amount_picos,
            0
        );
        assert_eq!(
            pricing.select_price(0, usage(TOKEN_INPUT_STANDARD), None, None),
            Err(PriceSelectionError::MissingPrice)
        );
    }

    #[test]
    fn tier_basis_must_be_known_and_selects_the_highest_matching_band() {
        let base = PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![item(usage(TOKEN_INPUT_STANDARD), 1)],
        };
        let tier = PriceBandV2 {
            min_basis_quantity: 100,
            items: vec![item(usage(TOKEN_INPUT_STANDARD), 2)],
        };
        let pricing = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: Some(TOKEN_INPUT_STANDARD),
                    base,
                    tiers: vec![tier],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        assert_eq!(
            pricing.select_price(0, usage(TOKEN_INPUT_STANDARD), None, None),
            Err(PriceSelectionError::UnknownTierBasis)
        );
        assert_eq!(
            pricing
                .select_price(0, usage(TOKEN_INPUT_STANDARD), Some(100), None)
                .unwrap()
                .amount_picos,
            2
        );
    }

    #[test]
    fn scheduled_profile_uses_timezone_and_canonical_window_order() {
        let default_profile = profile(vec![item(usage(TOKEN_INPUT_STANDARD), 1)]);
        let alternate_profile = profile(vec![item(usage(TOKEN_INPUT_STANDARD), 2)]);
        let pricing = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: None,
                scheduled: Some(ScheduledPricingV2 {
                    default_profile,
                    alternate_profile,
                    timezone: "Asia/Shanghai".into(),
                    windows: vec![ScheduleWindowV2 {
                        day_selector: DaySelectorV2::EveryDay,
                        start_minute: 8 * 60,
                        end_minute: 9 * 60,
                    }],
                }),
            },
        )
        .unwrap();
        let at = DateTime::parse_from_rfc3339("2026-09-19T00:30:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            pricing
                .select_price(at, usage(TOKEN_INPUT_STANDARD), None, None)
                .unwrap()
                .amount_picos,
            2
        );
    }

    #[test]
    fn hosted_tool_cannot_duplicate_request_count() {
        assert_eq!(
            ValidatedPricingPayloadV2::try_new(
                BillingScene::HostedImageTool,
                PricingPayloadV2 {
                    standard: Some(profile(vec![item(PriceSelectorV2::RequestCount, 1)])),
                    scheduled: None,
                }
            ),
            Err(RateCardV2Error::RequestCountOwnedByPrimary)
        );
    }

    #[test]
    fn immutable_version_plan_is_scene_bound_and_cas_guarded() {
        let pricing = payload(
            BillingScene::ImageGeneration,
            vec![item(usage(IMAGE_OUTPUT_FINAL), 1)],
        );
        let aggregate = RateCardAggregateV2 {
            root: RateCardRootV2 {
                id: 1,
                name_key: "images".into(),
                name: "Images".into(),
                description: None,
                scene: BillingScene::ImageGeneration,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 0,
                updated_at: 0,
            },
            versions: Vec::new(),
        };
        assert!(matches!(
            aggregate.plan_version(0, 2, 10, pricing, 1).unwrap(),
            RateCardVersionPlanV2::Create {
                new_revision: 1,
                version: RateCardVersionV2 {
                    version_no: 1,
                    pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
                    ..
                },
                ..
            }
        ));
        let wrong_scene = payload(
            BillingScene::Conversation,
            vec![item(usage(TOKEN_INPUT_STANDARD), 1)],
        );
        assert_eq!(
            aggregate.plan_version(0, 2, 10, wrong_scene, 1),
            Err(RateCardV2Error::InvalidTimeline)
        );
        let pricing = payload(
            BillingScene::ImageGeneration,
            vec![item(usage(IMAGE_OUTPUT_FINAL), 1)],
        );
        assert_eq!(
            aggregate.plan_version(9, 2, 10, pricing, 1),
            Err(RateCardV2Error::RevisionConflict)
        );
    }

    #[test]
    fn future_version_cancellation_and_delete_guards_preserve_lifecycle() {
        let pricing = payload(
            BillingScene::ImageGeneration,
            vec![item(usage(IMAGE_OUTPUT_FINAL), 1)],
        );
        let root = RateCardRootV2 {
            id: 1,
            name_key: "images".into(),
            name: "Images".into(),
            description: None,
            scene: BillingScene::ImageGeneration,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 0,
            updated_at: 0,
        };
        let empty = RateCardAggregateV2 {
            root: root.clone(),
            versions: Vec::new(),
        };
        let RateCardVersionPlanV2::Create { version, .. } =
            empty.plan_version(0, 2, 10, pricing, 1).unwrap();
        let mut aggregate = RateCardAggregateV2 {
            root: RateCardRootV2 {
                revision: 1,
                updated_at: 1,
                ..root
            },
            versions: vec![version],
        };
        assert!(aggregate.effective_version(9).is_none());
        assert!(aggregate.effective_version(10).is_some());
        assert_eq!(
            aggregate.validate_physical_delete(
                5,
                RateCardDeleteReferencesV2 {
                    current_model_binding_count: 0,
                    cost_fact_count: 0,
                }
            ),
            Err(RateCardV2Error::DeleteNotAllowed)
        );
        assert!(matches!(
            aggregate.plan_cancel(1, 2, 5, "withdraw".into()).unwrap(),
            RateCardCancellationPlanV2::Cancel {
                new_revision: 2,
                version_id: 2,
                ..
            }
        ));
        aggregate.root.revision = 2;
        aggregate.root.updated_at = 5;
        aggregate.versions[0].cancelled_at = Some(5);
        aggregate.versions[0].cancellation_reason = Some("withdraw".into());
        assert!(
            aggregate
                .validate_physical_delete(
                    5,
                    RateCardDeleteReferencesV2 {
                        current_model_binding_count: 0,
                        cost_fact_count: 0,
                    }
                )
                .is_ok()
        );
    }

    #[test]
    fn pricing_adjustments_remain_owned_by_model_identity() {
        let first = PricingAdjustmentV2 {
            id: 1,
            model_id: 10,
            name: "model discount".into(),
            description: None,
            factor_ppm: 900_000,
            starts_at: 10,
            ends_at: 20,
            stopped_at: None,
            created_at: 1,
        };
        let mut other_model = first.clone();
        other_model.id = 2;
        other_model.model_id = 11;
        assert!(validate_pricing_adjustments_v2(&[first.clone(), other_model]).is_ok());
        let mut overlap = first.clone();
        overlap.id = 3;
        overlap.starts_at = 15;
        overlap.ends_at = 25;
        assert_eq!(
            validate_pricing_adjustments_v2(&[first, overlap]),
            Err(RateCardV2Error::InvalidAdjustment)
        );
    }

    #[test]
    fn spec_rows_are_canonical_regardless_of_input_order_and_payload_is_bounded() {
        let dimensions = ImageSpecDimensionsV2 {
            pixel_size: true,
            resolution_tier: false,
            quality: false,
        };
        let row = |size| ImageSpecPriceRowV2 {
            spec: ImageSpecKeyV2 {
                width: Some(size),
                height: Some(size),
                resolution_tier: None,
                quality: None,
            },
            amount_picos: i64::from(size),
        };
        let build = |rows| {
            payload(
                BillingScene::ImageGeneration,
                vec![PriceItemV2 {
                    selector: usage(IMAGE_OUTPUT_FINAL),
                    unit_price: UnitPriceV2::SpecTable {
                        pricing_quantity: 1,
                        dimensions,
                        rows,
                        unmatched_spec_default_price: None,
                    },
                    charge_trigger: None,
                }],
            )
        };
        let left = build(vec![row(2048), row(1024)]);
        let right = build(vec![row(1024), row(2048)]);
        assert_eq!(left.canonical(), right.canonical());
        assert_eq!(left.digest(), right.digest());
        assert!(left.canonical().len() <= MAX_PRICING_V2_PAYLOAD_BYTES);
        assert!(MAX_PRICING_V2_WORST_CASE_BYTES <= MAX_PRICING_V2_PAYLOAD_BYTES);

        assert_eq!(
            ValidatedPricingPayloadV2::try_new(
                BillingScene::ImageGeneration,
                PricingPayloadV2 {
                    standard: Some(profile(vec![PriceItemV2 {
                        selector: usage(IMAGE_OUTPUT_FINAL),
                        unit_price: UnitPriceV2::SpecTable {
                            pricing_quantity: 1,
                            dimensions,
                            rows: vec![row(1024), row(1024)],
                            unmatched_spec_default_price: None,
                        },
                        charge_trigger: None,
                    }])),
                    scheduled: None,
                }
            ),
            Err(RateCardV2Error::InvalidSpecRow)
        );
        assert!(
            serde_json::from_str::<PricingPayloadV2>(
                r#"{"standard":null,"scheduled":null,"unknown":1}"#
            )
            .is_err()
        );

        let maximum_rows = (1..=MAX_IMAGE_SPEC_ROWS)
            .map(|size| row(u32::try_from(size).unwrap()))
            .collect::<Vec<_>>();
        let band = |threshold| PriceBandV2 {
            min_basis_quantity: threshold,
            items: vec![PriceItemV2 {
                selector: usage(IMAGE_OUTPUT_FINAL),
                unit_price: UnitPriceV2::SpecTable {
                    pricing_quantity: 1,
                    dimensions,
                    rows: maximum_rows.clone(),
                    unmatched_spec_default_price: None,
                },
                charge_trigger: None,
            }],
        };
        assert_eq!(
            ValidatedPricingPayloadV2::try_new(
                BillingScene::ImageGeneration,
                PricingPayloadV2 {
                    standard: Some(PriceProfileV2 {
                        tier_basis: Some(TOKEN_INPUT_STANDARD),
                        base: band(0),
                        tiers: vec![band(1), band(2), band(3), band(4)],
                    }),
                    scheduled: None,
                }
            ),
            Err(RateCardV2Error::PayloadTooLarge)
        );
    }
}
