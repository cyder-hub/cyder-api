use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::usage::UsageIssueReason;

pub use crate::payload::MAX_DIAGNOSTIC_PAYLOAD_BYTES;

pub const DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3: u16 = 3;
pub const MAX_DIAGNOSTIC_EVENTS_V3: usize = 128;
pub const MAX_DIAGNOSTIC_SUMMARY_BYTES_V1: usize = 512;
pub const MAX_DIAGNOSTIC_TEXT_BYTES_V1: usize = 1024;
pub(crate) const MAX_CORE_DIAGNOSTIC_EVENTS_V3: usize = 4;
pub(crate) const MAX_PATCH_EVALUATION_EVENTS_V3: usize = 1;
pub(crate) const MAX_PATCH_LAYER_EVENTS_V3: usize = 4;
pub(crate) const MAX_PATCH_DETAIL_EVENTS_V3: usize = 44;
pub(crate) const MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3: usize = 32;
pub(crate) const MAX_TRANSFORM_EVENTS_PER_SEGMENT_V3: usize = 34;
pub(crate) const MAX_TRANSFORM_SEGMENTS_V3: usize = 2;
pub(crate) const MAX_TRANSFORM_EVENTS_V3: usize = 66;
pub(crate) const MAX_USAGE_EVENTS_V3: usize = UsageIssueReason::ALL.len();

pub(super) const MAX_RECORDED_DECISION_EVENTS_V3: usize = MAX_DIAGNOSTIC_EVENTS_V3 - 1;
const _: () = assert!(
    MAX_CORE_DIAGNOSTIC_EVENTS_V3
        + MAX_PATCH_EVALUATION_EVENTS_V3
        + MAX_PATCH_LAYER_EVENTS_V3
        + MAX_PATCH_DETAIL_EVENTS_V3
        + MAX_TRANSFORM_EVENTS_V3
        + MAX_USAGE_EVENTS_V3
        + 1
        <= MAX_DIAGNOSTIC_EVENTS_V3
);
const _: [(); MAX_TRANSFORM_EVENTS_V3] =
    [(); MAX_TRANSFORM_SEGMENTS_V3 * (MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3 + 1)];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid diagnostic field `{field}`: {reason}")]
pub struct DiagnosticValidationError {
    pub field: &'static str,
    pub reason: &'static str,
}

pub(super) fn invalid(field: &'static str, reason: &'static str) -> DiagnosticValidationError {
    DiagnosticValidationError { field, reason }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticTextV1 {
    value: String,
    truncated: bool,
    original_bytes: usize,
}

impl DiagnosticTextV1 {
    pub fn new(value: &str) -> Self {
        Self::with_limit(value, MAX_DIAGNOSTIC_TEXT_BYTES_V1)
    }

    fn with_limit(value: &str, limit: usize) -> Self {
        let original_bytes = value.len();
        if original_bytes <= limit {
            return Self {
                value: value.to_string(),
                truncated: false,
                original_bytes,
            };
        }

        let mut boundary = limit;
        while !value.is_char_boundary(boundary) {
            boundary -= 1;
        }
        Self {
            value: value[..boundary].to_string(),
            truncated: true,
            original_bytes,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub const fn truncated(&self) -> bool {
        self.truncated
    }

    pub const fn original_bytes(&self) -> usize {
        self.original_bytes
    }

    pub fn try_from_persisted_parts(
        value: String,
        truncated: bool,
        original_bytes: usize,
    ) -> Result<Self, DiagnosticValidationError> {
        let value_bytes = value.len();
        if value_bytes > MAX_DIAGNOSTIC_TEXT_BYTES_V1 {
            return Err(invalid(
                "diagnostic_text.value",
                "exceeds the persisted byte limit",
            ));
        }
        if (!truncated && original_bytes != value_bytes)
            || (truncated
                && (original_bytes <= MAX_DIAGNOSTIC_TEXT_BYTES_V1
                    || value_bytes < MAX_DIAGNOSTIC_TEXT_BYTES_V1.saturating_sub(3)))
        {
            return Err(invalid(
                "diagnostic_text.metadata",
                "does not describe canonical UTF-8 truncation",
            ));
        }
        Ok(Self {
            value,
            truncated,
            original_bytes,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticSummaryV1(DiagnosticTextV1);

impl DiagnosticSummaryV1 {
    pub(super) fn from_template(value: String) -> Self {
        Self(DiagnosticTextV1::with_limit(
            &value,
            MAX_DIAGNOSTIC_SUMMARY_BYTES_V1,
        ))
    }

    pub fn value(&self) -> &str {
        self.0.value()
    }

    pub const fn truncated(&self) -> bool {
        self.0.truncated()
    }

    pub const fn original_bytes(&self) -> usize {
        self.0.original_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticScopeV3 {
    Source,
    ApiKeyAcl,
    ApiKeyGovernance,
    ProviderKey,
    RequestPatch,
    Transform,
    Usage,
    Billing,
    Evidence,
}

impl DiagnosticScopeV3 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "SOURCE",
            Self::ApiKeyAcl => "API_KEY_ACL",
            Self::ApiKeyGovernance => "API_KEY_GOVERNANCE",
            Self::ProviderKey => "PROVIDER_KEY",
            Self::RequestPatch => "REQUEST_PATCH",
            Self::Transform => "TRANSFORM",
            Self::Usage => "USAGE",
            Self::Billing => "BILLING",
            Self::Evidence => "EVIDENCE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticEventKindV3 {
    SourceSelected,
    SourceSelectionFailed,
    AclAllowed,
    AclDenied,
    GovernanceAdmitted,
    GovernanceRejected,
    GovernanceFailed,
    ProviderKeySelected,
    ProviderKeySelectionFailed,
    PatchEvaluated,
    PatchLayer,
    PatchRuleApplied,
    PatchRuleOverridden,
    PatchConflict,
    TransformSegmentSummarized,
    TransformIssueGrouped,
    UsageObservationDegraded,
    BillingDecision,
    CollectionTruncated,
}

impl DiagnosticEventKindV3 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SourceSelected => "SOURCE_SELECTED",
            Self::SourceSelectionFailed => "SOURCE_SELECTION_FAILED",
            Self::AclAllowed => "ACL_ALLOWED",
            Self::AclDenied => "ACL_DENIED",
            Self::GovernanceAdmitted => "GOVERNANCE_ADMITTED",
            Self::GovernanceRejected => "GOVERNANCE_REJECTED",
            Self::GovernanceFailed => "GOVERNANCE_FAILED",
            Self::ProviderKeySelected => "PROVIDER_KEY_SELECTED",
            Self::ProviderKeySelectionFailed => "PROVIDER_KEY_SELECTION_FAILED",
            Self::PatchEvaluated => "PATCH_EVALUATED",
            Self::PatchLayer => "PATCH_LAYER",
            Self::PatchRuleApplied => "PATCH_RULE_APPLIED",
            Self::PatchRuleOverridden => "PATCH_RULE_OVERRIDDEN",
            Self::PatchConflict => "PATCH_CONFLICT",
            Self::TransformSegmentSummarized => "TRANSFORM_SEGMENT_SUMMARIZED",
            Self::TransformIssueGrouped => "TRANSFORM_ISSUE_GROUPED",
            Self::UsageObservationDegraded => "USAGE_OBSERVATION_DEGRADED",
            Self::BillingDecision => "BILLING_DECISION",
            Self::CollectionTruncated => "COLLECTION_TRUNCATED",
        }
    }
}
