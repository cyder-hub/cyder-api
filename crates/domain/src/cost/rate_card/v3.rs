//! Rate Card V3 prices reference a reusable schedule root.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    model::BillingScene,
};

use super::v2::{
    MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD, PriceProfileV2, PricingPayloadV2, RateCardRootV2,
    RateCardV2Error, RateCardVersionV2, UnitPriceV2, ValidatedPricingPayloadV2,
    normalize_standard_profile, price_profiles_have_same_shape,
};

pub const PRICING_V3_SCHEMA_VERSION: u32 = 3;
pub const PRICING_V3_DIGEST_DOMAIN: &str = "rate_card.pricing.v3";
pub const MAX_PRICING_V3_PAYLOAD_BYTES: usize = 3 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledPricingV3 {
    pub default_profile: PriceProfileV2,
    pub alternate_profile: PriceProfileV2,
    pub schedule_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingPayloadV3 {
    pub standard: Option<PriceProfileV2>,
    pub scheduled: Option<ScheduledPricingV3>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingPayloadV3 {
    scene: BillingScene,
    payload: PricingPayloadV3,
    canonical: String,
    digest: ContentDigest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelectedPriceProfileV3 {
    Standard,
    PeriodicDefault,
    PeriodicAlternate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RateCardV3Error {
    #[error("V3 pricing payload is invalid")]
    InvalidPricing,
    #[error("V3 scheduled prices require matching price shapes and a schedule root")]
    InvalidSchedule,
    #[error("V3 pricing payload is too large")]
    PayloadTooLarge,
    #[error("a schedule match is required for V3 scheduled pricing")]
    MissingScheduleSelection,
    #[error("schedule selection does not match the Rate Card reference")]
    ScheduleMismatch,
    #[error("Rate Card metadata is invalid")]
    InvalidMetadata,
    #[error("Rate Card timeline is invalid")]
    InvalidTimeline,
    #[error("Rate Card revision changed")]
    RevisionConflict,
    #[error("Rate Card already has a future version")]
    FutureVersionExists,
    #[error("Rate Card is archived")]
    Archived,
    #[error("Rate Card version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("Rate Card value overflowed")]
    Overflow,
}

impl From<RateCardV2Error> for RateCardV3Error {
    fn from(_: RateCardV2Error) -> Self {
        Self::InvalidPricing
    }
}

fn spec_row_count(profile: &PriceProfileV2) -> usize {
    std::iter::once(&profile.base)
        .chain(&profile.tiers)
        .flat_map(|band| &band.items)
        .map(|item| match &item.unit_price {
            UnitPriceV2::SpecTable { rows, .. } => rows.len(),
            UnitPriceV2::Flat { .. } => 0,
        })
        .sum()
}

impl ValidatedPricingPayloadV3 {
    pub fn try_new(
        scene: BillingScene,
        mut payload: PricingPayloadV3,
    ) -> Result<Self, RateCardV3Error> {
        match (&mut payload.standard, &mut payload.scheduled) {
            (Some(profile), None) => {
                *profile = normalize_standard_profile(scene, profile.clone())?;
            }
            (None, Some(scheduled)) => {
                if scheduled.schedule_id <= 0 {
                    return Err(RateCardV3Error::InvalidSchedule);
                }
                scheduled.default_profile =
                    normalize_standard_profile(scene, scheduled.default_profile.clone())?;
                scheduled.alternate_profile =
                    normalize_standard_profile(scene, scheduled.alternate_profile.clone())?;
                if !price_profiles_have_same_shape(
                    &scheduled.default_profile,
                    &scheduled.alternate_profile,
                ) {
                    return Err(RateCardV3Error::InvalidSchedule);
                }
                if spec_row_count(&scheduled.default_profile)
                    + spec_row_count(&scheduled.alternate_profile)
                    > MAX_IMAGE_SPEC_ROWS_PER_PAYLOAD
                {
                    return Err(RateCardV3Error::PayloadTooLarge);
                }
            }
            _ => return Err(RateCardV3Error::InvalidPricing),
        }
        let bytes =
            CanonicalJsonCodec::try_new(MAX_PRICING_V3_PAYLOAD_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| RateCardV3Error::PayloadTooLarge)?
                .encode(&payload)
                .map_err(|error| match error {
                    CanonicalJsonError::OutputTooLarge => RateCardV3Error::PayloadTooLarge,
                    _ => RateCardV3Error::InvalidPricing,
                })?;
        let digest =
            ContentDigest::compute(PRICING_V3_DIGEST_DOMAIN, PRICING_V3_SCHEMA_VERSION, &bytes)
                .map_err(|_| RateCardV3Error::InvalidPricing)?;
        let canonical =
            String::from_utf8(bytes.into_vec()).map_err(|_| RateCardV3Error::InvalidPricing)?;
        Ok(Self {
            scene,
            payload,
            canonical,
            digest,
        })
    }

    pub fn decode(
        scene: BillingScene,
        canonical: &str,
        digest: ContentDigest,
    ) -> Result<Self, RateCardV3Error> {
        let codec =
            CanonicalJsonCodec::try_new(MAX_PRICING_V3_PAYLOAD_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| RateCardV3Error::PayloadTooLarge)?;
        let payload = codec
            .decode::<PricingPayloadV3>(canonical.as_bytes())
            .map_err(|_| RateCardV3Error::InvalidPricing)?;
        let expected = Self::try_new(scene, payload)?;
        if expected.canonical != canonical || expected.digest != digest {
            return Err(RateCardV3Error::InvalidPricing);
        }
        Ok(expected)
    }

    pub const fn scene(&self) -> BillingScene {
        self.scene
    }
    pub fn payload(&self) -> &PricingPayloadV3 {
        &self.payload
    }
    pub fn canonical(&self) -> &str {
        &self.canonical
    }
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
    pub fn schedule_id(&self) -> Option<i64> {
        self.payload
            .scheduled
            .as_ref()
            .map(|scheduled| scheduled.schedule_id)
    }

    pub fn selected_profile(
        &self,
        schedule_match: Option<bool>,
    ) -> Result<(SelectedPriceProfileV3, &PriceProfileV2), RateCardV3Error> {
        if let Some(profile) = &self.payload.standard {
            if schedule_match.is_some() {
                return Err(RateCardV3Error::ScheduleMismatch);
            }
            return Ok((SelectedPriceProfileV3::Standard, profile));
        }
        let scheduled = self
            .payload
            .scheduled
            .as_ref()
            .ok_or(RateCardV3Error::InvalidPricing)?;
        match schedule_match {
            Some(true) => Ok((
                SelectedPriceProfileV3::PeriodicAlternate,
                &scheduled.alternate_profile,
            )),
            Some(false) => Ok((
                SelectedPriceProfileV3::PeriodicDefault,
                &scheduled.default_profile,
            )),
            None => Err(RateCardV3Error::MissingScheduleSelection),
        }
    }

    pub fn selected_v2_standard_pricing(
        &self,
        schedule_match: Option<bool>,
    ) -> Result<ValidatedPricingPayloadV2, RateCardV3Error> {
        let (_, profile) = self.selected_profile(schedule_match)?;
        ValidatedPricingPayloadV2::try_new(
            self.scene,
            PricingPayloadV2 {
                standard: Some(profile.clone()),
                scheduled: None,
            },
        )
        .map_err(Into::into)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersionV3 {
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
pub enum RateCardVersionAny {
    V2(RateCardVersionV2),
    V3(RateCardVersionV3),
}

impl RateCardVersionAny {
    /// Validate one immutable version without loading unrelated history.
    pub fn validate(&self, root: &RateCardRootV2) -> Result<(), RateCardV3Error> {
        validate_root(root)?;
        if self.id() <= 0
            || self.rate_card_id() != root.id
            || self.version_no() <= 0
            || self.effective_from() < 0
            || self.created_at() < 0
            || self.cancelled_at().is_some() != self.cancellation_reason().is_some()
            || self.cancellation_reason().is_some_and(|reason| {
                reason.is_empty() || reason.len() > 500 || reason.chars().any(char::is_control)
            })
        {
            return Err(RateCardV3Error::InvalidTimeline);
        }
        if let Some(cancelled_at) = self.cancelled_at() {
            if cancelled_at < self.created_at() || cancelled_at >= self.effective_from() {
                return Err(RateCardV3Error::InvalidTimeline);
            }
        }
        match self {
            RateCardVersionAny::V2(value) => {
                if value.pricing_schema_version != super::v2::PRICING_V2_SCHEMA_VERSION {
                    return Err(RateCardV3Error::InvalidPricing);
                }
                ValidatedPricingPayloadV2::decode(
                    root.scene,
                    &value.pricing_payload,
                    value.payload_hash,
                )?;
            }
            RateCardVersionAny::V3(value) => {
                if value.pricing_schema_version != PRICING_V3_SCHEMA_VERSION {
                    return Err(RateCardV3Error::InvalidPricing);
                }
                ValidatedPricingPayloadV3::decode(
                    root.scene,
                    &value.pricing_payload,
                    value.payload_hash,
                )?;
            }
        }
        Ok(())
    }

    pub const fn id(&self) -> i64 {
        match self {
            Self::V2(value) => value.id,
            Self::V3(value) => value.id,
        }
    }
    pub const fn rate_card_id(&self) -> i64 {
        match self {
            Self::V2(value) => value.rate_card_id,
            Self::V3(value) => value.rate_card_id,
        }
    }
    pub const fn version_no(&self) -> i64 {
        match self {
            Self::V2(value) => value.version_no,
            Self::V3(value) => value.version_no,
        }
    }
    pub const fn effective_from(&self) -> i64 {
        match self {
            Self::V2(value) => value.effective_from,
            Self::V3(value) => value.effective_from,
        }
    }
    pub const fn created_at(&self) -> i64 {
        match self {
            Self::V2(value) => value.created_at,
            Self::V3(value) => value.created_at,
        }
    }
    pub const fn cancelled_at(&self) -> Option<i64> {
        match self {
            Self::V2(value) => value.cancelled_at,
            Self::V3(value) => value.cancelled_at,
        }
    }
    pub fn cancellation_reason(&self) -> Option<&str> {
        match self {
            Self::V2(value) => value.cancellation_reason.as_deref(),
            Self::V3(value) => value.cancellation_reason.as_deref(),
        }
    }
    pub const fn payload_hash(&self) -> ContentDigest {
        match self {
            Self::V2(value) => value.payload_hash,
            Self::V3(value) => value.payload_hash,
        }
    }
}

/// The effective version rule is shared by executable mixed timelines and
/// read-only legacy inspections built from one database snapshot.
pub trait RateCardTimelineEntry {
    fn timeline_id(&self) -> i64;
    fn timeline_effective_from(&self) -> i64;
    fn timeline_cancelled_at(&self) -> Option<i64>;
}

impl RateCardTimelineEntry for RateCardVersionAny {
    fn timeline_id(&self) -> i64 {
        self.id()
    }
    fn timeline_effective_from(&self) -> i64 {
        self.effective_from()
    }
    fn timeline_cancelled_at(&self) -> Option<i64> {
        self.cancelled_at()
    }
}

pub fn effective_timeline_entry<T: RateCardTimelineEntry>(
    versions: &[T],
    pricing_at: i64,
) -> Option<&T> {
    if pricing_at < 0 {
        return None;
    }
    versions
        .iter()
        .filter(|version| {
            version.timeline_cancelled_at().is_none()
                && version.timeline_effective_from() <= pricing_at
        })
        .max_by_key(|version| (version.timeline_effective_from(), version.timeline_id()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardAggregateMixed {
    pub root: RateCardRootV2,
    pub current_version_id: i64,
    pub versions: Vec<RateCardVersionAny>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardVersionPlanV3 {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: RateCardVersionV3,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardCancellationPlanMixed {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}

fn validate_root(root: &RateCardRootV2) -> Result<(), RateCardV3Error> {
    if root.id <= 0
        || root.name_key.is_empty()
        || root.name_key != root.name_key.trim().to_lowercase()
        || root.name.trim().is_empty()
        || root.name.len() > 120
        || root.name.chars().any(char::is_control)
        || root.description.as_ref().is_some_and(|description| {
            description.len() > 1000 || description.chars().any(char::is_control)
        })
        || root.revision < 0
        || root.created_at < 0
        || root.updated_at < root.created_at
    {
        return Err(RateCardV3Error::InvalidMetadata);
    }
    Ok(())
}

impl RateCardAggregateMixed {
    pub fn validate(&self, now: i64) -> Result<(), RateCardV3Error> {
        if now < 0 {
            return Err(RateCardV3Error::InvalidMetadata);
        }
        validate_root(&self.root)?;
        let root = &self.root;
        let mut ids = BTreeSet::new();
        let mut version_nos = BTreeSet::new();
        let mut live_effective = BTreeSet::new();
        let mut future_count = 0;
        for version in &self.versions {
            version.validate(root)?;
            if !ids.insert(version.id()) || !version_nos.insert(version.version_no()) {
                return Err(RateCardV3Error::InvalidTimeline);
            }
            if version.cancelled_at().is_none() {
                if !live_effective.insert(version.effective_from()) {
                    return Err(RateCardV3Error::InvalidTimeline);
                }
                future_count += usize::from(version.effective_from() > now);
            }
        }
        if future_count > 1 {
            return Err(RateCardV3Error::FutureVersionExists);
        }
        if self
            .versions
            .iter()
            .max_by_key(|version| version.version_no())
            .map(|version| version.id())
            != Some(self.current_version_id)
        {
            return Err(RateCardV3Error::InvalidTimeline);
        }
        Ok(())
    }

    pub fn effective_version(&self, pricing_at: i64) -> Option<&RateCardVersionAny> {
        effective_timeline_entry(&self.versions, pricing_at)
    }

    pub fn plan_v3_version(
        &self,
        expected_revision: i64,
        version_id: i64,
        effective_from: i64,
        pricing: ValidatedPricingPayloadV3,
        now: i64,
    ) -> Result<RateCardVersionPlanV3, RateCardV3Error> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardV3Error::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(RateCardV3Error::Archived);
        }
        if pricing.scene() != self.root.scene
            || version_id <= 0
            || self
                .versions
                .iter()
                .any(|version| version.id() == version_id)
            || effective_from < now
        {
            return Err(RateCardV3Error::InvalidTimeline);
        }
        if effective_from > now
            && self
                .versions
                .iter()
                .any(|version| version.cancelled_at().is_none() && version.effective_from() > now)
        {
            return Err(RateCardV3Error::FutureVersionExists);
        }
        if self.versions.iter().any(|version| {
            version.cancelled_at().is_none() && version.effective_from() == effective_from
        }) {
            return Err(RateCardV3Error::InvalidTimeline);
        }
        let version_no = self
            .versions
            .iter()
            .map(|version| version.version_no())
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(RateCardV3Error::Overflow)?;
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(RateCardV3Error::Overflow)?;
        Ok(RateCardVersionPlanV3::Create {
            expected_revision,
            new_revision,
            version: RateCardVersionV3 {
                id: version_id,
                rate_card_id: self.root.id,
                version_no,
                effective_from,
                pricing_schema_version: PRICING_V3_SCHEMA_VERSION,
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
    ) -> Result<RateCardCancellationPlanMixed, RateCardV3Error> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardV3Error::RevisionConflict);
        }
        let version = self
            .versions
            .iter()
            .find(|version| version.id() == version_id)
            .ok_or(RateCardV3Error::CancellationNotAllowed)?;
        let reason = reason.trim().to_owned();
        if version.cancelled_at().is_some()
            || now < version.created_at()
            || now >= version.effective_from()
            || reason.is_empty()
            || reason.len() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(RateCardV3Error::CancellationNotAllowed);
        }
        Ok(RateCardCancellationPlanMixed::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardV3Error::Overflow)?,
            version_id,
            cancelled_at: now,
            reason,
        })
    }
}

#[cfg(test)]
mod tests;
