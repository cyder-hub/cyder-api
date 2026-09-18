/// Frozen historical rating inputs; never accepted as current writer inputs.
pub mod history;

mod common;
mod detail;
mod engine;
mod fingerprint;
mod types;

pub use crate::payload::MAX_COST_FACT_DETAIL_BYTES;
pub use detail::{
    AdjustmentMathV1, COST_FACT_DETAIL_DIGEST_DOMAIN, COST_FACT_DETAIL_SCHEMA_VERSION_V2,
    CostFactAdjustmentV1, CostFactBindingV1, CostFactContextV2, CostFactDetailError,
    CostFactDetailV2, CostFactVersionV1, EncodedCostFactDetailV2, SelectedBandV1, StoredCostFactV2,
    decode_cost_fact_detail, encode_cost_fact_detail,
};
pub use engine::{RatingEngineError, RatingEngineInput, rate_cost_fact, rate_model_free_cost_fact};
pub use fingerprint::{
    RATING_FINGERPRINT_SCHEMA_VERSION, RatingFingerprint, RatingFingerprintError,
    RatingFingerprintInput, rating_input_fingerprint,
};
pub use types::{
    COST_FACT_SCHEMA_VERSION, CostFactDraft, CostFactIssue, CostFactLine, CostFactValidationError,
    MoneyPicos, PricingAdjustmentSnapshot, RATING_CONTEXT_SCHEMA_VERSION, RATING_ENGINE_VERSION,
    RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot, RatingContextState,
    RatingIssueCode, RatingRequestOutcome, RatingStatus, SelectedPriceProfile,
};

#[cfg(test)]
mod test_support;
