//! Downstream API key identity, ACL, quota, and runtime-governance contracts.

mod acl;
mod entity;
mod governance;
mod versioned;

pub use acl::{
    ApiKeyAclRule, ApiKeyAclRuleInput, ApiKeyAclValidationError, validate_acl_rule_input,
};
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
pub use versioned::*;
