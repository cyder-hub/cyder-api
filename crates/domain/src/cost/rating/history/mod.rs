//! Frozen R9 rating contracts for Evidence V11–V14 validation only.
//!
//! No current writer or request planner may select these contracts. Their schema,
//! engine, fingerprint, and detail versions must not follow current rating changes.

mod profiles;

#[cfg(test)]
mod boundary_tests {
    use std::any::TypeId;

    use super::*;

    #[test]
    fn historical_rating_versions_are_frozen_independently_of_current_versions() {
        assert_eq!(COST_FACT_SCHEMA_VERSION, 2);
        assert_eq!(RATING_ENGINE_VERSION, 2);
        assert_eq!(RATING_FINGERPRINT_SCHEMA_VERSION, 1);
        assert_eq!(COST_FACT_DETAIL_SCHEMA_VERSION_V1, 1);
        assert_eq!(REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1, 1);
    }

    #[test]
    fn historical_inputs_and_facts_are_not_current_writer_types() {
        assert_ne!(
            TypeId::of::<RatingContextSnapshot>(),
            TypeId::of::<crate::cost::rating::RatingContextSnapshot>()
        );
        assert_ne!(
            TypeId::of::<CostFactDraft>(),
            TypeId::of::<crate::cost::rating::CostFactDraft>()
        );
    }

    #[test]
    fn historical_reported_discriminator_keeps_json_and_binary_bytes() {
        for (profile, json, binary) in [
            (ReportedCostProfile::None, "\"NONE\"", vec![0]),
            (
                ReportedCostProfile::OpenrouterUsageCostUsd,
                "\"OPENROUTER_USAGE_COST_USD\"",
                vec![1],
            ),
        ] {
            assert_eq!(serde_json::to_string(&profile).unwrap(), json);
            assert_eq!(
                bincode::encode_to_vec(profile, bincode::config::standard()).unwrap(),
                binary
            );
        }
    }
}
mod detail;
mod engine;
mod fingerprint;
mod reported_payload;
mod types;

pub use crate::payload::{MAX_COST_FACT_DETAIL_BYTES, MAX_REPORTED_COST_PAYLOAD_BYTES};
pub use detail::{
    AdjustmentMathV1, COST_FACT_DETAIL_DIGEST_DOMAIN, COST_FACT_DETAIL_SCHEMA_VERSION_V1,
    CostFactAdjustmentV1, CostFactBindingV1, CostFactContextV1, CostFactDetailError,
    CostFactDetailV1, CostFactVersionV1, EncodedCostFactDetailV1, SelectedBandV1, StoredCostFactV1,
    decode_cost_fact_detail, encode_cost_fact_detail,
};
pub use engine::{RatingEngineError, RatingEngineInput, rate_cost_fact, rate_model_free_cost_fact};
pub use fingerprint::{
    RATING_FINGERPRINT_SCHEMA_VERSION, RatingFingerprint, RatingFingerprintError,
    RatingFingerprintInput, rating_input_fingerprint,
};
pub use reported_payload::{
    REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1, ReportedCostPayloadError,
    decode_reported_cost_evidence_payload, encode_reported_cost_evidence_payload,
};
pub use types::{
    COST_FACT_SCHEMA_VERSION, CostFactDraft, CostFactIssue, CostFactLine, CostFactValidationError,
    MAX_REPORTED_COST_DETAILS_BYTES, MAX_REPORTED_COST_ERROR_CODE_CHARS,
    MAX_REPORTED_COST_RAW_SCALAR_CHARS, MoneyPicos, OPENROUTER_REPORTED_COST_JSON_PATH,
    PricingAdjustmentSnapshot, RATING_ENGINE_VERSION, RateCardBindingSnapshot,
    RateCardVersionSnapshot, RatingContextSnapshot, RatingContextState, RatingIssueCode,
    RatingRequestOutcome, RatingStatus, ReportedCostDetails, ReportedCostEvidence,
    ReportedCostProfile, ReportedCostState, ReportedCostValidationError, ReportedUsdAmount,
    ReportedUsdAmountParseError, SelectedPriceProfile,
};
