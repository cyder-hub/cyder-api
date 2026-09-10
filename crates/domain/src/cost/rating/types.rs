use std::{fmt, str::FromStr};

use chrono::{DateTime, Datelike, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::{
    enums::{BillingMode, CostNonBillableReason, ModelKind},
    usage::{UsageEvidenceSource, UsageMeter},
};

pub use crate::enums::ReportedCostProfile;

use super::RatingFingerprint;
use crate::cost::rate_card::{
    ChargeTrigger, CurrencyCode, DaySelectorV1, PriceProfileV1, PricingAdjustmentV1,
    PricingPayloadV1, ValidatedPricingPayloadV1,
};

pub const COST_FACT_SCHEMA_VERSION: u16 = 2;
pub const RATING_ENGINE_VERSION: u16 = 2;
pub(super) const MAX_RATING_ISSUE_MESSAGE_CHARS: usize = 512;
pub const MAX_REPORTED_COST_RAW_SCALAR_CHARS: usize = 128;
pub const MAX_REPORTED_COST_ERROR_CODE_CHARS: usize = 64;
pub const MAX_REPORTED_COST_DETAILS_BYTES: usize = 16_384;
pub const OPENROUTER_REPORTED_COST_JSON_PATH: &str = "$.usage.cost";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatingStatus {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
    NotBillable,
}

impl RatingStatus {
    pub const ALL: [Self; 5] = [
        Self::Rated,
        Self::PartiallyRated,
        Self::Unrated,
        Self::RatingFailed,
        Self::NotBillable,
    ];
}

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
pub enum ReportedCostState {
    Absent,
    Reported,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReportedUsdAmount(i64);

impl ReportedUsdAmount {
    pub fn from_picos(amount_picos: i64) -> Result<Self, ReportedUsdAmountParseError> {
        if amount_picos < 0 {
            return Err(ReportedUsdAmountParseError);
        }
        Ok(Self(amount_picos))
    }

    pub const fn amount_picos(self) -> i64 {
        self.0
    }

    pub fn as_decimal_string(self) -> String {
        let whole = self.0 / 1_000_000_000_000;
        let remainder = self.0 % 1_000_000_000_000;
        if remainder == 0 {
            return whole.to_string();
        }
        let fractional = format!("{remainder:012}");
        format!("{whole}.{}", fractional.trim_end_matches('0'))
    }
}

impl FromStr for ReportedUsdAmount {
    type Err = ReportedUsdAmountParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (whole, fractional) = match value.split_once('.') {
            Some((whole, fractional)) => (whole, fractional),
            None => (value, ""),
        };
        if whole.is_empty()
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || fractional.len() > 12
            || (value.contains('.') && fractional.is_empty())
            || !fractional.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(ReportedUsdAmountParseError);
        }
        let whole: i128 = whole.parse().map_err(|_| ReportedUsdAmountParseError)?;
        let mut padded = fractional.to_string();
        padded.extend(std::iter::repeat_n('0', 12 - fractional.len()));
        let fractional: i128 = if padded.is_empty() {
            0
        } else {
            padded.parse().map_err(|_| ReportedUsdAmountParseError)?
        };
        let picos = whole
            .checked_mul(1_000_000_000_000)
            .and_then(|value| value.checked_add(fractional))
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(ReportedUsdAmountParseError)?;
        Self::from_picos(picos)
    }
}

impl fmt::Display for ReportedUsdAmount {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_decimal_string())
    }
}

impl Serialize for ReportedUsdAmount {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i64(self.0)
    }
}

impl<'de> Deserialize<'de> for ReportedUsdAmount {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::from_picos(i64::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error(
    "reported USD amount must be non-negative, fit i64 picos, and have at most 12 decimal places"
)]
pub struct ReportedUsdAmountParseError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportedCostDetails {
    json: String,
    original_size_bytes: i64,
    sha256: RatingFingerprint,
    truncated: bool,
}

impl ReportedCostDetails {
    pub fn try_new(
        json: impl Into<String>,
        original_size_bytes: i64,
        sha256: RatingFingerprint,
    ) -> Result<Self, ReportedCostValidationError> {
        let json = json.into();
        serde_json::from_str::<serde_json::Value>(&json)
            .map_err(|_| ReportedCostValidationError::InvalidDetailsJson)?;
        let stored_size = i64::try_from(json.len())
            .map_err(|_| ReportedCostValidationError::InvalidDetailsSize)?;
        if json.len() > MAX_REPORTED_COST_DETAILS_BYTES || original_size_bytes < stored_size {
            return Err(ReportedCostValidationError::InvalidDetailsSize);
        }
        Ok(Self {
            json,
            original_size_bytes,
            sha256,
            truncated: original_size_bytes > stored_size,
        })
    }

    pub fn json(&self) -> &str {
        &self.json
    }

    pub const fn original_size_bytes(&self) -> i64 {
        self.original_size_bytes
    }

    pub const fn sha256(&self) -> RatingFingerprint {
        self.sha256
    }

    pub const fn truncated(&self) -> bool {
        self.truncated
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportedCostEvidence {
    profile: ReportedCostProfile,
    state: ReportedCostState,
    amount: Option<ReportedUsdAmount>,
    raw_scalar: Option<String>,
    json_path: Option<String>,
    details: Option<ReportedCostDetails>,
    error_code: Option<String>,
    observed_at: i64,
}

impl ReportedCostEvidence {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        profile: ReportedCostProfile,
        state: ReportedCostState,
        amount: Option<ReportedUsdAmount>,
        raw_scalar: Option<String>,
        json_path: Option<String>,
        details: Option<ReportedCostDetails>,
        error_code: Option<String>,
        observed_at: i64,
    ) -> Result<Self, ReportedCostValidationError> {
        validate_timestamp(observed_at)
            .map_err(|_| ReportedCostValidationError::InvalidObservedAt)?;
        if raw_scalar.as_ref().is_some_and(|value| {
            value.is_empty() || value.chars().count() > MAX_REPORTED_COST_RAW_SCALAR_CHARS
        }) {
            return Err(ReportedCostValidationError::InvalidRawScalar);
        }
        if error_code.as_ref().is_some_and(|value| {
            value.is_empty()
                || value.chars().count() > MAX_REPORTED_COST_ERROR_CODE_CHARS
                || value.chars().any(char::is_control)
        }) {
            return Err(ReportedCostValidationError::InvalidErrorCode);
        }
        let valid_shape = match (profile, state) {
            (ReportedCostProfile::None, ReportedCostState::Absent) => {
                amount.is_none()
                    && raw_scalar.is_none()
                    && json_path.is_none()
                    && details.is_none()
                    && error_code.is_none()
            }
            (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Absent) => {
                amount.is_none()
                    && raw_scalar.is_none()
                    && json_path.as_deref() == Some(OPENROUTER_REPORTED_COST_JSON_PATH)
                    && error_code.is_none()
            }
            (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Reported) => {
                amount.is_some()
                    && raw_scalar.is_some()
                    && raw_scalar.as_deref()
                        == amount.map(|value| value.as_decimal_string()).as_deref()
                    && json_path.as_deref() == Some(OPENROUTER_REPORTED_COST_JSON_PATH)
                    && error_code.is_none()
            }
            (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Invalid) => {
                amount.is_none()
                    && json_path.as_deref() == Some(OPENROUTER_REPORTED_COST_JSON_PATH)
                    && error_code.is_some()
            }
            _ => false,
        };
        if !valid_shape {
            return Err(ReportedCostValidationError::InvalidStateShape);
        }
        Ok(Self {
            profile,
            state,
            amount,
            raw_scalar,
            json_path,
            details,
            error_code,
            observed_at,
        })
    }

    pub const fn profile(&self) -> ReportedCostProfile {
        self.profile
    }

    pub const fn state(&self) -> ReportedCostState {
        self.state
    }

    pub const fn amount(&self) -> Option<ReportedUsdAmount> {
        self.amount
    }

    pub fn raw_scalar(&self) -> Option<&str> {
        self.raw_scalar.as_deref()
    }

    pub fn json_path(&self) -> Option<&str> {
        self.json_path.as_deref()
    }

    pub fn details(&self) -> Option<&ReportedCostDetails> {
        self.details.as_ref()
    }

    pub fn error_code(&self) -> Option<&str> {
        self.error_code.as_deref()
    }

    pub const fn observed_at(&self) -> i64 {
        self.observed_at
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ReportedCostValidationError {
    #[error("reported cost state and captured fields are inconsistent")]
    InvalidStateShape,
    #[error("reported cost raw scalar must contain 1 to 128 characters")]
    InvalidRawScalar,
    #[error("reported cost error code must contain 1 to 64 non-control characters")]
    InvalidErrorCode,
    #[error("reported cost details must be valid JSON")]
    InvalidDetailsJson,
    #[error("reported cost details size metadata is invalid")]
    InvalidDetailsSize,
    #[error("reported cost observation timestamp is invalid")]
    InvalidObservedAt,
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
    pricing_at: i64,
    provider_id: i64,
    model_id: i64,
    upstream_source_id: i64,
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
        provider_id: i64,
        model_id: i64,
        upstream_source_id: i64,
        binding: Option<RateCardBindingSnapshot>,
        version: Option<RateCardVersionSnapshot>,
        adjustment: Option<PricingAdjustmentSnapshot>,
        state: RatingContextState,
    ) -> Result<Self, CostFactValidationError> {
        validate_timestamp(pricing_at)?;
        validate_positive_id(provider_id, "provider_id")?;
        validate_positive_id(model_id, "model_id")?;
        validate_positive_id(upstream_source_id, "upstream_source_id")?;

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
            pricing_at,
            provider_id,
            model_id,
            upstream_source_id,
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
        self.provider_id
    }

    pub const fn model_id(&self) -> i64 {
        self.model_id
    }

    pub const fn upstream_source_id(&self) -> i64 {
        self.upstream_source_id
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
        RatingContextSnapshot::try_new(2_000, 1, 2, 3, binding, version, None, state).unwrap()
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
    fn rating_and_reported_state_wire_values_are_closed() {
        assert_eq!(RatingStatus::ALL.len(), 5);
        assert_eq!(
            serde_json::to_string(&RatingStatus::PartiallyRated).unwrap(),
            "\"PARTIALLY_RATED\""
        );
        assert_eq!(
            serde_json::to_string(&ReportedCostState::Absent).unwrap(),
            "\"ABSENT\""
        );
        assert_eq!(
            serde_json::to_string(&ReportedCostState::Reported).unwrap(),
            "\"REPORTED\""
        );
        assert_eq!(
            serde_json::to_string(&ReportedCostState::Invalid).unwrap(),
            "\"INVALID\""
        );
        assert_eq!(
            serde_json::to_string(&ReportedCostProfile::None).unwrap(),
            "\"NONE\""
        );
        assert_eq!(
            serde_json::to_string(&ReportedCostProfile::OpenrouterUsageCostUsd).unwrap(),
            "\"OPENROUTER_USAGE_COST_USD\""
        );
    }

    #[test]
    fn reported_usd_decimal_is_exact_without_rounding() {
        for (input, picos, canonical) in [
            ("0", 0, "0"),
            ("0.000000000001", 1, "0.000000000001"),
            ("1.23", 1_230_000_000_000, "1.23"),
            ("9223372.036854775807", i64::MAX, "9223372.036854775807"),
        ] {
            let amount: ReportedUsdAmount = input.parse().unwrap();
            assert_eq!(amount.amount_picos(), picos);
            assert_eq!(amount.to_string(), canonical);
        }
        for input in [
            "",
            ".1",
            "-1",
            "+1",
            "1.",
            "1e-3",
            "0.0000000000001",
            "9223372.036854775808",
            " 1 ",
        ] {
            assert_eq!(
                input.parse::<ReportedUsdAmount>(),
                Err(ReportedUsdAmountParseError)
            );
        }
    }

    #[test]
    fn reported_evidence_preserves_closed_profile_state_and_bounded_details() {
        let absent = ReportedCostEvidence::try_new(
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            1_000,
        )
        .unwrap();
        assert_eq!(absent.profile(), ReportedCostProfile::None);
        assert_eq!(absent.state(), ReportedCostState::Absent);

        let details = ReportedCostDetails::try_new(
            r#"{"usage":{"cost":"1.25"}}"#,
            30,
            RatingFingerprint::from_bytes([9; 32]),
        )
        .unwrap();
        assert!(details.truncated());
        let reported = ReportedCostEvidence::try_new(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Reported,
            Some(ReportedUsdAmount::from_picos(1_250_000_000_000).unwrap()),
            Some("1.25".to_string()),
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            Some(details.clone()),
            None,
            1_001,
        )
        .unwrap();
        assert_eq!(reported.raw_scalar(), Some("1.25"));
        assert_eq!(reported.details(), Some(&details));

        let invalid = ReportedCostEvidence::try_new(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Invalid,
            None,
            Some("NaN".to_string()),
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            None,
            Some("INVALID_DECIMAL".to_string()),
            1_002,
        )
        .unwrap();
        assert_eq!(invalid.raw_scalar(), Some("NaN"));
        assert_eq!(invalid.error_code(), Some("INVALID_DECIMAL"));

        assert!(
            ReportedCostEvidence::try_new(
                ReportedCostProfile::None,
                ReportedCostState::Reported,
                Some(ReportedUsdAmount::from_picos(1).unwrap()),
                Some("1".to_string()),
                None,
                None,
                None,
                1_003,
            )
            .is_err()
        );
        assert!(
            ReportedCostDetails::try_new("not-json", 8, RatingFingerprint::from_bytes([1; 32]),)
                .is_err()
        );
        assert!(
            ReportedCostEvidence::try_new(
                ReportedCostProfile::OpenrouterUsageCostUsd,
                ReportedCostState::Reported,
                Some(ReportedUsdAmount::from_picos(1_000_000_000_000).unwrap()),
                Some("1.0".to_string()),
                Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
                None,
                None,
                1_003,
            )
            .is_err()
        );
        assert!(
            ReportedCostDetails::try_new(
                format!("\"{}\"", "x".repeat(MAX_REPORTED_COST_DETAILS_BYTES)),
                i64::try_from(MAX_REPORTED_COST_DETAILS_BYTES + 2).unwrap(),
                RatingFingerprint::from_bytes([1; 32]),
            )
            .is_err()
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
                1,
                2,
                3,
                None,
                None,
                None,
                RatingContextState::Resolved,
            )
            .is_err()
        );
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
