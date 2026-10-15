use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, ContentDigestError},
    request_evidence::RequestRecordId,
};

use super::{RuleAction, RuleId, limits::*};

pub const SUMMARY_SCHEMA_VERSION: u32 = 1;
pub const SUMMARY_DIGEST_DOMAIN: &str = "request-sensitive-content-summary";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvaluationStatus {
    NotApplicable,
    NotEvaluated,
    Disabled,
    ProviderExcluded,
    Evaluated,
    Blocked,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureReason {
    #[serde(rename = "SENSITIVE_CONTENT_BLOCKED")]
    Blocked,
    #[serde(rename = "SENSITIVE_CONTENT_RULE_CONFLICT")]
    RuleConflict,
    #[serde(rename = "SENSITIVE_CONTENT_REPLACEMENT_COLLISION")]
    ReplacementCollision,
    #[serde(rename = "SENSITIVE_CONTENT_LIMIT_EXCEEDED")]
    LimitExceeded,
    #[serde(rename = "SENSITIVE_CONTENT_POLICY_UNAVAILABLE")]
    PolicyUnavailable,
    #[serde(rename = "SENSITIVE_CONTENT_BUSY")]
    Busy,
    #[serde(rename = "SENSITIVE_CONTENT_PROCESSING_FAILED")]
    ProcessingFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSummary {
    pub rule_id: RuleId,
    pub action: RuleAction,
    pub candidates: u64,
    pub replacements: u64,
}

/// Closed, safe fields only. Rule IDs cannot accept arbitrary labels or text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensitiveContentSummaryInputV1 {
    pub schema_version: u32,
    pub request_id: RequestRecordId,
    pub user_id: i64,
    pub provider_id: Option<i64>,
    pub policy_revision: Option<i64>,
    pub catalog_version: u32,
    pub status: EvaluationStatus,
    pub candidates: u64,
    pub replacements: u64,
    pub mappings: u64,
    pub restorations: u64,
    pub failure_reason: Option<FailureReason>,
    pub rules: Vec<RuleSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SensitiveContentSummaryV1 {
    #[serde(flatten)]
    input: SensitiveContentSummaryInputV1,
}

#[derive(Debug, Error)]
pub enum SummaryError {
    #[error("unsupported sensitive content summary version")]
    UnsupportedVersion,
    #[error("inconsistent sensitive content summary")]
    Inconsistent,
    #[error("sensitive content summary budget exceeded")]
    TooLarge,
    #[error("sensitive content summary is not canonical")]
    NonCanonical,
    #[error("sensitive content summary canonical encoding failed")]
    Canonical(#[from] CanonicalJsonError),
    #[error("sensitive content summary digest failed")]
    Digest(#[from] ContentDigestError),
}

impl SensitiveContentSummaryV1 {
    pub fn try_new(mut input: SensitiveContentSummaryInputV1) -> Result<Self, SummaryError> {
        if input.schema_version != SUMMARY_SCHEMA_VERSION || input.catalog_version == 0 {
            return Err(SummaryError::UnsupportedVersion);
        }
        RequestRecordId::parse(input.request_id.as_str())
            .map_err(|_| SummaryError::Inconsistent)?;
        if input.user_id <= 0
            || input.provider_id.is_some_and(|id| id <= 0)
            || input.policy_revision.is_some_and(|revision| revision < 0)
        {
            return Err(SummaryError::Inconsistent);
        }
        if input.rules.len() > MAX_SUMMARY_RULES
            || input.candidates > MAX_CANDIDATES as u64
            || input.mappings > MAX_MAPPINGS as u64
        {
            return Err(SummaryError::TooLarge);
        }
        let mut ids = BTreeSet::new();
        let mut candidates = 0_u64;
        let mut replacements = 0_u64;
        for rule in &input.rules {
            if !ids.insert(&rule.rule_id)
                || rule.replacements > rule.candidates
                || (rule.action == RuleAction::Block && rule.replacements != 0)
            {
                return Err(SummaryError::Inconsistent);
            }
            candidates = candidates
                .checked_add(rule.candidates)
                .ok_or(SummaryError::Inconsistent)?;
            replacements = replacements
                .checked_add(rule.replacements)
                .ok_or(SummaryError::Inconsistent)?;
        }
        if candidates != input.candidates
            || replacements != input.replacements
            || input.replacements > input.candidates
            || input.mappings > input.replacements
        {
            return Err(SummaryError::Inconsistent);
        }
        match input.status {
            EvaluationStatus::NotApplicable
            | EvaluationStatus::NotEvaluated
            | EvaluationStatus::Disabled
            | EvaluationStatus::ProviderExcluded => {
                if input.candidates != 0
                    || input.restorations != 0
                    || !input.rules.is_empty()
                    || input.failure_reason.is_some()
                {
                    return Err(SummaryError::Inconsistent);
                }
            }
            EvaluationStatus::Blocked => {
                if input.failure_reason != Some(FailureReason::Blocked)
                    || input.replacements != 0
                    || input.restorations != 0
                    || !input
                        .rules
                        .iter()
                        .any(|r| r.action == RuleAction::Block && r.candidates > 0)
                {
                    return Err(SummaryError::Inconsistent);
                }
            }
            EvaluationStatus::Evaluated => {
                if input.failure_reason.is_some() {
                    return Err(SummaryError::Inconsistent);
                }
            }
            EvaluationStatus::Failed => {
                if input.failure_reason.is_none() {
                    return Err(SummaryError::Inconsistent);
                }
            }
            EvaluationStatus::Cancelled => {}
        }
        input.rules.sort_by(|a, b| a.rule_id.cmp(&b.rule_id));
        let summary = Self { input };
        summary.canonical_payload()?;
        Ok(summary)
    }
    /// Only observed hits from a configured policy are retained. Zero-count
    /// evaluation values keep their existing codec, but are not persisted.
    pub fn has_rule_hits(&self) -> bool {
        self.input.candidates > 0 && self.input.policy_revision.is_some()
    }
    pub fn input(&self) -> &SensitiveContentSummaryInputV1 {
        &self.input
    }
    pub fn request_id(&self) -> &RequestRecordId {
        &self.input.request_id
    }
    pub fn schema_version(&self) -> u32 {
        self.input.schema_version
    }
    pub fn canonical_payload(&self) -> Result<String, SummaryError> {
        let bytes = codec().encode(self)?;
        String::from_utf8(bytes.into_vec()).map_err(|_| SummaryError::NonCanonical)
    }
    pub fn content_digest(&self) -> Result<ContentDigest, SummaryError> {
        Ok(ContentDigest::compute(
            SUMMARY_DIGEST_DOMAIN,
            self.input.schema_version,
            &codec().encode(self)?,
        )?)
    }
    pub fn decode(payload: &str) -> Result<Self, SummaryError> {
        if payload.len() > MAX_SUMMARY_BYTES {
            return Err(SummaryError::TooLarge);
        }
        let value = Self::try_new(codec().decode(payload.as_bytes())?)?;
        if value.canonical_payload()?.as_bytes() != payload.as_bytes() {
            return Err(SummaryError::NonCanonical);
        }
        Ok(value)
    }
}
fn codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_SUMMARY_BYTES, 32).expect("static summary codec limits")
}
