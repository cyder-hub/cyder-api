use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{ContentDigest, ContentDigestError},
    cost::rating::{RatingContextState, SelectedPriceProfile},
    payload::{
        AnalysisMeasureBoundError, BoundedPayload, BoundedPayloadError, PayloadKind,
        validate_analysis_measure_bounds,
    },
    usage::UsageMeter,
};

pub const COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1: u32 = 1;
pub const COST_ANALYSIS_MEASURE_DETAIL_DIGEST_DOMAIN: &str = "cost_analysis.measure_detail";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisGapCodeV1 {
    RatingEvidenceMissing,
    UsageEvidenceMissing,
    MissingBinding,
    MissingEffectiveVersion,
    MissingUsage,
    MissingPrice,
    TierBasisUnavailable,
    Overflow,
    ContextResolutionFailed,
    InternalRatingFailure,
    ReportedCostMissing,
    ReportedCostInvalid,
    ReportedCurrencyMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPricingRuleRefV1 {
    pub profile: SelectedPriceProfile,
    pub band_ordinal: i16,
    pub item_ordinal: i16,
    pub meter: UsageMeter,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisGapV1 {
    pub code: CostAnalysisGapCodeV1,
    pub meter: Option<UsageMeter>,
    pub pricing_rule_ref: Option<CostAnalysisPricingRuleRefV1>,
    pub safe_message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisLocalContextV1 {
    pub context_state: RatingContextState,
    pub rate_card_id: Option<i64>,
    pub rate_card_version_id: Option<i64>,
    pub selected_price_profile: Option<SelectedPriceProfile>,
    pub pricing_adjustment_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisMeasureDetailV1 {
    pub local_context: Option<CostAnalysisLocalContextV1>,
    pub gaps: Vec<CostAnalysisGapV1>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedCostAnalysisMeasureDetailV1 {
    payload: String,
    digest: ContentDigest,
}

impl CostAnalysisPricingRuleRefV1 {
    fn validate(self) -> Result<(), CostAnalysisMeasureDetailError> {
        if self.band_ordinal < 0 || self.item_ordinal < 0 {
            return Err(CostAnalysisMeasureDetailError::InvalidPricingRuleReference);
        }
        Ok(())
    }
}

impl CostAnalysisLocalContextV1 {
    fn validate(self) -> Result<(), CostAnalysisMeasureDetailError> {
        if self.rate_card_id.is_some_and(|value| value <= 0)
            || self.rate_card_version_id.is_some_and(|value| value <= 0)
            || self.pricing_adjustment_id.is_some_and(|value| value <= 0)
        {
            return Err(CostAnalysisMeasureDetailError::InvalidLocalContext);
        }
        let valid = match self.context_state {
            RatingContextState::Resolved => {
                self.rate_card_id.is_some()
                    && self.rate_card_version_id.is_some()
                    && self.selected_price_profile.is_some()
            }
            RatingContextState::MissingBinding => {
                self.rate_card_id.is_none()
                    && self.rate_card_version_id.is_none()
                    && self.selected_price_profile.is_none()
                    && self.pricing_adjustment_id.is_none()
            }
            RatingContextState::MissingEffectiveVersion => {
                self.rate_card_id.is_some()
                    && self.rate_card_version_id.is_none()
                    && self.selected_price_profile.is_none()
                    && self.pricing_adjustment_id.is_none()
            }
            RatingContextState::ResolutionFailed => {
                self.rate_card_version_id.is_none()
                    && self.selected_price_profile.is_none()
                    && self.pricing_adjustment_id.is_none()
            }
        };
        if !valid {
            return Err(CostAnalysisMeasureDetailError::InvalidLocalContext);
        }
        Ok(())
    }
}

impl CostAnalysisMeasureDetailV1 {
    pub fn try_new(
        local_context: Option<CostAnalysisLocalContextV1>,
        gaps: Vec<CostAnalysisGapV1>,
    ) -> Result<Self, CostAnalysisMeasureDetailError> {
        let detail = Self {
            local_context,
            gaps,
        };
        detail.validate()?;
        Ok(detail)
    }

    fn validate(&self) -> Result<(), CostAnalysisMeasureDetailError> {
        validate_analysis_measure_bounds(self.gaps.len(), None)?;
        if let Some(context) = self.local_context {
            context.validate()?;
        }
        for gap in &self.gaps {
            validate_analysis_measure_bounds(self.gaps.len(), gap.safe_message.as_deref())?;
            if gap
                .safe_message
                .as_ref()
                .is_some_and(|message| message.is_empty() || message.chars().any(char::is_control))
            {
                return Err(CostAnalysisMeasureDetailError::InvalidSafeMessage);
            }
            if let Some(reference) = gap.pricing_rule_ref {
                reference.validate()?;
                if gap.meter != Some(reference.meter) {
                    return Err(CostAnalysisMeasureDetailError::InvalidPricingRuleReference);
                }
            }
        }
        Ok(())
    }
}

impl EncodedCostAnalysisMeasureDetailV1 {
    pub fn payload(&self) -> &str {
        &self.payload
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
}

pub fn encode_cost_analysis_measure_detail(
    detail: &CostAnalysisMeasureDetailV1,
) -> Result<EncodedCostAnalysisMeasureDetailV1, CostAnalysisMeasureDetailError> {
    detail.validate()?;
    let bounded = BoundedPayload::try_encode(PayloadKind::AnalysisMeasureDetail, detail)?;
    let digest = ContentDigest::compute(
        COST_ANALYSIS_MEASURE_DETAIL_DIGEST_DOMAIN,
        COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1,
        bounded.canonical(),
    )?;
    let payload = String::from_utf8(bounded.canonical_bytes().to_vec())
        .map_err(|_| CostAnalysisMeasureDetailError::InvalidUtf8)?;
    Ok(EncodedCostAnalysisMeasureDetailV1 { payload, digest })
}

pub fn decode_cost_analysis_measure_detail(
    schema_version: u32,
    payload: &str,
    digest: ContentDigest,
) -> Result<CostAnalysisMeasureDetailV1, CostAnalysisMeasureDetailError> {
    if schema_version != COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1 {
        return Err(CostAnalysisMeasureDetailError::UnsupportedSchemaVersion(
            schema_version,
        ));
    }
    let bounded =
        BoundedPayload::try_from_json(PayloadKind::AnalysisMeasureDetail, payload.as_bytes())?;
    if bounded.canonical_bytes() != payload.as_bytes() {
        return Err(CostAnalysisMeasureDetailError::NonCanonical);
    }
    let expected = ContentDigest::compute(
        COST_ANALYSIS_MEASURE_DETAIL_DIGEST_DOMAIN,
        COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1,
        bounded.canonical(),
    )?;
    if expected != digest {
        return Err(CostAnalysisMeasureDetailError::DigestMismatch);
    }
    let detail: CostAnalysisMeasureDetailV1 = serde_json::from_slice(bounded.canonical_bytes())?;
    detail.validate()?;
    Ok(detail)
}

#[derive(Debug, Error)]
pub enum CostAnalysisMeasureDetailError {
    #[error(transparent)]
    Bounds(#[from] AnalysisMeasureBoundError),
    #[error(transparent)]
    Payload(#[from] BoundedPayloadError),
    #[error(transparent)]
    Digest(#[from] ContentDigestError),
    #[error("unsupported cost analysis measure detail schema version {0}")]
    UnsupportedSchemaVersion(u32),
    #[error("cost analysis measure detail is not canonical JSON")]
    NonCanonical,
    #[error("cost analysis measure detail digest does not match its payload")]
    DigestMismatch,
    #[error("cost analysis measure detail is not UTF-8")]
    InvalidUtf8,
    #[error("cost analysis local context is invalid")]
    InvalidLocalContext,
    #[error("cost analysis pricing rule reference is invalid")]
    InvalidPricingRuleReference,
    #[error("cost analysis safe message is empty or contains control characters")]
    InvalidSafeMessage,
    #[error("cost analysis measure detail JSON cannot be decoded")]
    Decode(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gap(message: String) -> CostAnalysisGapV1 {
        CostAnalysisGapV1 {
            code: CostAnalysisGapCodeV1::MissingPrice,
            meter: Some(UsageMeter::TokenOutput),
            pricing_rule_ref: Some(CostAnalysisPricingRuleRefV1 {
                profile: SelectedPriceProfile::Standard,
                band_ordinal: 0,
                item_ordinal: 1,
                meter: UsageMeter::TokenOutput,
            }),
            safe_message: Some(message),
        }
    }

    #[test]
    fn canonical_detail_round_trips_with_domain_digest() {
        let detail = CostAnalysisMeasureDetailV1::try_new(
            Some(CostAnalysisLocalContextV1 {
                context_state: RatingContextState::Resolved,
                rate_card_id: Some(7),
                rate_card_version_id: Some(11),
                selected_price_profile: Some(SelectedPriceProfile::Standard),
                pricing_adjustment_id: None,
            }),
            vec![gap("price missing".into())],
        )
        .unwrap();
        let encoded = encode_cost_analysis_measure_detail(&detail).unwrap();
        assert_eq!(
            decode_cost_analysis_measure_detail(
                COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1,
                encoded.payload(),
                encoded.digest(),
            )
            .unwrap(),
            detail
        );
        assert!(matches!(
            decode_cost_analysis_measure_detail(
                COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1,
                encoded.payload(),
                ContentDigest::try_from_slice(&[9; 32]).unwrap(),
            ),
            Err(CostAnalysisMeasureDetailError::DigestMismatch)
        ));
    }

    #[test]
    fn detail_enforces_small_collection_and_message_bounds() {
        let too_many = vec![gap("safe".into()); crate::payload::MAX_ANALYSIS_GAPS + 1];
        assert!(matches!(
            CostAnalysisMeasureDetailV1::try_new(None, too_many),
            Err(CostAnalysisMeasureDetailError::Bounds(
                AnalysisMeasureBoundError::TooManyGaps
            ))
        ));
        assert!(matches!(
            CostAnalysisMeasureDetailV1::try_new(
                None,
                vec![gap(
                    "x".repeat(crate::payload::MAX_ANALYSIS_SAFE_MESSAGE_CHARS + 1)
                )],
            ),
            Err(CostAnalysisMeasureDetailError::Bounds(
                AnalysisMeasureBoundError::SafeMessageTooLong
            ))
        ));
    }

    #[test]
    fn context_and_rule_reference_shapes_are_closed() {
        assert!(
            CostAnalysisMeasureDetailV1::try_new(
                Some(CostAnalysisLocalContextV1 {
                    context_state: RatingContextState::Resolved,
                    rate_card_id: Some(1),
                    rate_card_version_id: None,
                    selected_price_profile: None,
                    pricing_adjustment_id: None,
                }),
                vec![],
            )
            .is_err()
        );

        let mut invalid = gap("safe".into());
        invalid.meter = Some(UsageMeter::TokenCacheRead);
        assert!(CostAnalysisMeasureDetailV1::try_new(None, vec![invalid]).is_err());
    }
}
