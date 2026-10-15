//! Current downstream credential identity and explicit historical fixtures.

mod acl;
mod entity;
mod governance;
#[cfg(any(test, feature = "test-support"))]
mod versioned;

pub use acl::{
    ApiKeyAclRule, ApiKeyAclRuleInput, ApiKeyAclValidationError, validate_acl_rule_input,
};
#[cfg(any(test, feature = "test-support"))]
pub use entity::HistoricalApiKey;
pub use entity::{
    ApiKey, ApiKeyAuthenticationState, classify_api_key_authentication,
    classify_api_key_authentication_snapshot, hash_api_key,
};
pub use governance::{
    ApiKeyGovernanceAdmissionError, ApiKeyGovernancePolicy, ApiKeyGovernanceSnapshot,
    ApiKeyQuotaRollup, ApiKeyQuotaRollupError, ApiKeyQuotaWindowKind, ApiKeyRequestLease,
};
pub use governance::{
    ApiKeyRollupBaseline, ApiKeyRuntimeState, day_bucket_start, minute_bucket_start,
    month_bucket_start, retry_after_to_next_day, retry_after_to_next_minute,
    retry_after_to_next_month,
};
#[cfg(any(test, feature = "test-support"))]
pub use versioned::*;
