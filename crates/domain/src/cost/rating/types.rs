use chrono::{DateTime, Datelike, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    enums::{BillingMode, CostNonBillableReason, ModelKind},
    usage::{UsageEvidenceSource, UsageMeter},
};

use crate::channel::FrozenChannelApiIdentity;

use super::RatingFingerprint;
use crate::cost::rate_card::{
    ChargeTrigger, CurrencyCode, DaySelectorV1, PriceProfileV1, PricingAdjustmentV1,
    PricingPayloadV1, ValidatedPricingPayloadV1,
};

pub const COST_FACT_SCHEMA_VERSION: u16 = 3;
pub const RATING_CONTEXT_SCHEMA_VERSION: u16 = 2;
pub const RATING_ENGINE_VERSION: u16 = 3;
pub(super) const MAX_RATING_ISSUE_MESSAGE_CHARS: usize = 512;

pub use super::common::RatingStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatingRequestOutcome {
    Succeeded,
    Failed,
    Cancelled,
    Indeterminate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatingIssueCode {
    MissingBinding,
    MissingEffectiveVersion,
    MissingUsage,
    MissingPrice,
    TierBasisUnavailable,
    Overflow,
    ContextResolutionFailed,
    InternalRatingFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatingContextState {
    Resolved,
    MissingBinding,
    MissingEffectiveVersion,
    ResolutionFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelectedPriceProfile {
    Standard,
    PeriodicAlternate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardBindingSnapshot {
    model_id: i64,
    revision: i64,
    rate_card_id: i64,
}

impl RateCardBindingSnapshot {
    pub fn try_new(
        model_id: i64,
        revision: i64,
        rate_card_id: i64,
    ) -> Result<Self, CostFactValidationError> {
        validate_positive_id(model_id, "model_id")?;
        validate_positive_id(rate_card_id, "rate_card_id")?;
        if revision < 0 {
            return Err(CostFactValidationError::InvalidRevision("binding_revision"));
        }
        Ok(Self {
            model_id,
            revision,
            rate_card_id,
        })
    }

    pub const fn model_id(self) -> i64 {
        self.model_id
    }

    pub const fn revision(self) -> i64 {
        self.revision
    }

    pub const fn rate_card_id(self) -> i64 {
        self.rate_card_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardVersionSnapshot {
    rate_card_id: i64,
    version_id: i64,
    version_number: i64,
    model_kind: ModelKind,
    currency: CurrencyCode,
    effective_from: i64,
    pricing: PricingPayloadV1,
}

impl RateCardVersionSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        rate_card_id: i64,
        version_id: i64,
        version_number: i64,
        model_kind: ModelKind,
        currency: CurrencyCode,
        effective_from: i64,
        pricing: ValidatedPricingPayloadV1,
    ) -> Result<Self, CostFactValidationError> {
        validate_positive_id(rate_card_id, "rate_card_id")?;
        validate_positive_id(version_id, "version_id")?;
        validate_positive_id(version_number, "version_number")?;
        validate_timestamp(effective_from)?;
        let pricing = ValidatedPricingPayloadV1::try_new(model_kind, pricing.payload().clone())
            .map_err(|_| CostFactValidationError::InvalidRateCardSnapshot)?
            .payload()
            .clone();
        Ok(Self {
            rate_card_id,
            version_id,
            version_number,
            model_kind,
            currency,
            effective_from,
            pricing,
        })
    }

    pub const fn rate_card_id(&self) -> i64 {
        self.rate_card_id
    }

    pub const fn version_id(&self) -> i64 {
        self.version_id
    }

    pub const fn version_number(&self) -> i64 {
        self.version_number
    }

    pub const fn model_kind(&self) -> ModelKind {
        self.model_kind
    }

    pub fn currency(&self) -> &CurrencyCode {
        &self.currency
    }

    pub const fn effective_from(&self) -> i64 {
        self.effective_from
    }

    pub fn pricing(&self) -> &PricingPayloadV1 {
        &self.pricing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PricingAdjustmentSnapshot {
    id: i64,
    model_id: i64,
    factor_ppm: i64,
    starts_at: i64,
    effective_end: i64,
}

impl PricingAdjustmentSnapshot {
    pub fn try_new(
        value: &PricingAdjustmentV1,
        model_id: i64,
        pricing_at: i64,
    ) -> Result<Self, CostFactValidationError> {
        value
            .validate()
            .map_err(|_| CostFactValidationError::InvalidAdjustmentSnapshot)?;
        if value.model_id != model_id
            || pricing_at < value.starts_at
            || pricing_at >= value.effective_end()
        {
            return Err(CostFactValidationError::InvalidAdjustmentSnapshot);
        }
        Ok(Self {
            id: value.id,
            model_id,
            factor_ppm: value.factor_ppm,
            starts_at: value.starts_at,
            effective_end: value.effective_end(),
        })
    }

    pub const fn id(self) -> i64 {
        self.id
    }

    pub const fn factor_ppm(self) -> i64 {
        self.factor_ppm
    }

    pub const fn model_id(self) -> i64 {
        self.model_id
    }

    pub const fn starts_at(self) -> i64 {
        self.starts_at
    }

    pub const fn effective_end(self) -> i64 {
        self.effective_end
    }

    pub fn try_restore(
        id: i64,
        model_id: i64,
        factor_ppm: i64,
        starts_at: i64,
        effective_end: i64,
        pricing_at: i64,
    ) -> Result<Self, CostFactValidationError> {
        validate_positive_id(id, "pricing_adjustment_id")?;
        validate_positive_id(model_id, "model_id")?;
        validate_timestamp(starts_at)?;
        validate_timestamp(effective_end)?;
        validate_timestamp(pricing_at)?;
        if !(0..=10_000_000).contains(&factor_ppm)
            || starts_at >= effective_end
            || pricing_at < starts_at
            || pricing_at >= effective_end
        {
            return Err(CostFactValidationError::InvalidAdjustmentSnapshot);
        }
        Ok(Self {
            id,
            model_id,
            factor_ppm,
            starts_at,
            effective_end,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RatingContextSnapshot {
    schema_version: u16,
    pricing_at: i64,
    channel_api: FrozenChannelApiIdentity,
    binding: Option<RateCardBindingSnapshot>,
    version: Option<RateCardVersionSnapshot>,
    adjustment: Option<PricingAdjustmentSnapshot>,
    selected_profile: Option<SelectedPriceProfile>,
    state: RatingContextState,
}

impl RatingContextSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        pricing_at: i64,
        channel_api: FrozenChannelApiIdentity,
        binding: Option<RateCardBindingSnapshot>,
        version: Option<RateCardVersionSnapshot>,
        adjustment: Option<PricingAdjustmentSnapshot>,
        state: RatingContextState,
    ) -> Result<Self, CostFactValidationError> {
        validate_timestamp(pricing_at)?;
        let model_id = channel_api.model_id();
        if binding.is_some_and(|binding| binding.model_id() != model_id)
            || version.as_ref().is_some_and(|version| {
                crate::model::validate_model_operation(
                    version.model_kind(),
                    channel_api.request_contract().operation(),
                )
                .is_err()
            })
        {
            return Err(CostFactValidationError::InvalidContextSnapshot);
        }

        match state {
            RatingContextState::Resolved => {
                let (Some(binding), Some(version)) = (&binding, &version) else {
                    return Err(CostFactValidationError::InvalidContextState);
                };
                if binding.model_id != model_id
                    || binding.rate_card_id != version.rate_card_id
                    || version.effective_from > pricing_at
                {
                    return Err(CostFactValidationError::InvalidContextSnapshot);
                }
            }
            RatingContextState::MissingBinding => {
                if binding.is_some() || version.is_some() || adjustment.is_some() {
                    return Err(CostFactValidationError::InvalidContextState);
                }
            }
            RatingContextState::MissingEffectiveVersion => {
                if binding.is_none() || version.is_some() || adjustment.is_some() {
                    return Err(CostFactValidationError::InvalidContextState);
                }
            }
            RatingContextState::ResolutionFailed => {
                if version.is_some() || adjustment.is_some() {
                    return Err(CostFactValidationError::InvalidContextState);
                }
            }
        }
        if adjustment.is_some_and(|adjustment| {
            state != RatingContextState::Resolved || adjustment.model_id != model_id
        }) {
            return Err(CostFactValidationError::InvalidAdjustmentSnapshot);
        }
        let selected_profile = version
            .as_ref()
            .map(|version| select_price_profile(version.pricing(), pricing_at))
            .transpose()?;
        Ok(Self {
            schema_version: RATING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            channel_api,
            binding,
            version,
            adjustment,
            selected_profile,
            state,
        })
    }

    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }

    pub const fn provider_id(&self) -> i64 {
        self.channel_api.provider_id()
    }

    pub const fn model_id(&self) -> i64 {
        self.channel_api.model_id()
    }

    pub const fn channel_api(&self) -> FrozenChannelApiIdentity {
        self.channel_api
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn binding(&self) -> Option<RateCardBindingSnapshot> {
        self.binding
    }

    pub fn version(&self) -> Option<&RateCardVersionSnapshot> {
        self.version.as_ref()
    }

    pub const fn adjustment(&self) -> Option<PricingAdjustmentSnapshot> {
        self.adjustment
    }

    pub const fn selected_profile(&self) -> Option<SelectedPriceProfile> {
        self.selected_profile
    }

    pub fn price_profile(&self) -> Option<&PriceProfileV1> {
        let version = self.version.as_ref()?;
        match (version.pricing(), self.selected_profile?) {
            (
                PricingPayloadV1 {
                    standard: Some(profile),
                    scheduled: None,
                },
                SelectedPriceProfile::Standard,
            ) => Some(profile),
            (
                PricingPayloadV1 {
                    standard: None,
                    scheduled: Some(scheduled),
                },
                SelectedPriceProfile::Standard,
            ) => Some(&scheduled.default_profile),
            (
                PricingPayloadV1 {
                    standard: None,
                    scheduled: Some(scheduled),
                },
                SelectedPriceProfile::PeriodicAlternate,
            ) => Some(&scheduled.alternate_profile),
            _ => None,
        }
    }

    pub const fn state(&self) -> RatingContextState {
        self.state
    }
}

fn select_price_profile(
    pricing: &PricingPayloadV1,
    pricing_at: i64,
) -> Result<SelectedPriceProfile, CostFactValidationError> {
    if pricing.standard.is_some() && pricing.scheduled.is_none() {
        return Ok(SelectedPriceProfile::Standard);
    }
    let scheduled = pricing
        .scheduled
        .as_ref()
        .filter(|_| pricing.standard.is_none())
        .ok_or(CostFactValidationError::InvalidRateCardSnapshot)?;
    let timezone = scheduled
        .timezone
        .parse::<Tz>()
        .map_err(|_| CostFactValidationError::InvalidRateCardSnapshot)?;
    let utc = DateTime::<Utc>::from_timestamp_millis(pricing_at)
        .ok_or(CostFactValidationError::InvalidTimestamp)?;
    let local = utc.with_timezone(&timezone);
    let weekday = i16::try_from(local.weekday().number_from_monday())
        .map_err(|_| CostFactValidationError::InvalidRateCardSnapshot)?;
    let minute = i16::try_from(local.hour() * 60 + local.minute())
        .map_err(|_| CostFactValidationError::InvalidRateCardSnapshot)?;
    let alternate = scheduled.windows.iter().any(|window| {
        window.start_minute <= minute
            && minute < window.end_minute
            && selector_contains(&window.day_selector, weekday)
    });
    Ok(if alternate {
        SelectedPriceProfile::PeriodicAlternate
    } else {
        SelectedPriceProfile::Standard
    })
}

fn selector_contains(selector: &DaySelectorV1, weekday: i16) -> bool {
    match selector {
        DaySelectorV1::EveryDay => true,
        DaySelectorV1::Weekdays => weekday <= 5,
        DaySelectorV1::Weekends => weekday >= 6,
        DaySelectorV1::ExplicitDays { weekdays } => weekdays.contains(&weekday),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoneyPicos {
    pub currency: CurrencyCode,
    pub amount_picos: i64,
}

impl MoneyPicos {
    pub fn try_new(
        currency: CurrencyCode,
        amount_picos: i64,
    ) -> Result<Self, CostFactValidationError> {
        if amount_picos < 0 {
            return Err(CostFactValidationError::NegativeAmount);
        }
        Ok(Self {
            currency,
            amount_picos,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostFactLine {
    pub ordinal: i16,
    pub meter: UsageMeter,
    pub usage_quantity: Option<i64>,
    pub usage_source: Option<UsageEvidenceSource>,
    pub price_profile: SelectedPriceProfile,
    pub band_ordinal: i16,
    pub band_min_total_input_tokens: i64,
    pub price_item_ordinal: i16,
    pub quoted_amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<ChargeTrigger>,
    pub trigger_matched: Option<bool>,
    pub adjustment_factor_ppm: i64,
    pub currency: CurrencyCode,
    pub unadjusted_amount_picos: i64,
    pub amount_picos: i64,
}

impl CostFactLine {
    pub fn validate(&self) -> Result<(), CostFactValidationError> {
        if self.ordinal < 0
            || self.band_ordinal < 0
            || self.price_item_ordinal < 0
            || self.usage_quantity.is_some_and(|value| value < 0)
            || self.band_min_total_input_tokens < 0
            || self.quoted_amount_picos < 0
            || self.pricing_quantity <= 0
            || self.unadjusted_amount_picos < 0
            || self.amount_picos < 0
            || !(0..=10_000_000).contains(&self.adjustment_factor_ppm)
        {
            return Err(CostFactValidationError::InvalidLine);
        }
        if self.usage_quantity.is_some() != self.usage_source.is_some()
            || self.usage_source == Some(UsageEvidenceSource::Unavailable)
            || self.charge_trigger.is_some() != self.trigger_matched.is_some()
        {
            return Err(CostFactValidationError::InvalidLine);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostFactIssue {
    pub ordinal: i16,
    pub code: RatingIssueCode,
    pub meter: Option<UsageMeter>,
    pub price_profile: Option<SelectedPriceProfile>,
    pub band_ordinal: Option<i16>,
    pub price_item_ordinal: Option<i16>,
    pub safe_message: Option<String>,
}

impl CostFactIssue {
    pub fn try_new(
        ordinal: i16,
        code: RatingIssueCode,
        meter: Option<UsageMeter>,
        price_profile: Option<SelectedPriceProfile>,
        band_ordinal: Option<i16>,
        price_item_ordinal: Option<i16>,
        safe_message: Option<String>,
    ) -> Result<Self, CostFactValidationError> {
        if ordinal < 0
            || band_ordinal.is_some_and(|value| value < 0)
            || price_item_ordinal.is_some_and(|value| value < 0)
            || [
                price_profile.is_some(),
                band_ordinal.is_some(),
                price_item_ordinal.is_some(),
            ]
            .iter()
            .any(|present| *present)
                != [
                    price_profile.is_some(),
                    band_ordinal.is_some(),
                    price_item_ordinal.is_some(),
                ]
                .iter()
                .all(|present| *present)
        {
            return Err(CostFactValidationError::InvalidIssue);
        }
        if safe_message.as_ref().is_some_and(|value| {
            value.chars().count() > MAX_RATING_ISSUE_MESSAGE_CHARS
                || value.chars().any(char::is_control)
        }) {
            return Err(CostFactValidationError::InvalidIssue);
        }
        Ok(Self {
            ordinal,
            code,
            meter,
            price_profile,
            band_ordinal,
            price_item_ordinal,
            safe_message,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactDraft {
    schema_version: u16,
    engine_version: u16,
    billing_mode: BillingMode,
    non_billable_reason: Option<CostNonBillableReason>,
    status: RatingStatus,
    context: Option<RatingContextSnapshot>,
    calculated: Option<MoneyPicos>,
    known_subtotal: Option<MoneyPicos>,
    lines: Vec<CostFactLine>,
    issues: Vec<CostFactIssue>,
    input_fingerprint: RatingFingerprint,
}

impl CostFactDraft {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        status: RatingStatus,
        context: Option<RatingContextSnapshot>,
        calculated: Option<MoneyPicos>,
        known_subtotal: Option<MoneyPicos>,
        lines: Vec<CostFactLine>,
        issues: Vec<CostFactIssue>,
        input_fingerprint: RatingFingerprint,
    ) -> Result<Self, CostFactValidationError> {
        Self::try_new_with_billing(
            BillingMode::Metered,
            (status == RatingStatus::NotBillable).then_some(CostNonBillableReason::CountTokens),
            status,
            context,
            calculated,
            known_subtotal,
            lines,
            issues,
            input_fingerprint,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new_with_billing(
        billing_mode: BillingMode,
        non_billable_reason: Option<CostNonBillableReason>,
        status: RatingStatus,
        context: Option<RatingContextSnapshot>,
        calculated: Option<MoneyPicos>,
        known_subtotal: Option<MoneyPicos>,
        lines: Vec<CostFactLine>,
        issues: Vec<CostFactIssue>,
        input_fingerprint: RatingFingerprint,
    ) -> Result<Self, CostFactValidationError> {
        match (billing_mode, status, non_billable_reason) {
            (
                BillingMode::Free,
                RatingStatus::NotBillable,
                Some(CostNonBillableReason::ModelFree),
            )
            | (
                BillingMode::Metered,
                RatingStatus::NotBillable,
                Some(CostNonBillableReason::CountTokens),
            ) => {}
            (BillingMode::Metered, status, None) if status != RatingStatus::NotBillable => {}
            _ => return Err(CostFactValidationError::InvalidBillingContract),
        }
        match status {
            RatingStatus::Rated if calculated.is_some() && known_subtotal.is_none() => {}
            RatingStatus::PartiallyRated if calculated.is_none() && known_subtotal.is_some() => {}
            RatingStatus::Unrated | RatingStatus::NotBillable
                if calculated.is_none() && known_subtotal.is_none() => {}
            RatingStatus::RatingFailed if calculated.is_none() => {}
            _ => return Err(CostFactValidationError::InvalidStatusAmounts),
        }
        if status == RatingStatus::NotBillable {
            if context.is_some() || !lines.is_empty() || !issues.is_empty() {
                return Err(CostFactValidationError::InvalidNotBillableFact);
            }
        } else if context.is_none() {
            return Err(CostFactValidationError::MissingContext);
        }
        if status == RatingStatus::Rated && !issues.is_empty() {
            return Err(CostFactValidationError::RatedFactHasIssues);
        }
        for (ordinal, line) in lines.iter().enumerate() {
            line.validate()?;
            if usize::try_from(line.ordinal).ok() != Some(ordinal) {
                return Err(CostFactValidationError::InvalidLineOrdinal);
            }
        }
        for (ordinal, issue) in issues.iter().enumerate() {
            if usize::try_from(issue.ordinal).ok() != Some(ordinal) {
                return Err(CostFactValidationError::InvalidIssueOrdinal);
            }
        }
        let currency = calculated
            .as_ref()
            .or(known_subtotal.as_ref())
            .map(|money| &money.currency)
            .or_else(|| {
                context
                    .as_ref()?
                    .version()
                    .map(|version| version.currency())
            });
        if let Some(currency) = currency {
            if calculated
                .as_ref()
                .is_some_and(|money| money.currency != *currency)
                || known_subtotal
                    .as_ref()
                    .is_some_and(|money| money.currency != *currency)
                || lines.iter().any(|line| line.currency != *currency)
            {
                return Err(CostFactValidationError::CurrencyMismatch);
            }
        }
        Ok(Self {
            schema_version: COST_FACT_SCHEMA_VERSION,
            engine_version: RATING_ENGINE_VERSION,
            billing_mode,
            non_billable_reason,
            status,
            context,
            calculated,
            known_subtotal,
            lines,
            issues,
            input_fingerprint,
        })
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn engine_version(&self) -> u16 {
        self.engine_version
    }

    pub const fn billing_mode(&self) -> BillingMode {
        self.billing_mode
    }

    pub const fn non_billable_reason(&self) -> Option<CostNonBillableReason> {
        self.non_billable_reason
    }

    pub const fn status(&self) -> RatingStatus {
        self.status
    }

    pub fn context(&self) -> Option<&RatingContextSnapshot> {
        self.context.as_ref()
    }

    pub fn calculated(&self) -> Option<&MoneyPicos> {
        self.calculated.as_ref()
    }

    pub fn known_subtotal(&self) -> Option<&MoneyPicos> {
        self.known_subtotal.as_ref()
    }

    pub fn lines(&self) -> &[CostFactLine] {
        &self.lines
    }

    pub fn issues(&self) -> &[CostFactIssue] {
        &self.issues
    }

    pub const fn input_fingerprint(&self) -> RatingFingerprint {
        self.input_fingerprint
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CostFactValidationError {
    #[error("{0} must be a positive identifier")]
    InvalidIdentifier(&'static str),
    #[error("{0} must be a non-negative revision")]
    InvalidRevision(&'static str),
    #[error("timestamp must be a representable non-negative UTC millisecond value")]
    InvalidTimestamp,
    #[error("rate card snapshot is invalid")]
    InvalidRateCardSnapshot,
    #[error("rating context state and snapshots are inconsistent")]
    InvalidContextState,
    #[error("rating context snapshot identities or effective time are inconsistent")]
    InvalidContextSnapshot,
    #[error("pricing adjustment snapshot does not match the request target or pricing time")]
    InvalidAdjustmentSnapshot,
    #[error("money amount must be non-negative")]
    NegativeAmount,
    #[error("cost fact status and amount nullability are inconsistent")]
    InvalidStatusAmounts,
    #[error("billing mode, rating status, and non-billable reason are inconsistent")]
    InvalidBillingContract,
    #[error("billable cost fact requires a rating context")]
    MissingContext,
    #[error("not-billable cost fact cannot contain context, lines, or issues")]
    InvalidNotBillableFact,
    #[error("rated cost fact cannot contain issues")]
    RatedFactHasIssues,
    #[error("cost fact line is invalid")]
    InvalidLine,
    #[error("cost fact line ordinals must be contiguous from zero")]
    InvalidLineOrdinal,
    #[error("cost fact issue is invalid")]
    InvalidIssue,
    #[error("cost fact issue ordinals must be contiguous from zero")]
    InvalidIssueOrdinal,
    #[error("cost fact currencies must match the frozen rate card currency")]
    CurrencyMismatch,
}

fn validate_positive_id(value: i64, field: &'static str) -> Result<(), CostFactValidationError> {
    if value <= 0 {
        return Err(CostFactValidationError::InvalidIdentifier(field));
    }
    Ok(())
}

fn validate_timestamp(value: i64) -> Result<(), CostFactValidationError> {
    if value < 0 || DateTime::<Utc>::from_timestamp_millis(value).is_none() {
        return Err(CostFactValidationError::InvalidTimestamp);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::{
        rate_card::{PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1},
        rating::{RatingFingerprintInput, rating_input_fingerprint},
    };

    fn context(state: RatingContextState) -> RatingContextSnapshot {
        let binding = RateCardBindingSnapshot::try_new(2, 0, 9).unwrap();
        let pricing = ValidatedPricingPayloadV1::try_new(
            ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: vec![PriceItemV1 {
                            meter: UsageMeter::RequestCount,
                            amount_picos: 5,
                            pricing_quantity: 1,
                            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                        }],
                    },
                    tiers: vec![],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let version = RateCardVersionSnapshot::try_new(
            9,
            10,
            1,
            ModelKind::Chat,
            CurrencyCode::parse("USD").unwrap(),
            1_000,
            pricing,
        )
        .unwrap();
        let (binding, version) = match state {
            RatingContextState::Resolved => (Some(binding), Some(version)),
            RatingContextState::MissingBinding => (None, None),
            RatingContextState::MissingEffectiveVersion | RatingContextState::ResolutionFailed => {
                (Some(binding), None)
            }
        };
        RatingContextSnapshot::try_new(
            2_000,
            super::super::test_support::channel_identity(ModelKind::Chat),
            binding,
            version,
            None,
            state,
        )
        .unwrap()
    }

    fn fingerprint(context: Option<&RatingContextSnapshot>) -> RatingFingerprint {
        rating_input_fingerprint(RatingFingerprintInput::for_current_engine(
            None,
            RatingRequestOutcome::Succeeded,
            context,
        ))
        .unwrap()
    }

    fn money(amount: i64) -> MoneyPicos {
        MoneyPicos::try_new(CurrencyCode::parse("USD").unwrap(), amount).unwrap()
    }

    fn issue() -> CostFactIssue {
        CostFactIssue::try_new(
            0,
            RatingIssueCode::MissingUsage,
            Some(UsageMeter::TokenOutput),
            None,
            None,
            None,
            Some("usage unavailable".to_string()),
        )
        .unwrap()
    }

    #[test]
    fn rating_state_wire_values_are_closed() {
        assert_eq!(RatingStatus::ALL.len(), 5);
        assert_eq!(
            serde_json::to_string(&RatingStatus::PartiallyRated).unwrap(),
            "\"PARTIALLY_RATED\""
        );
    }

    #[test]
    fn context_requires_coherent_binding_version_and_effective_adjustment() {
        assert_eq!(
            context(RatingContextState::Resolved).state(),
            RatingContextState::Resolved
        );
        assert_eq!(
            context(RatingContextState::MissingBinding).state(),
            RatingContextState::MissingBinding
        );
        assert_eq!(
            context(RatingContextState::MissingEffectiveVersion).state(),
            RatingContextState::MissingEffectiveVersion
        );
        assert_eq!(
            context(RatingContextState::ResolutionFailed).state(),
            RatingContextState::ResolutionFailed
        );
        assert!(
            RatingContextSnapshot::try_new(
                2_000,
                super::super::test_support::channel_identity(ModelKind::Chat),
                None,
                None,
                None,
                RatingContextState::Resolved,
            )
            .is_err()
        );
    }

    #[test]
    fn channel_context_binds_every_state_to_the_frozen_target_model() {
        let identity = super::super::test_support::channel_identity(ModelKind::Chat);
        for state in [
            RatingContextState::MissingEffectiveVersion,
            RatingContextState::ResolutionFailed,
        ] {
            assert_eq!(
                RatingContextSnapshot::try_new(
                    2_000,
                    identity,
                    Some(RateCardBindingSnapshot::try_new(3, 0, 9).unwrap()),
                    None,
                    None,
                    state
                ),
                Err(CostFactValidationError::InvalidContextSnapshot)
            );
        }
        let frozen = context(RatingContextState::Resolved);
        assert_eq!(frozen.schema_version(), 2);
        assert_eq!(frozen.channel_api().provider_version_id(), 11);
        assert_eq!(frozen.channel_api().model_version_id(), 22);
        let json = serde_json::to_string(&frozen).unwrap();
        assert!(json.contains("\"channel_api\""));
        assert!(!json.contains("source_id"));
        assert_eq!(COST_FACT_SCHEMA_VERSION, 3);
        assert_eq!(RATING_ENGINE_VERSION, 3);
    }

    #[test]
    fn five_statuses_enforce_calculated_and_subtotal_nullability() {
        let resolved = context(RatingContextState::Resolved);
        let missing = context(RatingContextState::MissingBinding);
        let failed = context(RatingContextState::ResolutionFailed);

        let rated = CostFactDraft::try_new(
            RatingStatus::Rated,
            Some(resolved.clone()),
            Some(money(0)),
            None,
            vec![],
            vec![],
            fingerprint(Some(&resolved)),
        )
        .unwrap();
        assert_eq!(rated.calculated().unwrap().amount_picos, 0);

        let partial = CostFactDraft::try_new(
            RatingStatus::PartiallyRated,
            Some(resolved.clone()),
            None,
            Some(money(0)),
            vec![],
            vec![issue()],
            fingerprint(Some(&resolved)),
        )
        .unwrap();
        assert_eq!(partial.known_subtotal().unwrap().amount_picos, 0);

        CostFactDraft::try_new(
            RatingStatus::Unrated,
            Some(missing.clone()),
            None,
            None,
            vec![],
            vec![issue()],
            fingerprint(Some(&missing)),
        )
        .unwrap();
        CostFactDraft::try_new(
            RatingStatus::RatingFailed,
            Some(failed.clone()),
            None,
            Some(money(5)),
            vec![],
            vec![issue()],
            fingerprint(Some(&failed)),
        )
        .unwrap();
        CostFactDraft::try_new(
            RatingStatus::NotBillable,
            None,
            None,
            None,
            vec![],
            vec![],
            fingerprint(None),
        )
        .unwrap();

        assert!(
            CostFactDraft::try_new(
                RatingStatus::Rated,
                Some(resolved.clone()),
                None,
                Some(money(1)),
                vec![],
                vec![],
                fingerprint(Some(&resolved)),
            )
            .is_err()
        );
        assert!(
            CostFactDraft::try_new(
                RatingStatus::Unrated,
                Some(missing),
                Some(money(0)),
                None,
                vec![],
                vec![],
                fingerprint(None),
            )
            .is_err()
        );
        assert!(
            CostFactDraft::try_new(
                RatingStatus::NotBillable,
                Some(resolved.clone()),
                None,
                None,
                vec![],
                vec![],
                fingerprint(Some(&resolved)),
            )
            .is_err()
        );
    }

    #[test]
    fn safe_messages_are_validated_but_not_fingerprint_inputs() {
        let resolved = context(RatingContextState::Resolved);
        let input_fingerprint = fingerprint(Some(&resolved));
        let fact_a = CostFactDraft::try_new(
            RatingStatus::Unrated,
            Some(resolved.clone()),
            None,
            None,
            vec![],
            vec![
                CostFactIssue::try_new(
                    0,
                    RatingIssueCode::MissingPrice,
                    None,
                    None,
                    None,
                    None,
                    Some("safe A".to_string()),
                )
                .unwrap(),
            ],
            input_fingerprint,
        )
        .unwrap();
        let fact_b = CostFactDraft::try_new(
            RatingStatus::Unrated,
            Some(resolved),
            None,
            None,
            vec![],
            vec![
                CostFactIssue::try_new(
                    0,
                    RatingIssueCode::MissingPrice,
                    None,
                    None,
                    None,
                    None,
                    Some("safe B".to_string()),
                )
                .unwrap(),
            ],
            input_fingerprint,
        )
        .unwrap();
        assert_eq!(fact_a.input_fingerprint(), fact_b.input_fingerprint());
        assert!(
            CostFactIssue::try_new(
                0,
                RatingIssueCode::MissingPrice,
                None,
                None,
                None,
                None,
                Some("x".repeat(513))
            )
            .is_err()
        );
    }
}
