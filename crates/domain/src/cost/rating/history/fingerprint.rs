use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::usage::UsageFact;

use super::{RATING_ENGINE_VERSION, RatingContextSnapshot, RatingRequestOutcome};

pub const RATING_FINGERPRINT_SCHEMA_VERSION: u16 = 1;

pub use crate::cost::rating::common::{RatingFingerprint, RatingFingerprintError};

#[derive(Clone, Copy)]
pub struct RatingFingerprintInput<'a> {
    engine_version: u16,
    usage: Option<&'a UsageFact>,
    request_outcome: RatingRequestOutcome,
    context: Option<&'a RatingContextSnapshot>,
}

impl<'a> RatingFingerprintInput<'a> {
    pub fn for_current_engine(
        usage: Option<&'a UsageFact>,
        request_outcome: RatingRequestOutcome,
        context: Option<&'a RatingContextSnapshot>,
    ) -> Self {
        Self {
            engine_version: RATING_ENGINE_VERSION,
            usage,
            request_outcome,
            context,
        }
    }

    pub fn with_engine_version(
        engine_version: u16,
        usage: Option<&'a UsageFact>,
        request_outcome: RatingRequestOutcome,
        context: Option<&'a RatingContextSnapshot>,
    ) -> Result<Self, RatingFingerprintError> {
        if engine_version == 0 {
            return Err(RatingFingerprintError::InvalidEngineVersion);
        }
        Ok(Self {
            engine_version,
            usage,
            request_outcome,
            context,
        })
    }
}

#[derive(Serialize)]
struct CanonicalRatingInput<'a> {
    fingerprint_schema_version: u16,
    cost_fact_schema_version: u16,
    engine_version: u16,
    usage: Option<&'a UsageFact>,
    request_outcome: RatingRequestOutcome,
    context: Option<&'a RatingContextSnapshot>,
}

pub fn rating_input_fingerprint(
    input: RatingFingerprintInput<'_>,
) -> Result<RatingFingerprint, RatingFingerprintError> {
    let canonical = CanonicalRatingInput {
        fingerprint_schema_version: RATING_FINGERPRINT_SCHEMA_VERSION,
        cost_fact_schema_version: super::COST_FACT_SCHEMA_VERSION,
        engine_version: input.engine_version,
        usage: input.usage,
        request_outcome: input.request_outcome,
        context: input.context,
    };
    let encoded = serde_json::to_vec(&canonical).map_err(RatingFingerprintError::Serialize)?;
    Ok(RatingFingerprint::from_bytes(
        Sha256::digest(encoded).into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{
            rate_card::{
                CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingAdjustmentV1,
                PricingPayloadV1, ValidatedPricingPayloadV1,
            },
            rating::history::{
                PricingAdjustmentSnapshot, RateCardBindingSnapshot, RateCardVersionSnapshot,
                RatingContextState,
            },
        },
        enums::ModelKind,
        usage::{
            UsageEvidenceSource, UsageFinality, UsageMeter, UsageObservation, UsageProducerProfile,
        },
    };

    fn usage(output_tokens: i64) -> UsageFact {
        let profile = UsageProducerProfile::OpenAiGeneration;
        let mut observation = UsageObservation::dispatched(profile);
        for meter in [
            UsageMeter::TokenUncachedInput,
            UsageMeter::TokenCacheWrite,
            UsageMeter::TokenCacheRead,
            UsageMeter::ImageInputCount,
            UsageMeter::ImageOutputCount,
        ] {
            if profile.is_meter_applicable(meter) {
                observation
                    .observe_meter(meter, 0, UsageEvidenceSource::ProviderReported)
                    .unwrap();
            }
        }
        observation
            .observe_meter(
                UsageMeter::TokenOutput,
                output_tokens,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        for detail in crate::usage::UsageDetail::ALL {
            if profile.is_detail_applicable(detail) {
                observation
                    .observe_detail(detail, 0, UsageEvidenceSource::ProviderReported)
                    .unwrap();
            }
        }
        UsageFact::freeze(observation, UsageFinality::Final)
            .unwrap()
            .fact
    }

    fn context(adjustment_ppm: i64) -> RatingContextSnapshot {
        let validated = ValidatedPricingPayloadV1::try_new(
            ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: vec![PriceItemV1 {
                            meter: UsageMeter::TokenOutput,
                            amount_picos: 50,
                            pricing_quantity: 1,
                            charge_trigger: None,
                        }],
                    },
                    tiers: vec![],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let version = RateCardVersionSnapshot::try_new(
            10,
            11,
            1,
            ModelKind::Chat,
            CurrencyCode::parse("USD").unwrap(),
            1_000,
            validated,
        )
        .unwrap();
        let adjustment = PricingAdjustmentV1 {
            id: 20,
            model_id: 2,
            name: "test".to_string(),
            description: None,
            factor_ppm: adjustment_ppm,
            starts_at: 1_000,
            ends_at: 2_000,
            stopped_at: None,
            created_at: 900,
        };
        let adjustment = PricingAdjustmentSnapshot::try_new(&adjustment, 2, 1_500).unwrap();
        RatingContextSnapshot::try_new(
            1_500,
            1,
            2,
            3,
            Some(RateCardBindingSnapshot::try_new(2, 9, 10).unwrap()),
            Some(version),
            Some(adjustment),
            RatingContextState::Resolved,
        )
        .unwrap()
    }

    #[test]
    fn fingerprint_is_stable_canonical_sha256_and_round_trips_hex() {
        let usage = usage(7);
        let context = context(800_000);
        let input = RatingFingerprintInput::for_current_engine(
            Some(&usage),
            RatingRequestOutcome::Succeeded,
            Some(&context),
        );
        let first = rating_input_fingerprint(input).unwrap();
        let second = rating_input_fingerprint(input).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            first.as_hex(),
            "d0509724d2cce59478e0f784e55d31c458e2ae60835043a955f5b90f4d85bbee"
        );
        assert_eq!(first.as_hex().len(), 64);
        assert_eq!(
            RatingFingerprint::parse_hex(&first.as_hex()).unwrap(),
            first
        );
        assert!(RatingFingerprint::parse_hex(&first.as_hex().to_uppercase()).is_err());
    }

    #[test]
    fn fingerprint_changes_with_usage_context_rules_or_engine_but_not_outputs() {
        let usage_a = usage(7);
        let usage_b = usage(8);
        let context_a = context(800_000);
        let context_b = context(700_000);
        let fingerprint = |engine, usage, context| {
            rating_input_fingerprint(
                RatingFingerprintInput::with_engine_version(
                    engine,
                    Some(usage),
                    RatingRequestOutcome::Succeeded,
                    Some(context),
                )
                .unwrap(),
            )
            .unwrap()
        };
        let baseline = fingerprint(1, &usage_a, &context_a);
        assert_ne!(baseline, fingerprint(1, &usage_b, &context_a));
        assert_ne!(baseline, fingerprint(1, &usage_a, &context_b));
        assert_ne!(baseline, fingerprint(2, &usage_a, &context_a));
        assert_ne!(
            baseline,
            rating_input_fingerprint(RatingFingerprintInput::for_current_engine(
                Some(&usage_a),
                RatingRequestOutcome::Failed,
                Some(&context_a),
            ))
            .unwrap()
        );
    }
}
