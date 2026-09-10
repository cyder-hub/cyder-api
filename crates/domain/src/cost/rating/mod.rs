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
