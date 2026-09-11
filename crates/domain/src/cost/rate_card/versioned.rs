use std::collections::BTreeSet;

use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::canonical::{CanonicalJsonCodec, ContentDigest};
use crate::enums::ModelKind;
use crate::payload::MAX_PRICING_PAYLOAD_BYTES;
use crate::usage::UsageMeter;

use super::{ChargeTrigger, CurrencyCode};

pub const PRICING_SCHEMA_VERSION: u32 = 1;
pub const PRICING_DIGEST_DOMAIN: &str = "rate_card.pricing";
pub const MAX_SCHEDULE_WINDOWS: usize = 64;
pub const MAX_PRICE_TIERS: usize = 32;
pub const MAX_ADJUSTMENT_FACTOR_PPM: i64 = 10_000_000;
const PRICING_PAYLOAD_DEPTH: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingPayloadV1 {
    pub standard: Option<PriceProfileV1>,
    pub scheduled: Option<ScheduledPricingV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledPricingV1 {
    pub default_profile: PriceProfileV1,
    pub alternate_profile: PriceProfileV1,
    pub timezone: String,
    pub windows: Vec<ScheduleWindowV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceProfileV1 {
    pub base: PriceBandV1,
    pub tiers: Vec<PriceBandV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceBandV1 {
    pub min_total_input_tokens: i64,
    pub items: Vec<PriceItemV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceItemV1 {
    pub meter: UsageMeter,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<ChargeTrigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleWindowV1 {
    pub day_selector: DaySelectorV1,
    pub start_minute: i16,
    pub end_minute: i16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum DaySelectorV1 {
    EveryDay,
    Weekdays,
    Weekends,
    ExplicitDays { weekdays: Vec<i16> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingPayloadV1 {
    payload: PricingPayloadV1,
    canonical: String,
    digest: ContentDigest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateCardRootV1 {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency_code: CurrencyCode,
    pub archived_at: Option<i64>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersionV1 {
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
pub struct RateCardAggregateV1 {
    pub root: RateCardRootV1,
    pub versions: Vec<RateCardVersionV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardVersionPlanV1 {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: RateCardVersionV1,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RateCardCancellationPlanV1 {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateCardDeleteReferencesV1 {
    pub current_model_binding_count: usize,
    pub cost_fact_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingAdjustmentV1 {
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

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RateCardV1Error {
    #[error("Rate Card pricing payload is invalid")]
    InvalidPricing,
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

impl ValidatedPricingPayloadV1 {
    pub fn try_new(
        model_kind: ModelKind,
        mut payload: PricingPayloadV1,
    ) -> Result<Self, RateCardV1Error> {
        canonicalize_pricing(&mut payload);
        validate_pricing(model_kind, &payload)?;
        let canonical = pricing_codec()?
            .encode(&payload)
            .map_err(|_| RateCardV1Error::InvalidPricing)?;
        let digest =
            ContentDigest::compute(PRICING_DIGEST_DOMAIN, PRICING_SCHEMA_VERSION, &canonical)
                .map_err(|_| RateCardV1Error::InvalidPricing)?;
        Ok(Self {
            payload,
            canonical: String::from_utf8(canonical.into_vec())
                .map_err(|_| RateCardV1Error::InvalidPricing)?,
            digest,
        })
    }

    pub fn decode(
        model_kind: ModelKind,
        canonical: &str,
        digest: ContentDigest,
    ) -> Result<Self, RateCardV1Error> {
        let codec = pricing_codec()?;
        let canonicalized = codec
            .canonicalize(canonical.as_bytes())
            .map_err(|_| RateCardV1Error::InvalidPricing)?;
        let mut payload: PricingPayloadV1 = codec
            .decode(canonical.as_bytes())
            .map_err(|_| RateCardV1Error::InvalidPricing)?;
        canonicalize_pricing(&mut payload);
        let expected = Self::try_new(model_kind, payload)?;
        if canonicalized.as_slice() != canonical.as_bytes()
            || expected.canonical != canonical
            || expected.digest != digest
        {
            return Err(RateCardV1Error::InvalidPricing);
        }
        Ok(expected)
    }

    pub fn payload(&self) -> &PricingPayloadV1 {
        &self.payload
    }

    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
}

impl RateCardAggregateV1 {
    pub fn validate(&self, now: i64) -> Result<(), RateCardV1Error> {
        validate_root(&self.root)?;
        if now < 0 {
            return Err(RateCardV1Error::InvalidTimeline);
        }
        let mut numbers = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut live_slots = BTreeSet::new();
        let mut future_count = 0;
        for version in &self.versions {
            if version.id <= 0
                || version.rate_card_id != self.root.id
                || version.version_no <= 0
                || version.effective_from < 0
                || version.created_at < 0
                || !numbers.insert(version.version_no)
                || !ids.insert(version.id)
                || version.cancelled_at.is_some() != version.cancellation_reason.is_some()
                || version.cancellation_reason.as_ref().is_some_and(|reason| {
                    reason.is_empty()
                        || reason.chars().count() > 500
                        || reason.chars().any(char::is_control)
                })
            {
                return Err(RateCardV1Error::InvalidTimeline);
            }
            if let Some(cancelled_at) = version.cancelled_at {
                if cancelled_at < version.created_at || cancelled_at >= version.effective_from {
                    return Err(RateCardV1Error::InvalidTimeline);
                }
            } else {
                if !live_slots.insert(version.effective_from) {
                    return Err(RateCardV1Error::InvalidTimeline);
                }
                if version.effective_from > now {
                    future_count += 1;
                }
            }
            validate_version_payload(self.root.model_kind, version)?;
        }
        if future_count > 1 {
            return Err(RateCardV1Error::FutureVersionExists);
        }
        Ok(())
    }

    pub fn plan_version(
        &self,
        expected_revision: i64,
        version_id: i64,
        effective_from: i64,
        pricing: ValidatedPricingPayloadV1,
        now: i64,
    ) -> Result<RateCardVersionPlanV1, RateCardV1Error> {
        self.validate(now)?;
        // A validated payload is deliberately opaque to callers, but it still
        // has to be re-bound to this card's immutable Model kind here.  This
        // prevents a payload validated for one kind from being persisted on a
        // different card through an otherwise well-typed call.
        ValidatedPricingPayloadV1::decode(
            self.root.model_kind,
            pricing.canonical(),
            pricing.digest(),
        )?;
        if self.root.revision != expected_revision {
            return Err(RateCardV1Error::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(RateCardV1Error::Archived);
        }
        if effective_from < now {
            return Err(RateCardV1Error::InvalidTimeline);
        }
        if effective_from > now
            && self
                .versions
                .iter()
                .any(|version| version.cancelled_at.is_none() && version.effective_from > now)
        {
            return Err(RateCardV1Error::FutureVersionExists);
        }
        let version_no = self
            .versions
            .iter()
            .map(|version| version.version_no)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(RateCardV1Error::Overflow)?;
        Ok(RateCardVersionPlanV1::Create {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardV1Error::Overflow)?,
            version: RateCardVersionV1 {
                id: version_id,
                rate_card_id: self.root.id,
                version_no,
                effective_from,
                pricing_schema_version: PRICING_SCHEMA_VERSION,
                pricing_payload: pricing.canonical().to_string(),
                payload_hash: pricing.digest(),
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
    ) -> Result<RateCardCancellationPlanV1, RateCardV1Error> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(RateCardV1Error::RevisionConflict);
        }
        let version = self
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or(RateCardV1Error::CancellationNotAllowed)?;
        let reason = reason.trim().to_string();
        if version.cancelled_at.is_some()
            || now < version.created_at
            || now >= version.effective_from
            || reason.is_empty()
            || reason.chars().count() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(RateCardV1Error::CancellationNotAllowed);
        }
        Ok(RateCardCancellationPlanV1::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(RateCardV1Error::Overflow)?,
            version_id,
            cancelled_at: now,
            reason,
        })
    }

    pub fn effective_version(&self, pricing_at: i64) -> Option<&RateCardVersionV1> {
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
        references: RateCardDeleteReferencesV1,
    ) -> Result<(), RateCardV1Error> {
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
            Err(RateCardV1Error::DeleteNotAllowed)
        } else {
            Ok(())
        }
    }
}

impl PricingAdjustmentV1 {
    pub fn validate(&self) -> Result<(), RateCardV1Error> {
        if self.id <= 0
            || self.model_id <= 0
            || self.name.trim().is_empty()
            || self.name.trim() != self.name
            || self.name.chars().count() > 120
            || self.name.chars().any(char::is_control)
            || self.description.as_ref().is_some_and(|description| {
                description.chars().count() > 1_000 || description.chars().any(char::is_control)
            })
            || !(0..=MAX_ADJUSTMENT_FACTOR_PPM).contains(&self.factor_ppm)
            || self.starts_at < 0
            || self.starts_at < self.created_at
            || self.ends_at <= self.starts_at
            || self.created_at < 0
            || self
                .stopped_at
                .is_some_and(|stopped| stopped < self.starts_at || stopped >= self.ends_at)
        {
            Err(RateCardV1Error::InvalidAdjustment)
        } else {
            Ok(())
        }
    }

    pub fn effective_end(&self) -> i64 {
        self.stopped_at.unwrap_or(self.ends_at)
    }

    pub fn plan_stop(&self, now: i64) -> Result<i64, RateCardV1Error> {
        self.validate()?;
        if self.stopped_at.is_some() || now < self.starts_at || now >= self.ends_at {
            Err(RateCardV1Error::InvalidAdjustment)
        } else {
            Ok(now)
        }
    }

    pub fn validate_physical_delete(&self, now: i64) -> Result<(), RateCardV1Error> {
        self.validate()?;
        if now < 0 || now >= self.starts_at {
            Err(RateCardV1Error::DeleteNotAllowed)
        } else {
            Ok(())
        }
    }
}

pub fn validate_pricing_adjustments(
    adjustments: &[PricingAdjustmentV1],
) -> Result<(), RateCardV1Error> {
    for adjustment in adjustments {
        adjustment.validate()?;
    }
    for (index, current) in adjustments.iter().enumerate() {
        if adjustments[..index].iter().any(|previous| {
            previous.model_id == current.model_id
                && current.starts_at < previous.effective_end()
                && previous.starts_at < current.effective_end()
        }) {
            return Err(RateCardV1Error::InvalidAdjustment);
        }
    }
    Ok(())
}

fn validate_root(root: &RateCardRootV1) -> Result<(), RateCardV1Error> {
    if root.id <= 0
        || root.name_key.is_empty()
        || root.name_key != root.name_key.trim().to_lowercase()
        || root.name.trim().is_empty()
        || root.name.chars().count() > 120
        || root.description.as_ref().is_some_and(|description| {
            description.chars().count() > 1_000 || description.chars().any(char::is_control)
        })
        || root.revision < 0
        || root.created_at < 0
        || root.updated_at < root.created_at
    {
        Err(RateCardV1Error::InvalidMetadata)
    } else {
        Ok(())
    }
}

fn validate_version_payload(
    model_kind: ModelKind,
    version: &RateCardVersionV1,
) -> Result<ValidatedPricingPayloadV1, RateCardV1Error> {
    if version.pricing_schema_version != PRICING_SCHEMA_VERSION {
        return Err(RateCardV1Error::InvalidPricing);
    }
    ValidatedPricingPayloadV1::decode(model_kind, &version.pricing_payload, version.payload_hash)
}

fn validate_pricing(
    model_kind: ModelKind,
    pricing: &PricingPayloadV1,
) -> Result<(), RateCardV1Error> {
    match (&pricing.standard, &pricing.scheduled) {
        (Some(profile), None) => validate_profile(model_kind, profile),
        (None, Some(scheduled)) => {
            validate_profile(model_kind, &scheduled.default_profile)?;
            validate_profile(model_kind, &scheduled.alternate_profile)?;
            if profile_shape(&scheduled.default_profile)
                != profile_shape(&scheduled.alternate_profile)
                || scheduled.timezone.parse::<Tz>().is_err()
                || scheduled.windows.is_empty()
                || scheduled.windows.len() > MAX_SCHEDULE_WINDOWS
            {
                return Err(RateCardV1Error::InvalidPricing);
            }
            validate_schedule(&scheduled.windows)
        }
        _ => Err(RateCardV1Error::InvalidPricing),
    }
}

fn validate_profile(
    model_kind: ModelKind,
    profile: &PriceProfileV1,
) -> Result<(), RateCardV1Error> {
    if profile.base.min_total_input_tokens != 0 || profile.tiers.len() > MAX_PRICE_TIERS {
        return Err(RateCardV1Error::InvalidPricing);
    }
    validate_band(model_kind, &profile.base)?;
    let base_shape = band_shape(&profile.base);
    let mut previous = 0;
    for tier in &profile.tiers {
        if tier.min_total_input_tokens <= previous || band_shape(tier) != base_shape {
            return Err(RateCardV1Error::InvalidPricing);
        }
        validate_band(model_kind, tier)?;
        previous = tier.min_total_input_tokens;
    }
    Ok(())
}

fn validate_band(model_kind: ModelKind, band: &PriceBandV1) -> Result<(), RateCardV1Error> {
    if band.items.is_empty() || band.items.len() > UsageMeter::ALL.len() {
        return Err(RateCardV1Error::InvalidPricing);
    }
    let mut meters = BTreeSet::new();
    for item in &band.items {
        if !meters.insert(item.meter)
            || !is_meter_applicable(model_kind, item.meter)
            || item.amount_picos < 0
            || item.pricing_quantity <= 0
            || (item.meter == UsageMeter::RequestCount) != item.charge_trigger.is_some()
        {
            return Err(RateCardV1Error::InvalidPricing);
        }
    }
    Ok(())
}

fn band_shape(band: &PriceBandV1) -> Vec<(UsageMeter, i64, Option<ChargeTrigger>)> {
    band.items
        .iter()
        .map(|item| (item.meter, item.pricing_quantity, item.charge_trigger))
        .collect()
}

fn profile_shape(
    profile: &PriceProfileV1,
) -> Vec<(i64, Vec<(UsageMeter, i64, Option<ChargeTrigger>)>)> {
    std::iter::once(&profile.base)
        .chain(&profile.tiers)
        .map(|band| (band.min_total_input_tokens, band_shape(band)))
        .collect()
}

fn selector_days(selector: &DaySelectorV1) -> Result<Vec<i16>, RateCardV1Error> {
    Ok(match selector {
        DaySelectorV1::EveryDay => (1..=7).collect(),
        DaySelectorV1::Weekdays => (1..=5).collect(),
        DaySelectorV1::Weekends => vec![6, 7],
        DaySelectorV1::ExplicitDays { weekdays } => {
            let days = weekdays.iter().copied().collect::<BTreeSet<_>>();
            if days.is_empty()
                || days.len() != weekdays.len()
                || days.iter().any(|day| !(1..=7).contains(day))
            {
                return Err(RateCardV1Error::InvalidPricing);
            }
            days.into_iter().collect()
        }
    })
}

fn validate_schedule(windows: &[ScheduleWindowV1]) -> Result<(), RateCardV1Error> {
    let mut expanded = Vec::<(i16, i16, i16)>::new();
    for window in windows {
        if window.start_minute < 0
            || window.end_minute > 1_440
            || window.start_minute >= window.end_minute
        {
            return Err(RateCardV1Error::InvalidPricing);
        }
        for day in selector_days(&window.day_selector)? {
            if expanded.iter().any(|(existing_day, start, end)| {
                *existing_day == day && window.start_minute < *end && *start < window.end_minute
            }) {
                return Err(RateCardV1Error::InvalidPricing);
            }
            expanded.push((day, window.start_minute, window.end_minute));
        }
    }
    Ok(())
}

fn canonicalize_pricing(payload: &mut PricingPayloadV1) {
    let normalize_profile = |profile: &mut PriceProfileV1| {
        profile.base.items.sort_by_key(|item| item.meter.index());
        profile
            .tiers
            .sort_by_key(|band| band.min_total_input_tokens);
        for tier in &mut profile.tiers {
            tier.items.sort_by_key(|item| item.meter.index());
        }
    };
    if let Some(profile) = &mut payload.standard {
        normalize_profile(profile);
    }
    if let Some(scheduled) = &mut payload.scheduled {
        normalize_profile(&mut scheduled.default_profile);
        normalize_profile(&mut scheduled.alternate_profile);
        for window in &mut scheduled.windows {
            if let DaySelectorV1::ExplicitDays { weekdays } = &mut window.day_selector {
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

fn pricing_codec() -> Result<CanonicalJsonCodec, RateCardV1Error> {
    CanonicalJsonCodec::try_new(MAX_PRICING_PAYLOAD_BYTES, PRICING_PAYLOAD_DEPTH)
        .map_err(|_| RateCardV1Error::InvalidPricing)
}

fn is_meter_applicable(model_kind: ModelKind, meter: UsageMeter) -> bool {
    match model_kind {
        ModelKind::Chat => true,
        ModelKind::Embedding | ModelKind::Rerank => matches!(
            meter,
            UsageMeter::TokenUncachedInput | UsageMeter::RequestCount
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(meter: UsageMeter, amount_picos: i64) -> PriceItemV1 {
        PriceItemV1 {
            meter,
            amount_picos,
            pricing_quantity: 1_000_000,
            charge_trigger: (meter == UsageMeter::RequestCount)
                .then_some(ChargeTrigger::UpstreamSuccess),
        }
    }

    fn profile(amount: i64) -> PriceProfileV1 {
        PriceProfileV1 {
            base: PriceBandV1 {
                min_total_input_tokens: 0,
                items: vec![
                    item(UsageMeter::RequestCount, amount),
                    item(UsageMeter::TokenUncachedInput, amount),
                ],
            },
            tiers: Vec::new(),
        }
    }

    fn pricing() -> ValidatedPricingPayloadV1 {
        ValidatedPricingPayloadV1::try_new(
            ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(profile(100)),
                scheduled: None,
            },
        )
        .unwrap()
    }

    fn root() -> RateCardRootV1 {
        RateCardRootV1 {
            id: 1,
            name_key: "standard".into(),
            name: "Standard".into(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn standard_payload_is_canonical_and_hash_bound() {
        let payload = pricing();
        assert_eq!(
            payload.payload().standard.as_ref().unwrap().base.items[0].meter,
            UsageMeter::TokenUncachedInput
        );
        assert!(
            ValidatedPricingPayloadV1::decode(
                ModelKind::Chat,
                payload.canonical(),
                payload.digest()
            )
            .is_ok()
        );
        assert_eq!(
            ValidatedPricingPayloadV1::decode(
                ModelKind::Chat,
                payload.canonical(),
                ContentDigest::try_from_slice(&[0; 32]).unwrap()
            ),
            Err(RateCardV1Error::InvalidPricing)
        );
    }

    #[test]
    fn explicit_zero_price_is_valid_while_an_empty_profile_is_not() {
        let zero_price = PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![item(UsageMeter::TokenUncachedInput, 0)],
                },
                tiers: Vec::new(),
            }),
            scheduled: None,
        };
        let validated =
            ValidatedPricingPayloadV1::try_new(ModelKind::Chat, zero_price.clone()).unwrap();
        assert_eq!(
            validated.payload().standard.as_ref().unwrap().base.items[0].amount_picos,
            0
        );

        let mut empty = zero_price;
        empty.standard.as_mut().unwrap().base.items.clear();
        assert_eq!(
            ValidatedPricingPayloadV1::try_new(ModelKind::Chat, empty),
            Err(RateCardV1Error::InvalidPricing)
        );
    }

    #[test]
    fn scheduled_pricing_has_two_same_shape_profiles_and_nonoverlapping_windows() {
        let valid = PricingPayloadV1 {
            standard: None,
            scheduled: Some(ScheduledPricingV1 {
                default_profile: profile(100),
                alternate_profile: profile(50),
                timezone: "Asia/Shanghai".into(),
                windows: vec![ScheduleWindowV1 {
                    day_selector: DaySelectorV1::Weekdays,
                    start_minute: 60,
                    end_minute: 120,
                }],
            }),
        };
        assert!(ValidatedPricingPayloadV1::try_new(ModelKind::Chat, valid.clone()).is_ok());
        let mut overlap = valid;
        overlap
            .scheduled
            .as_mut()
            .unwrap()
            .windows
            .push(ScheduleWindowV1 {
                day_selector: DaySelectorV1::ExplicitDays { weekdays: vec![1] },
                start_minute: 90,
                end_minute: 180,
            });
        assert_eq!(
            ValidatedPricingPayloadV1::try_new(ModelKind::Chat, overlap),
            Err(RateCardV1Error::InvalidPricing)
        );

        let cross_midnight = PricingPayloadV1 {
            standard: None,
            scheduled: Some(ScheduledPricingV1 {
                default_profile: profile(100),
                alternate_profile: profile(50),
                timezone: "Asia/Shanghai".into(),
                windows: vec![ScheduleWindowV1 {
                    day_selector: DaySelectorV1::Weekdays,
                    start_minute: 1_380,
                    end_minute: 60,
                }],
            }),
        };
        assert_eq!(
            ValidatedPricingPayloadV1::try_new(ModelKind::Chat, cross_midnight),
            Err(RateCardV1Error::InvalidPricing)
        );

        let split_midnight = PricingPayloadV1 {
            standard: None,
            scheduled: Some(ScheduledPricingV1 {
                default_profile: profile(100),
                alternate_profile: profile(50),
                timezone: "Asia/Shanghai".into(),
                windows: vec![
                    ScheduleWindowV1 {
                        day_selector: DaySelectorV1::ExplicitDays { weekdays: vec![1] },
                        start_minute: 1_380,
                        end_minute: 1_440,
                    },
                    ScheduleWindowV1 {
                        day_selector: DaySelectorV1::ExplicitDays { weekdays: vec![2] },
                        start_minute: 0,
                        end_minute: 60,
                    },
                ],
            }),
        };
        assert!(ValidatedPricingPayloadV1::try_new(ModelKind::Chat, split_midnight).is_ok());
    }

    #[test]
    fn timeline_allows_only_one_future_and_cancels_before_effective_time() {
        let aggregate = RateCardAggregateV1 {
            root: root(),
            versions: Vec::new(),
        };
        let RateCardVersionPlanV1::Create {
            version,
            new_revision,
            ..
        } = aggregate.plan_version(0, 10, 200, pricing(), 100).unwrap();
        assert_eq!(new_revision, 1);
        let aggregate = RateCardAggregateV1 {
            root: RateCardRootV1 {
                revision: 1,
                ..root()
            },
            versions: vec![version],
        };
        assert_eq!(
            aggregate.plan_version(1, 11, 300, pricing(), 100),
            Err(RateCardV1Error::FutureVersionExists)
        );
        let RateCardCancellationPlanV1::Cancel { reason, .. } = aggregate
            .plan_cancel(1, 10, 150, " reschedule ".into())
            .unwrap();
        assert_eq!(reason, "reschedule");
        assert_eq!(
            aggregate.plan_cancel(1, 10, 200, "late".into()),
            Err(RateCardV1Error::CancellationNotAllowed)
        );
    }

    #[test]
    fn delete_requires_never_effective_cancelled_future_and_no_references() {
        let aggregate = RateCardAggregateV1 {
            root: root(),
            versions: Vec::new(),
        };
        assert!(
            aggregate
                .validate_physical_delete(
                    100,
                    RateCardDeleteReferencesV1 {
                        current_model_binding_count: 0,
                        cost_fact_count: 0
                    }
                )
                .is_ok()
        );
        let RateCardVersionPlanV1::Create { mut version, .. } =
            aggregate.plan_version(0, 10, 200, pricing(), 100).unwrap();
        version.cancelled_at = Some(150);
        version.cancellation_reason = Some("cancelled".into());
        let aggregate = RateCardAggregateV1 {
            root: root(),
            versions: vec![version],
        };
        assert!(
            aggregate
                .validate_physical_delete(
                    160,
                    RateCardDeleteReferencesV1 {
                        current_model_binding_count: 0,
                        cost_fact_count: 0
                    }
                )
                .is_ok()
        );
    }

    #[test]
    fn adjustments_are_model_only_finite_uniform_and_nonoverlapping() {
        let adjustment = PricingAdjustmentV1 {
            id: 1,
            model_id: 7,
            name: "Half price".into(),
            description: None,
            factor_ppm: 500_000,
            starts_at: 100,
            ends_at: 200,
            stopped_at: None,
            created_at: 50,
        };
        assert_eq!(adjustment.plan_stop(150).unwrap(), 150);
        assert_eq!(
            validate_pricing_adjustments(&[
                adjustment.clone(),
                PricingAdjustmentV1 {
                    id: 2,
                    starts_at: 199,
                    ends_at: 300,
                    ..adjustment.clone()
                }
            ]),
            Err(RateCardV1Error::InvalidAdjustment)
        );
        assert!(
            validate_pricing_adjustments(&[
                adjustment.clone(),
                PricingAdjustmentV1 {
                    id: 2,
                    starts_at: 200,
                    ends_at: 300,
                    ..adjustment
                }
            ])
            .is_ok()
        );
    }

    #[test]
    fn payload_kind_is_revalidated_when_a_version_is_planned() {
        let chat_pricing = ValidatedPricingPayloadV1::try_new(
            ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: vec![item(UsageMeter::TokenOutput, 100)],
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let aggregate = RateCardAggregateV1 {
            root: RateCardRootV1 {
                model_kind: ModelKind::Embedding,
                ..root()
            },
            versions: Vec::new(),
        };
        assert_eq!(
            aggregate.plan_version(0, 10, 100, chat_pricing, 100),
            Err(RateCardV1Error::InvalidPricing)
        );
    }

    #[test]
    fn adjustment_delete_is_allowed_only_before_activity_starts() {
        let adjustment = PricingAdjustmentV1 {
            id: 1,
            model_id: 7,
            name: "Launch price".into(),
            description: None,
            factor_ppm: 800_000,
            starts_at: 100,
            ends_at: 200,
            stopped_at: None,
            created_at: 50,
        };
        assert!(adjustment.validate_physical_delete(99).is_ok());
        assert_eq!(
            adjustment.validate_physical_delete(100),
            Err(RateCardV1Error::DeleteNotAllowed)
        );
    }
}
