use crate::usage::observation::UsageIssueReason;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::payload::MAX_DIAGNOSTIC_PAYLOAD_BYTES;

pub const MAX_DIAGNOSTIC_EVENTS: usize = 128;
pub const MAX_DIAGNOSTIC_SUMMARY_BYTES: usize = 512;
pub const MAX_DIAGNOSTIC_TEXT_BYTES: usize = 1024;
pub(crate) const MAX_CORE_DIAGNOSTIC_EVENTS: usize = 3;
pub(crate) const MAX_PATCH_EVALUATION_EVENTS: usize = 1;
pub(crate) const MAX_PATCH_LAYER_EVENTS: usize = 4;
pub(crate) const MAX_PATCH_DETAIL_EVENTS: usize = 44;
pub(crate) const MAX_USAGE_EVENTS: usize = UsageIssueReason::ALL.len();

pub(super) const MAX_RECORDED_DECISION_EVENTS: usize = MAX_DIAGNOSTIC_EVENTS - 1;
const _: () = assert!(
    MAX_CORE_DIAGNOSTIC_EVENTS
        + MAX_PATCH_EVALUATION_EVENTS
        + MAX_PATCH_LAYER_EVENTS
        + MAX_PATCH_DETAIL_EVENTS
        + MAX_USAGE_EVENTS
        + 1
        <= MAX_DIAGNOSTIC_EVENTS
);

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
#[serde(try_from = "DiagnosticTextParts")]
pub struct DiagnosticText {
    value: String,
    truncated: bool,
    original_bytes: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiagnosticTextParts {
    value: String,
    truncated: bool,
    original_bytes: usize,
}

impl TryFrom<DiagnosticTextParts> for DiagnosticText {
    type Error = DiagnosticValidationError;

    fn try_from(parts: DiagnosticTextParts) -> Result<Self, Self::Error> {
        Self::try_from_persisted_parts(parts.value, parts.truncated, parts.original_bytes)
    }
}

impl DiagnosticText {
    pub fn new(value: &str) -> Self {
        Self::with_limit(value, MAX_DIAGNOSTIC_TEXT_BYTES)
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
        Self::try_from_parts_with_limit(value, truncated, original_bytes, MAX_DIAGNOSTIC_TEXT_BYTES)
    }

    fn try_from_parts_with_limit(
        value: String,
        truncated: bool,
        original_bytes: usize,
        limit: usize,
    ) -> Result<Self, DiagnosticValidationError> {
        let value_bytes = value.len();
        if value_bytes > limit {
            return Err(invalid(
                "diagnostic_text.value",
                "exceeds the persisted byte limit",
            ));
        }
        if (!truncated && original_bytes != value_bytes)
            || (truncated && (original_bytes <= limit || value_bytes < limit.saturating_sub(3)))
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
#[serde(try_from = "DiagnosticTextParts")]
pub struct DiagnosticSummary(DiagnosticText);

impl TryFrom<DiagnosticTextParts> for DiagnosticSummary {
    type Error = DiagnosticValidationError;

    fn try_from(parts: DiagnosticTextParts) -> Result<Self, Self::Error> {
        DiagnosticText::try_from_parts_with_limit(
            parts.value,
            parts.truncated,
            parts.original_bytes,
            MAX_DIAGNOSTIC_SUMMARY_BYTES,
        )
        .map(Self)
    }
}

impl DiagnosticSummary {
    pub(super) fn from_template(value: String) -> Self {
        Self(DiagnosticText::with_limit(
            &value,
            MAX_DIAGNOSTIC_SUMMARY_BYTES,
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
pub enum DiagnosticScope {
    ChannelApi,
    UserGovernance,
    ProviderKey,
    RequestPatch,
    Usage,
    Billing,
    Evidence,
}

impl DiagnosticScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChannelApi => "CHANNEL_API",
            Self::UserGovernance => "USER_GOVERNANCE",
            Self::ProviderKey => "PROVIDER_KEY",
            Self::RequestPatch => "REQUEST_PATCH",
            Self::Usage => "USAGE",
            Self::Billing => "BILLING",
            Self::Evidence => "EVIDENCE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticEventKind {
    ChannelApiSelected,
    ChannelApiPlanningFailed,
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
    UsageObservationDegraded,
    BillingDecision,
    CollectionTruncated,
}

impl DiagnosticEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChannelApiSelected => "CHANNEL_API_SELECTED",
            Self::ChannelApiPlanningFailed => "CHANNEL_API_PLANNING_FAILED",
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
            Self::UsageObservationDegraded => "USAGE_OBSERVATION_DEGRADED",
            Self::BillingDecision => "BILLING_DECISION",
            Self::CollectionTruncated => "COLLECTION_TRUNCATED",
        }
    }
}
