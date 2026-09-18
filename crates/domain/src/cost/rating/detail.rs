use super::RATING_CONTEXT_SCHEMA_VERSION;
use crate::channel::FrozenChannelApiIdentity;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{ContentDigest, ContentDigestError},
    cost::rate_card::{
        CurrencyCode, PriceBandV1, PriceProfileV1, PricingPayloadV1, ValidatedPricingPayloadV1,
    },
    enums::{BillingMode, CostNonBillableReason, ModelKind},
    payload::{BoundedPayload, BoundedPayloadError, PayloadKind},
};

use super::{
    CostFactDraft, CostFactIssue, CostFactLine, CostFactValidationError, MoneyPicos,
    RatingContextSnapshot, RatingContextState, RatingFingerprint, RatingStatus,
    SelectedPriceProfile,
};

pub const COST_FACT_DETAIL_SCHEMA_VERSION_V2: u32 = 2;
pub const COST_FACT_DETAIL_DIGEST_DOMAIN: &str = "cost_fact.detail";
const DEFAULT_ADJUSTMENT_FACTOR_PPM: i64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostFactDetailV2 {
    context: Option<CostFactContextV2>,
    selected_band: Option<SelectedBandV1>,
    adjustment_math: Option<AdjustmentMathV1>,
    lines: Vec<CostFactLine>,
    issues: Vec<CostFactIssue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostFactContextV2 {
    pub schema_version: u16,
    pub pricing_at: i64,
    pub channel_api: FrozenChannelApiIdentity,
    pub binding: Option<CostFactBindingV1>,
    pub version: Option<CostFactVersionV1>,
    pub adjustment: Option<CostFactAdjustmentV1>,
    pub selected_profile: Option<SelectedPriceProfile>,
    pub state: RatingContextState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostFactBindingV1 {
    pub model_id: i64,
    pub revision: i64,
    pub rate_card_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostFactVersionV1 {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub version_number: i64,
    pub model_kind: ModelKind,
    pub currency: CurrencyCode,
    pub effective_from: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostFactAdjustmentV1 {
    pub id: i64,
    pub model_id: i64,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub effective_end: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedBandV1 {
    pub profile: SelectedPriceProfile,
    pub band_ordinal: i16,
    pub band: PriceBandV1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentMathV1 {
    pub factor_ppm: i64,
    pub unadjusted_subtotal_picos: i64,
    pub adjusted_subtotal_picos: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedCostFactDetailV2 {
    payload: String,
    digest: ContentDigest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredCostFactV2 {
    schema_version: u16,
    engine_version: u16,
    billing_mode: BillingMode,
    non_billable_reason: Option<CostNonBillableReason>,
    status: RatingStatus,
    context: Option<CostFactContextV2>,
    calculated: Option<MoneyPicos>,
    known_subtotal: Option<MoneyPicos>,
    selected_band: Option<SelectedBandV1>,
    adjustment_math: Option<AdjustmentMathV1>,
    lines: Vec<CostFactLine>,
    issues: Vec<CostFactIssue>,
    input_fingerprint: RatingFingerprint,
}

impl CostFactContextV2 {
    fn from_runtime(context: &RatingContextSnapshot) -> Self {
        Self {
            schema_version: context.schema_version(),
            pricing_at: context.pricing_at(),
            channel_api: context.channel_api(),
            binding: context.binding().map(|binding| CostFactBindingV1 {
                model_id: binding.model_id(),
                revision: binding.revision(),
                rate_card_id: binding.rate_card_id(),
            }),
            version: context.version().map(|version| CostFactVersionV1 {
                rate_card_id: version.rate_card_id(),
                version_id: version.version_id(),
                version_number: version.version_number(),
                model_kind: version.model_kind(),
                currency: version.currency().clone(),
                effective_from: version.effective_from(),
            }),
            adjustment: context.adjustment().map(|adjustment| CostFactAdjustmentV1 {
                id: adjustment.id(),
                model_id: adjustment.model_id(),
                factor_ppm: adjustment.factor_ppm(),
                starts_at: adjustment.starts_at(),
                effective_end: adjustment.effective_end(),
            }),
            selected_profile: context.selected_profile(),
            state: context.state(),
        }
    }

    fn validate(&self) -> Result<(), CostFactDetailError> {
        if self.pricing_at < 0 || self.schema_version != RATING_CONTEXT_SCHEMA_VERSION {
            return Err(CostFactDetailError::InvalidContext);
        }
        if let Some(binding) = self.binding {
            if binding.model_id != self.channel_api.model_id()
                || binding.revision < 0
                || binding.rate_card_id <= 0
            {
                return Err(CostFactDetailError::InvalidContext);
            }
        }
        if let Some(version) = &self.version {
            if version.rate_card_id <= 0
                || version.version_id <= 0
                || version.version_number <= 0
                || version.effective_from < 0
                || version.effective_from > self.pricing_at
                || crate::model::validate_model_operation(
                    version.model_kind,
                    self.channel_api.request_contract().operation(),
                )
                .is_err()
            {
                return Err(CostFactDetailError::InvalidContext);
            }
        }
        if let Some(adjustment) = self.adjustment {
            if adjustment.id <= 0
                || adjustment.model_id != self.channel_api.model_id()
                || !(0..=10_000_000).contains(&adjustment.factor_ppm)
                || adjustment.starts_at < 0
                || adjustment.starts_at >= adjustment.effective_end
                || self.pricing_at < adjustment.starts_at
                || self.pricing_at >= adjustment.effective_end
            {
                return Err(CostFactDetailError::InvalidContext);
            }
        }
        let valid_shape = match self.state {
            RatingContextState::Resolved => {
                self.binding.is_some()
                    && self.version.is_some()
                    && self.selected_profile.is_some()
                    && self.binding.is_some_and(|binding| {
                        self.version
                            .as_ref()
                            .is_some_and(|version| binding.rate_card_id == version.rate_card_id)
                    })
            }
            RatingContextState::MissingBinding => {
                self.binding.is_none()
                    && self.version.is_none()
                    && self.adjustment.is_none()
                    && self.selected_profile.is_none()
            }
            RatingContextState::MissingEffectiveVersion => {
                self.binding.is_some()
                    && self.version.is_none()
                    && self.adjustment.is_none()
                    && self.selected_profile.is_none()
            }
            RatingContextState::ResolutionFailed => {
                self.version.is_none()
                    && self.adjustment.is_none()
                    && self.selected_profile.is_none()
            }
        };
        if !valid_shape {
            return Err(CostFactDetailError::InvalidContext);
        }
        Ok(())
    }
}

impl CostFactDetailV2 {
    pub fn try_from_fact(fact: &CostFactDraft) -> Result<Self, CostFactDetailError> {
        let context = fact.context().map(CostFactContextV2::from_runtime);
        let selected_band = fact
            .context()
            .filter(|context| context.state() == RatingContextState::Resolved)
            .map(|context| selected_band_from_fact(fact, context))
            .transpose()?;
        let adjustment_math = context
            .as_ref()
            .filter(|context| context.state == RatingContextState::Resolved)
            .map(|context| {
                Ok::<AdjustmentMathV1, CostFactDetailError>(AdjustmentMathV1 {
                    factor_ppm: context
                        .adjustment
                        .map_or(DEFAULT_ADJUSTMENT_FACTOR_PPM, |adjustment| {
                            adjustment.factor_ppm
                        }),
                    unadjusted_subtotal_picos: checked_line_sum(fact.lines(), |line| {
                        line.unadjusted_amount_picos
                    })?,
                    adjusted_subtotal_picos: checked_line_sum(fact.lines(), |line| {
                        line.amount_picos
                    })?,
                })
            })
            .transpose()?;
        let detail = Self {
            context,
            selected_band,
            adjustment_math,
            lines: fact.lines().to_vec(),
            issues: fact.issues().to_vec(),
        };
        detail.validate()?;
        Ok(detail)
    }

    pub fn context(&self) -> Option<&CostFactContextV2> {
        self.context.as_ref()
    }

    pub fn selected_band(&self) -> Option<&SelectedBandV1> {
        self.selected_band.as_ref()
    }

    pub const fn adjustment_math(&self) -> Option<AdjustmentMathV1> {
        self.adjustment_math
    }

    pub fn lines(&self) -> &[CostFactLine] {
        &self.lines
    }

    pub fn issues(&self) -> &[CostFactIssue] {
        &self.issues
    }

    fn validate(&self) -> Result<(), CostFactDetailError> {
        if let Some(context) = &self.context {
            context.validate()?;
        }
        for (ordinal, line) in self.lines.iter().enumerate() {
            line.validate()?;
            if usize::try_from(line.ordinal).ok() != Some(ordinal) {
                return Err(CostFactDetailError::InvalidOrdinal);
            }
        }
        for (ordinal, issue) in self.issues.iter().enumerate() {
            if usize::try_from(issue.ordinal).ok() != Some(ordinal) {
                return Err(CostFactDetailError::InvalidOrdinal);
            }
            CostFactIssue::try_new(
                issue.ordinal,
                issue.code,
                issue.meter,
                issue.price_profile,
                issue.band_ordinal,
                issue.price_item_ordinal,
                issue.safe_message.clone(),
            )?;
        }
        match (&self.context, &self.selected_band, self.adjustment_math) {
            (Some(context), Some(selected), Some(math))
                if context.state == RatingContextState::Resolved =>
            {
                validate_selected_band(context, selected, &self.lines, &self.issues)?;
                let expected_factor = context
                    .adjustment
                    .map_or(DEFAULT_ADJUSTMENT_FACTOR_PPM, |adjustment| {
                        adjustment.factor_ppm
                    });
                if math.factor_ppm != expected_factor
                    || math.unadjusted_subtotal_picos
                        != checked_line_sum(&self.lines, |line| line.unadjusted_amount_picos)?
                    || math.adjusted_subtotal_picos
                        != checked_line_sum(&self.lines, |line| line.amount_picos)?
                {
                    return Err(CostFactDetailError::InvalidAdjustmentMath);
                }
            }
            (Some(context), None, None) if context.state != RatingContextState::Resolved => {
                if !self.lines.is_empty()
                    || self
                        .issues
                        .iter()
                        .any(|issue| issue.price_profile.is_some())
                {
                    return Err(CostFactDetailError::InvalidSelectedBand);
                }
            }
            (None, None, None) if self.lines.is_empty() && self.issues.is_empty() => {}
            _ => return Err(CostFactDetailError::InvalidDetail),
        }
        Ok(())
    }
}

impl EncodedCostFactDetailV2 {
    pub fn payload(&self) -> &str {
        &self.payload
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
}

impl StoredCostFactV2 {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        schema_version: u16,
        engine_version: u16,
        billing_mode: BillingMode,
        non_billable_reason: Option<CostNonBillableReason>,
        status: RatingStatus,
        calculated: Option<MoneyPicos>,
        known_subtotal: Option<MoneyPicos>,
        detail: CostFactDetailV2,
        input_fingerprint: RatingFingerprint,
    ) -> Result<Self, CostFactDetailError> {
        if schema_version != super::COST_FACT_SCHEMA_VERSION
            || engine_version != super::RATING_ENGINE_VERSION
        {
            return Err(CostFactDetailError::UnsupportedFactVersion {
                schema_version,
                engine_version,
            });
        }
        validate_stored_shape(
            billing_mode,
            non_billable_reason,
            status,
            calculated.as_ref(),
            known_subtotal.as_ref(),
            &detail,
        )?;
        Ok(Self {
            schema_version,
            engine_version,
            billing_mode,
            non_billable_reason,
            status,
            context: detail.context,
            calculated,
            known_subtotal,
            selected_band: detail.selected_band,
            adjustment_math: detail.adjustment_math,
            lines: detail.lines,
            issues: detail.issues,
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
    pub fn context(&self) -> Option<&CostFactContextV2> {
        self.context.as_ref()
    }
    pub fn calculated(&self) -> Option<&MoneyPicos> {
        self.calculated.as_ref()
    }
    pub fn known_subtotal(&self) -> Option<&MoneyPicos> {
        self.known_subtotal.as_ref()
    }
    pub fn selected_band(&self) -> Option<&SelectedBandV1> {
        self.selected_band.as_ref()
    }
    pub const fn adjustment_math(&self) -> Option<AdjustmentMathV1> {
        self.adjustment_math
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

pub fn encode_cost_fact_detail(
    fact: &CostFactDraft,
) -> Result<EncodedCostFactDetailV2, CostFactDetailError> {
    let detail = CostFactDetailV2::try_from_fact(fact)?;
    let bounded = BoundedPayload::try_encode(PayloadKind::CostFactDetail, &detail)?;
    let digest = ContentDigest::compute(
        COST_FACT_DETAIL_DIGEST_DOMAIN,
        COST_FACT_DETAIL_SCHEMA_VERSION_V2,
        bounded.canonical(),
    )?;
    let payload = String::from_utf8(bounded.canonical_bytes().to_vec())
        .map_err(|_| CostFactDetailError::InvalidDetail)?;
    Ok(EncodedCostFactDetailV2 { payload, digest })
}

pub fn decode_cost_fact_detail(
    schema_version: u32,
    payload: &str,
    digest: ContentDigest,
) -> Result<CostFactDetailV2, CostFactDetailError> {
    if schema_version != COST_FACT_DETAIL_SCHEMA_VERSION_V2 {
        return Err(CostFactDetailError::UnsupportedSchemaVersion(
            schema_version,
        ));
    }
    let bounded = BoundedPayload::try_from_json(PayloadKind::CostFactDetail, payload.as_bytes())?;
    if bounded.canonical_bytes() != payload.as_bytes() {
        return Err(CostFactDetailError::NonCanonical);
    }
    let expected = ContentDigest::compute(
        COST_FACT_DETAIL_DIGEST_DOMAIN,
        COST_FACT_DETAIL_SCHEMA_VERSION_V2,
        bounded.canonical(),
    )?;
    if expected != digest {
        return Err(CostFactDetailError::DigestMismatch);
    }
    let detail: CostFactDetailV2 =
        serde_json::from_slice(bounded.canonical_bytes()).map_err(CostFactDetailError::Decode)?;
    detail.validate()?;
    Ok(detail)
}

fn selected_band_from_fact(
    fact: &CostFactDraft,
    context: &RatingContextSnapshot,
) -> Result<SelectedBandV1, CostFactDetailError> {
    let reference = fact
        .lines()
        .first()
        .map(|line| (line.price_profile, line.band_ordinal))
        .or_else(|| {
            fact.issues()
                .iter()
                .find_map(|issue| Some((issue.price_profile?, issue.band_ordinal?)))
        })
        .ok_or(CostFactDetailError::MissingSelectedBand)?;
    if Some(reference.0) != context.selected_profile() || reference.1 < 0 {
        return Err(CostFactDetailError::InvalidSelectedBand);
    }
    let profile = context
        .price_profile()
        .ok_or(CostFactDetailError::MissingSelectedBand)?;
    let band = if reference.1 == 0 {
        &profile.base
    } else {
        profile
            .tiers
            .get(usize::try_from(reference.1 - 1).unwrap())
            .ok_or(CostFactDetailError::InvalidSelectedBand)?
    };
    Ok(SelectedBandV1 {
        profile: reference.0,
        band_ordinal: reference.1,
        band: band.clone(),
    })
}

fn validate_selected_band(
    context: &CostFactContextV2,
    selected: &SelectedBandV1,
    lines: &[CostFactLine],
    issues: &[CostFactIssue],
) -> Result<(), CostFactDetailError> {
    if Some(selected.profile) != context.selected_profile
        || selected.band_ordinal < 0
        || (selected.band_ordinal == 0) != (selected.band.min_total_input_tokens == 0)
    {
        return Err(CostFactDetailError::InvalidSelectedBand);
    }
    let version = context
        .version
        .as_ref()
        .ok_or(CostFactDetailError::InvalidContext)?;
    let mut validation_band = selected.band.clone();
    validation_band.min_total_input_tokens = 0;
    ValidatedPricingPayloadV1::try_new(
        version.model_kind,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: validation_band,
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .map_err(|_| CostFactDetailError::InvalidSelectedBand)?;
    let factor_ppm = context
        .adjustment
        .map_or(DEFAULT_ADJUSTMENT_FACTOR_PPM, |adjustment| {
            adjustment.factor_ppm
        });
    if lines
        .windows(2)
        .any(|pair| pair[0].price_item_ordinal >= pair[1].price_item_ordinal)
    {
        return Err(CostFactDetailError::InvalidSelectedBand);
    }
    for line in lines {
        let item = selected
            .band
            .items
            .get(usize::try_from(line.price_item_ordinal).unwrap())
            .ok_or(CostFactDetailError::InvalidSelectedBand)?;
        if line.price_profile != selected.profile
            || line.band_ordinal != selected.band_ordinal
            || line.band_min_total_input_tokens != selected.band.min_total_input_tokens
            || line.meter != item.meter
            || line.quoted_amount_picos != item.amount_picos
            || line.pricing_quantity != item.pricing_quantity
            || line.charge_trigger != item.charge_trigger
            || line.adjustment_factor_ppm != factor_ppm
        {
            return Err(CostFactDetailError::InvalidSelectedBand);
        }
        let usage_quantity = line
            .usage_quantity
            .ok_or(CostFactDetailError::InvalidLineMath)?;
        let charged_quantity = if line.trigger_matched == Some(false) {
            0
        } else {
            usage_quantity
        };
        let (unadjusted, adjusted) = calculate_line_amounts(
            charged_quantity,
            item.amount_picos,
            item.pricing_quantity,
            factor_ppm,
        )
        .ok_or(CostFactDetailError::AmountOverflow)?;
        if line.unadjusted_amount_picos != unadjusted || line.amount_picos != adjusted {
            return Err(CostFactDetailError::InvalidLineMath);
        }
    }
    for issue in issues.iter().filter(|issue| issue.price_profile.is_some()) {
        let item_ordinal = issue
            .price_item_ordinal
            .and_then(|ordinal| usize::try_from(ordinal).ok())
            .ok_or(CostFactDetailError::InvalidSelectedBand)?;
        let item = selected
            .band
            .items
            .get(item_ordinal)
            .ok_or(CostFactDetailError::InvalidSelectedBand)?;
        if issue.price_profile != Some(selected.profile)
            || issue.band_ordinal != Some(selected.band_ordinal)
            || issue.meter.is_some_and(|meter| meter != item.meter)
        {
            return Err(CostFactDetailError::InvalidSelectedBand);
        }
    }
    Ok(())
}

fn calculate_line_amounts(
    usage_quantity: i64,
    quoted_amount_picos: i64,
    pricing_quantity: i64,
    factor_ppm: i64,
) -> Option<(i64, i64)> {
    let raw = i128::from(usage_quantity).checked_mul(i128::from(quoted_amount_picos))?;
    let round = |numerator: i128, denominator: i128| {
        numerator
            .checked_add(denominator / 2)
            .map(|value| value / denominator)
    };
    let unadjusted = round(raw, i128::from(pricing_quantity))?;
    let adjusted = round(
        raw.checked_mul(i128::from(factor_ppm))?,
        i128::from(pricing_quantity).checked_mul(i128::from(DEFAULT_ADJUSTMENT_FACTOR_PPM))?,
    )?;
    Some((
        i64::try_from(unadjusted).ok()?,
        i64::try_from(adjusted).ok()?,
    ))
}

fn validate_stored_shape(
    billing_mode: BillingMode,
    non_billable_reason: Option<CostNonBillableReason>,
    status: RatingStatus,
    calculated: Option<&MoneyPicos>,
    known_subtotal: Option<&MoneyPicos>,
    detail: &CostFactDetailV2,
) -> Result<(), CostFactDetailError> {
    let billing_ok = matches!(
        (billing_mode, status, non_billable_reason),
        (
            BillingMode::Free,
            RatingStatus::NotBillable,
            Some(CostNonBillableReason::ModelFree)
        ) | (
            BillingMode::Metered,
            RatingStatus::NotBillable,
            Some(CostNonBillableReason::CountTokens)
        )
    ) || (billing_mode == BillingMode::Metered
        && status != RatingStatus::NotBillable
        && non_billable_reason.is_none());
    let amounts_ok = match status {
        RatingStatus::Rated => calculated.is_some() && known_subtotal.is_none(),
        RatingStatus::PartiallyRated => calculated.is_none() && known_subtotal.is_some(),
        RatingStatus::Unrated | RatingStatus::NotBillable => {
            calculated.is_none() && known_subtotal.is_none()
        }
        RatingStatus::RatingFailed => calculated.is_none(),
    };
    if !billing_ok || !amounts_ok {
        return Err(CostFactDetailError::InvalidStoredShape);
    }
    if status == RatingStatus::NotBillable {
        if detail.context.is_some()
            || detail.selected_band.is_some()
            || detail.adjustment_math.is_some()
            || !detail.lines.is_empty()
            || !detail.issues.is_empty()
        {
            return Err(CostFactDetailError::InvalidStoredShape);
        }
        return Ok(());
    }
    let context = detail
        .context
        .as_ref()
        .ok_or(CostFactDetailError::InvalidStoredShape)?;
    if matches!(status, RatingStatus::Rated | RatingStatus::PartiallyRated)
        && context.state != RatingContextState::Resolved
        || status == RatingStatus::Rated && !detail.issues.is_empty()
        || status == RatingStatus::Unrated && !detail.lines.is_empty()
    {
        return Err(CostFactDetailError::InvalidStoredShape);
    }
    let currency = context.version.as_ref().map(|version| &version.currency);
    if calculated.is_some_and(|money| Some(&money.currency) != currency)
        || known_subtotal.is_some_and(|money| Some(&money.currency) != currency)
        || detail
            .lines
            .iter()
            .any(|line| Some(&line.currency) != currency)
    {
        return Err(CostFactDetailError::InvalidStoredShape);
    }
    let line_sum = checked_line_sum(&detail.lines, |line| line.amount_picos)?;
    if calculated.is_some_and(|money| money.amount_picos != line_sum)
        || known_subtotal.is_some_and(|money| money.amount_picos != line_sum)
        || status == RatingStatus::RatingFailed
            && !detail.lines.is_empty()
            && known_subtotal.is_none()
    {
        return Err(CostFactDetailError::InvalidStoredShape);
    }
    Ok(())
}

fn checked_line_sum(
    lines: &[CostFactLine],
    value: impl Fn(&CostFactLine) -> i64,
) -> Result<i64, CostFactDetailError> {
    lines.iter().try_fold(0_i64, |subtotal, line| {
        subtotal
            .checked_add(value(line))
            .ok_or(CostFactDetailError::AmountOverflow)
    })
}

#[derive(Debug, Error)]
pub enum CostFactDetailError {
    #[error("unsupported CostFact detail schema version {0}")]
    UnsupportedSchemaVersion(u32),
    #[error(
        "unsupported current CostFact schema/engine versions {schema_version}/{engine_version}"
    )]
    UnsupportedFactVersion {
        schema_version: u16,
        engine_version: u16,
    },
    #[error("CostFact detail is not canonical JSON")]
    NonCanonical,
    #[error("CostFact detail digest mismatch")]
    DigestMismatch,
    #[error("CostFact detail has invalid ordered values")]
    InvalidOrdinal,
    #[error("resolved CostFact detail has no selected Band")]
    MissingSelectedBand,
    #[error("CostFact detail selected Band or price reference is inconsistent")]
    InvalidSelectedBand,
    #[error("CostFact detail adjustment arithmetic is inconsistent")]
    InvalidAdjustmentMath,
    #[error("CostFact detail Line arithmetic is inconsistent")]
    InvalidLineMath,
    #[error("CostFact detail context is inconsistent")]
    InvalidContext,
    #[error("CostFact detail amount overflow")]
    AmountOverflow,
    #[error("CostFact hot fields and detail shape are inconsistent")]
    InvalidStoredShape,
    #[error("CostFact detail is invalid")]
    InvalidDetail,
    #[error(transparent)]
    Payload(#[from] BoundedPayloadError),
    #[error(transparent)]
    Digest(#[from] ContentDigestError),
    #[error("CostFact detail JSON decode failed")]
    Decode(#[source] serde_json::Error),
    #[error(transparent)]
    Fact(#[from] CostFactValidationError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::MAX_COST_FACT_DETAIL_BYTES;

    fn not_billable() -> CostFactDraft {
        CostFactDraft::try_new_with_billing(
            BillingMode::Free,
            Some(CostNonBillableReason::ModelFree),
            RatingStatus::NotBillable,
            None,
            None,
            None,
            vec![],
            vec![],
            RatingFingerprint::from_bytes([7; 32]),
        )
        .unwrap()
    }

    #[test]
    fn canonical_detail_round_trips_and_detects_tampering() {
        let encoded = encode_cost_fact_detail(&not_billable()).unwrap();
        let decoded = decode_cost_fact_detail(
            COST_FACT_DETAIL_SCHEMA_VERSION_V2,
            encoded.payload(),
            encoded.digest(),
        )
        .unwrap();
        assert!(decoded.context().is_none());
        assert!(decoded.lines().is_empty());
        assert!(matches!(
            decode_cost_fact_detail(
                COST_FACT_DETAIL_SCHEMA_VERSION_V2,
                encoded.payload(),
                ContentDigest::try_from_slice(&[0; 32]).unwrap(),
            ),
            Err(CostFactDetailError::DigestMismatch)
        ));
        let unknown = format!(
            "{},\"unknown\":true}}",
            encoded.payload().strip_suffix('}').unwrap()
        );
        let bounded =
            BoundedPayload::try_from_json(PayloadKind::CostFactDetail, unknown.as_bytes()).unwrap();
        let digest = ContentDigest::compute(
            COST_FACT_DETAIL_DIGEST_DOMAIN,
            COST_FACT_DETAIL_SCHEMA_VERSION_V2,
            bounded.canonical(),
        )
        .unwrap();
        assert!(
            decode_cost_fact_detail(COST_FACT_DETAIL_SCHEMA_VERSION_V2, &unknown, digest).is_err()
        );
    }

    #[test]
    fn current_stored_facts_cannot_admit_historical_or_unknown_versions() {
        let fact = not_billable();
        let detail = CostFactDetailV2::try_from_fact(&fact).unwrap();
        let stored = |schema_version, engine_version| {
            StoredCostFactV2::try_new(
                schema_version,
                engine_version,
                BillingMode::Free,
                Some(CostNonBillableReason::ModelFree),
                RatingStatus::NotBillable,
                None,
                None,
                detail.clone(),
                fact.input_fingerprint(),
            )
        };
        assert!(stored(3, 3).is_ok());
        for (schema, engine) in [(2, 2), (2, 3), (3, 2), (0, 3), (3, 0), (4, 3), (3, 4)] {
            assert!(
                matches!(stored(schema, engine), Err(CostFactDetailError::UnsupportedFactVersion { schema_version, engine_version }) if schema_version == schema && engine_version == engine)
            );
        }
    }

    #[test]
    fn rejects_one_payload_just_over_the_fixed_limit() {
        let oversized = format!("\"{}\"", "x".repeat(MAX_COST_FACT_DETAIL_BYTES));
        assert_eq!(oversized.len(), MAX_COST_FACT_DETAIL_BYTES + 2);
        assert!(matches!(
            decode_cost_fact_detail(
                COST_FACT_DETAIL_SCHEMA_VERSION_V2,
                &oversized,
                ContentDigest::try_from_slice(&[0; 32]).unwrap(),
            ),
            Err(CostFactDetailError::Payload(_))
        ));
    }

    #[test]
    fn channel_detail_v2_has_its_own_canonical_and_rejects_old_source_shape() {
        let context = RatingContextSnapshot::try_new(
            2_000,
            super::super::test_support::channel_identity(ModelKind::Chat),
            None,
            None,
            None,
            RatingContextState::MissingBinding,
        )
        .unwrap();
        let fact = CostFactDraft::try_new(
            RatingStatus::Unrated,
            Some(context.clone()),
            None,
            None,
            vec![],
            vec![],
            RatingFingerprint::from_bytes([7; 32]),
        )
        .unwrap();
        let encoded = encode_cost_fact_detail(&fact).unwrap();
        assert_eq!(
            encoded.payload(),
            include_str!("fixtures/channel_cost_detail_v2.json").trim_end()
        );
        let decoded = decode_cost_fact_detail(
            COST_FACT_DETAIL_SCHEMA_VERSION_V2,
            encoded.payload(),
            encoded.digest(),
        )
        .unwrap();
        assert_eq!(
            decoded.context().unwrap().channel_api,
            context.channel_api()
        );
        assert_eq!(
            decoded.context().unwrap().schema_version,
            RATING_CONTEXT_SCHEMA_VERSION
        );
        assert!(matches!(
            decode_cost_fact_detail(1, encoded.payload(), encoded.digest()),
            Err(CostFactDetailError::UnsupportedSchemaVersion(1))
        ));
        let baseline: serde_json::Value = serde_json::from_str(encoded.payload()).unwrap();
        for field in ["source_id", "upstream_source_id", "source_version_id"] {
            let mut invalid = baseline.clone();
            invalid["context"][field] = serde_json::json!(3);
            let bounded =
                BoundedPayload::try_encode(PayloadKind::CostFactDetail, &invalid).unwrap();
            let digest = ContentDigest::compute(
                COST_FACT_DETAIL_DIGEST_DOMAIN,
                COST_FACT_DETAIL_SCHEMA_VERSION_V2,
                bounded.canonical(),
            )
            .unwrap();
            let payload = std::str::from_utf8(bounded.canonical_bytes()).unwrap();
            assert!(matches!(
                decode_cost_fact_detail(COST_FACT_DETAIL_SCHEMA_VERSION_V2, payload, digest),
                Err(CostFactDetailError::Decode(_))
            ));
        }
        let mut invalid = baseline;
        invalid["context"]["schema_version"] = serde_json::json!(1);
        let bounded = BoundedPayload::try_encode(PayloadKind::CostFactDetail, &invalid).unwrap();
        let digest = ContentDigest::compute(
            COST_FACT_DETAIL_DIGEST_DOMAIN,
            COST_FACT_DETAIL_SCHEMA_VERSION_V2,
            bounded.canonical(),
        )
        .unwrap();
        assert!(matches!(
            decode_cost_fact_detail(
                COST_FACT_DETAIL_SCHEMA_VERSION_V2,
                std::str::from_utf8(bounded.canonical_bytes()).unwrap(),
                digest
            ),
            Err(CostFactDetailError::InvalidContext)
        ));
    }
}
