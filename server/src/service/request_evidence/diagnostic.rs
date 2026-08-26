use std::collections::BTreeSet;

use serde::Serialize;
use thiserror::Error;

use crate::{
    schema::enum_def::{
        DownstreamProtocol, ExecutionStage, RequestPatchOperation, RequestPatchPlacement,
    },
    service::transform::{
        TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
        TransformReasonCode, TransformSemanticUnit,
    },
    usage::{UsageFieldSet, UsageIssueReason},
};

use super::RequestRecordId;

pub(crate) const DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3: u16 = 3;
pub(crate) const MAX_DIAGNOSTIC_EVENTS_V3: usize = 128;
pub(crate) const MAX_DIAGNOSTIC_SUMMARY_BYTES_V1: usize = 512;
pub(crate) const MAX_DIAGNOSTIC_TEXT_BYTES_V1: usize = 1024;
pub(crate) const MAX_CORE_DIAGNOSTIC_EVENTS_V3: usize = 4;
pub(crate) const MAX_PATCH_EVALUATION_EVENTS_V3: usize = 1;
pub(crate) const MAX_PATCH_LAYER_EVENTS_V3: usize = 4;
pub(crate) const MAX_PATCH_DETAIL_EVENTS_V3: usize = 44;
pub(crate) const MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3: usize = 33;
pub(crate) const MAX_TRANSFORM_EVENTS_PER_SEGMENT_V3: usize = 34;
pub(crate) const MAX_TRANSFORM_SEGMENTS_V3: usize = 2;
pub(crate) const MAX_TRANSFORM_EVENTS_V3: usize = 68;
pub(crate) const MAX_USAGE_EVENTS_V3: usize = UsageIssueReason::ALL.len();

const MAX_RECORDED_DECISION_EVENTS_V3: usize = MAX_DIAGNOSTIC_EVENTS_V3 - 1;
const _: [(); MAX_DIAGNOSTIC_EVENTS_V3] = [(); MAX_CORE_DIAGNOSTIC_EVENTS_V3
    + MAX_PATCH_EVALUATION_EVENTS_V3
    + MAX_PATCH_LAYER_EVENTS_V3
    + MAX_PATCH_DETAIL_EVENTS_V3
    + MAX_TRANSFORM_EVENTS_V3
    + MAX_USAGE_EVENTS_V3
    + 1];
const _: [(); MAX_TRANSFORM_EVENTS_V3] =
    [(); MAX_TRANSFORM_SEGMENTS_V3 * (MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3 + 1)];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid diagnostic field `{field}`: {reason}")]
pub(crate) struct DiagnosticValidationError {
    pub(crate) field: &'static str,
    pub(crate) reason: &'static str,
}

fn invalid(field: &'static str, reason: &'static str) -> DiagnosticValidationError {
    DiagnosticValidationError { field, reason }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticTextV1 {
    value: String,
    truncated: bool,
    original_bytes: usize,
}

impl DiagnosticTextV1 {
    pub(crate) fn new(value: &str) -> Self {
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

    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    pub(crate) const fn truncated(&self) -> bool {
        self.truncated
    }

    pub(crate) const fn original_bytes(&self) -> usize {
        self.original_bytes
    }

    pub(crate) fn try_from_persisted_parts(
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticSummaryV1(DiagnosticTextV1);

impl DiagnosticSummaryV1 {
    fn from_template(value: String) -> Self {
        Self(DiagnosticTextV1::with_limit(
            &value,
            MAX_DIAGNOSTIC_SUMMARY_BYTES_V1,
        ))
    }

    pub(crate) fn value(&self) -> &str {
        self.0.value()
    }

    pub(crate) const fn truncated(&self) -> bool {
        self.0.truncated()
    }

    pub(crate) const fn original_bytes(&self) -> usize {
        self.0.original_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DiagnosticScopeV3 {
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
    pub(crate) const fn as_str(self) -> &'static str {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DiagnosticEventKindV3 {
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
    pub(crate) const fn as_str(self) -> &'static str {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SourceSelectionModeV1 {
    InheritAll,
    Explicit,
}

impl SourceSelectionModeV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InheritAll => "INHERIT_ALL",
            Self::Explicit => "EXPLICIT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SourceSelectionReasonV1 {
    ProtocolMatch,
    ProviderDefaultTransform,
    ModelDefaultTransform,
}

impl SourceSelectionReasonV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ProtocolMatch => "PROTOCOL_MATCH",
            Self::ProviderDefaultTransform => "PROVIDER_DEFAULT_TRANSFORM",
            Self::ModelDefaultTransform => "MODEL_DEFAULT_TRANSFORM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SourceSelectionFailureV1 {
    InvalidModeBindingState,
    BindingProviderMismatch,
    BindingSourceMissing,
    DuplicateSource,
    DuplicateDefault,
    ExplicitEmpty,
    NoEnabledSource,
    NoProtocolMatch,
    ProviderDefaultMissing,
    ProviderDefaultUnavailable,
    ModelDefaultMissing,
    ModelDefaultUnavailable,
}

impl SourceSelectionFailureV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidModeBindingState => "INVALID_MODE_BINDING_STATE",
            Self::BindingProviderMismatch => "BINDING_PROVIDER_MISMATCH",
            Self::BindingSourceMissing => "BINDING_SOURCE_MISSING",
            Self::DuplicateSource => "DUPLICATE_SOURCE",
            Self::DuplicateDefault => "DUPLICATE_DEFAULT",
            Self::ExplicitEmpty => "EXPLICIT_EMPTY",
            Self::NoEnabledSource => "NO_ENABLED_SOURCE",
            Self::NoProtocolMatch => "NO_PROTOCOL_MATCH",
            Self::ProviderDefaultMissing => "PROVIDER_DEFAULT_MISSING",
            Self::ProviderDefaultUnavailable => "PROVIDER_DEFAULT_UNAVAILABLE",
            Self::ModelDefaultMissing => "MODEL_DEFAULT_MISSING",
            Self::ModelDefaultUnavailable => "MODEL_DEFAULT_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SourceSelectedDetailV1 {
    pub(crate) mode: SourceSelectionModeV1,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) reason: SourceSelectionReasonV1,
    pub(crate) source_id: i64,
    pub(crate) total_count: u32,
    pub(crate) eligible_count: u32,
    pub(crate) protocol_match_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SourceSelectionFailedDetailV1 {
    pub(crate) mode: SourceSelectionModeV1,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) failure: SourceSelectionFailureV1,
    pub(crate) total_count: u32,
    pub(crate) eligible_count: u32,
    pub(crate) protocol_match_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AclDecisionOriginV1 {
    Rule,
    Default,
}

impl AclDecisionOriginV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "RULE",
            Self::Default => "DEFAULT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AclEffectV1 {
    Allow,
    Deny,
}

impl AclEffectV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Deny => "DENY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AclRuleScopeV1 {
    Provider,
    Model,
}

impl AclRuleScopeV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "PROVIDER",
            Self::Model => "MODEL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AclDecisionDetailV1 {
    pub(crate) origin: AclDecisionOriginV1,
    pub(crate) effect: AclEffectV1,
    pub(crate) rule_id: Option<i64>,
    pub(crate) rule_scope: Option<AclRuleScopeV1>,
}

impl AclDecisionDetailV1 {
    pub(crate) fn rule(rule_id: i64, rule_scope: AclRuleScopeV1, effect: AclEffectV1) -> Self {
        Self {
            origin: AclDecisionOriginV1::Rule,
            effect,
            rule_id: Some(rule_id),
            rule_scope: Some(rule_scope),
        }
    }

    pub(crate) fn default(effect: AclEffectV1) -> Self {
        Self {
            origin: AclDecisionOriginV1::Default,
            effect,
            rule_id: None,
            rule_scope: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum GovernanceDimensionV1 {
    Rpm,
    Concurrency,
    DailyRequests,
    DailyTokens,
    MonthlyTokens,
}

impl GovernanceDimensionV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Rpm => "RPM",
            Self::Concurrency => "CONCURRENCY",
            Self::DailyRequests => "DAILY_REQUESTS",
            Self::DailyTokens => "DAILY_TOKENS",
            Self::MonthlyTokens => "MONTHLY_TOKENS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum GovernanceFailureKindV1 {
    RuntimeStateUnavailable,
}

impl GovernanceFailureKindV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeStateUnavailable => "RUNTIME_STATE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GovernanceRejectedDetailV1 {
    pub(crate) dimension: GovernanceDimensionV1,
    pub(crate) limit: i64,
    pub(crate) observed: i64,
    pub(crate) retry_after_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GovernanceFailedDetailV1 {
    pub(crate) failure: GovernanceFailureKindV1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ProviderKeySelectionStrategyV1 {
    Queue,
    Random,
}

impl ProviderKeySelectionStrategyV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "QUEUE",
            Self::Random => "RANDOM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ProviderKeySelectionFailureV1 {
    NoEnabledKey,
    RuntimeStateUnavailable,
}

impl ProviderKeySelectionFailureV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NoEnabledKey => "NO_ENABLED_KEY",
            Self::RuntimeStateUnavailable => "RUNTIME_STATE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProviderKeySelectedDetailV1 {
    pub(crate) strategy: ProviderKeySelectionStrategyV1,
    pub(crate) eligible_count: u32,
    pub(crate) provider_key_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProviderKeySelectionFailedDetailV1 {
    pub(crate) strategy: ProviderKeySelectionStrategyV1,
    pub(crate) eligible_count: u32,
    pub(crate) failure: ProviderKeySelectionFailureV1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PatchVariantOriginV1 {
    SourceBase,
    ModelBase,
    SourceSuffix,
    ModelSuffix,
}

impl PatchVariantOriginV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::SourceBase => "SOURCE_BASE",
            Self::ModelBase => "MODEL_BASE",
            Self::SourceSuffix => "SOURCE_SUFFIX",
            Self::ModelSuffix => "MODEL_SUFFIX",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PatchEvaluationFailureKindV1 {
    Conflict,
    InvalidConfiguration,
}

impl PatchEvaluationFailureKindV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Conflict => "CONFLICT",
            Self::InvalidConfiguration => "INVALID_CONFIGURATION",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PatchLayerStatusV1 {
    Effective,
    Overridden,
    Conflicted,
    Masked,
    Dormant,
}

impl PatchLayerStatusV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Effective => "EFFECTIVE",
            Self::Overridden => "OVERRIDDEN",
            Self::Conflicted => "CONFLICTED",
            Self::Masked => "MASKED",
            Self::Dormant => "DORMANT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PatchTargetRelationV1 {
    Equal,
    LowerAncestorOfHigher,
    LowerDescendantOfHigher,
}

impl PatchTargetRelationV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "EQUAL",
            Self::LowerAncestorOfHigher => "LOWER_ANCESTOR_OF_HIGHER",
            Self::LowerDescendantOfHigher => "LOWER_DESCENDANT_OF_HIGHER",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PatchEvaluatedDetailV1 {
    pub(crate) source_id: i64,
    pub(crate) model_id: Option<i64>,
    pub(crate) suffix: Option<DiagnosticTextV1>,
    pub(crate) executable: bool,
    pub(crate) relevant_layer_count: u32,
    pub(crate) applied_count: u32,
    pub(crate) overridden_count: u32,
    pub(crate) conflict_count: u32,
    pub(crate) failure: Option<PatchEvaluationFailureKindV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PatchLayerDetailV1 {
    pub(crate) variant_id: i64,
    pub(crate) origin: PatchVariantOriginV1,
    pub(crate) status: PatchLayerStatusV1,
    pub(crate) rule_count: u32,
    pub(crate) enabled: bool,
    pub(crate) tombstone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PatchRuleAppliedDetailV1 {
    pub(crate) variant_id: i64,
    pub(crate) rule_id: i64,
    pub(crate) origin: PatchVariantOriginV1,
    pub(crate) placement: RequestPatchPlacement,
    pub(crate) target: DiagnosticTextV1,
    pub(crate) action: RequestPatchOperation,
    pub(crate) application_order: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PatchRuleOverriddenDetailV1 {
    pub(crate) variant_id: i64,
    pub(crate) rule_id: i64,
    pub(crate) origin: PatchVariantOriginV1,
    pub(crate) placement: RequestPatchPlacement,
    pub(crate) target: DiagnosticTextV1,
    pub(crate) action: RequestPatchOperation,
    pub(crate) effective_rule_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PatchConflictDetailV1 {
    pub(crate) lower_variant_id: i64,
    pub(crate) lower_rule_id: i64,
    pub(crate) lower_origin: PatchVariantOriginV1,
    pub(crate) higher_variant_id: i64,
    pub(crate) higher_rule_id: i64,
    pub(crate) higher_origin: PatchVariantOriginV1,
    pub(crate) placement: RequestPatchPlacement,
    pub(crate) lower_target: DiagnosticTextV1,
    pub(crate) higher_target: DiagnosticTextV1,
    pub(crate) target_relation: PatchTargetRelationV1,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CollectionTruncatedDetailV1 {
    pub(crate) limit: u32,
    pub(crate) observed: u64,
    pub(crate) recorded: u32,
    pub(crate) omitted: u64,
    pub(crate) omitted_applied: u64,
    pub(crate) omitted_overridden: u64,
    pub(crate) omitted_conflict: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum TransformSegmentV3 {
    Request,
    NonStreamResponse,
    StreamResponse,
}

impl TransformSegmentV3 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "REQUEST",
            Self::NonStreamResponse => "NON_STREAM_RESPONSE",
            Self::StreamResponse => "STREAM_RESPONSE",
        }
    }

    const fn is_response(self) -> bool {
        matches!(self, Self::NonStreamResponse | Self::StreamResponse)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TransformSegmentSummaryDetailV3 {
    pub(crate) segment: TransformSegmentV3,
    pub(crate) total_fact_count: u64,
    pub(crate) internal_retained_count: u32,
    pub(crate) internal_dropped_count: u64,
    pub(crate) issue_group_retained_count: u32,
    pub(crate) omitted_fatal_issue_fact_count: u64,
    pub(crate) omitted_reject_issue_fact_count: u64,
    pub(crate) omitted_major_loss_issue_fact_count: u64,
    pub(crate) omitted_observation_degraded_issue_fact_count: u64,
    pub(crate) omitted_minor_loss_issue_fact_count: u64,
    pub(crate) passthrough_count: u64,
    pub(crate) lossless_count: u64,
    pub(crate) controlled_loss_minor_count: u64,
    pub(crate) controlled_loss_major_count: u64,
    pub(crate) explicit_reject_count: u64,
    pub(crate) fatal_error_count: u64,
    pub(crate) observation_degraded_count: u64,
    pub(crate) highest_outcome: TransformOutcomeKind,
}

impl TransformSegmentSummaryDetailV3 {
    fn outcome_count(&self, outcome: TransformOutcomeKind) -> u64 {
        match outcome {
            TransformOutcomeKind::Passthrough => self.passthrough_count,
            TransformOutcomeKind::Lossless => self.lossless_count,
            TransformOutcomeKind::ControlledLossMinor => self.controlled_loss_minor_count,
            TransformOutcomeKind::ControlledLossMajor => self.controlled_loss_major_count,
            TransformOutcomeKind::ExplicitReject => self.explicit_reject_count,
            TransformOutcomeKind::FatalError => self.fatal_error_count,
            TransformOutcomeKind::ObservationDegraded => self.observation_degraded_count,
        }
    }

    fn validate(&self) -> Result<(), DiagnosticValidationError> {
        if self.total_fact_count == 0 {
            return Err(invalid(
                "transform.total_fact_count",
                "must be positive for an observed segment",
            ));
        }
        if self.internal_retained_count as usize
            > crate::service::transform::diagnostics::TRANSFORM_DIAGNOSTIC_LIMIT
            || u64::from(self.internal_retained_count).saturating_add(self.internal_dropped_count)
                != self.total_fact_count
        {
            return Err(invalid(
                "transform.internal_counts",
                "must describe the bounded raw diagnostic window",
            ));
        }
        if self.issue_group_retained_count as usize > MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3 {
            return Err(invalid(
                "transform.issue_group_retained_count",
                "cannot exceed the per-segment Issue limit",
            ));
        }
        let outcome_total = self
            .passthrough_count
            .saturating_add(self.lossless_count)
            .saturating_add(self.controlled_loss_minor_count)
            .saturating_add(self.controlled_loss_major_count)
            .saturating_add(self.explicit_reject_count)
            .saturating_add(self.fatal_error_count)
            .saturating_add(self.observation_degraded_count);
        if outcome_total != self.total_fact_count {
            return Err(invalid(
                "transform.outcome_counts",
                "must sum to total_fact_count",
            ));
        }
        let expected_highest = [
            TransformOutcomeKind::FatalError,
            TransformOutcomeKind::ExplicitReject,
            TransformOutcomeKind::ControlledLossMajor,
            TransformOutcomeKind::ObservationDegraded,
            TransformOutcomeKind::ControlledLossMinor,
            TransformOutcomeKind::Lossless,
            TransformOutcomeKind::Passthrough,
        ]
        .into_iter()
        .find(|outcome| self.outcome_count(*outcome) > 0);
        if expected_highest != Some(self.highest_outcome) {
            return Err(invalid(
                "transform.highest_outcome",
                "must match the highest non-zero outcome count",
            ));
        }
        Ok(())
    }

    pub(crate) const fn omitted_issue_fact_count(&self) -> u64 {
        self.omitted_fatal_issue_fact_count
            .saturating_add(self.omitted_reject_issue_fact_count)
            .saturating_add(self.omitted_major_loss_issue_fact_count)
            .saturating_add(self.omitted_observation_degraded_issue_fact_count)
            .saturating_add(self.omitted_minor_loss_issue_fact_count)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TransformIssueDetailV3 {
    pub(crate) segment: TransformSegmentV3,
    pub(crate) phase: TransformPhase,
    pub(crate) semantic_unit: TransformSemanticUnit,
    pub(crate) outcome: TransformOutcomeKind,
    pub(crate) action: TransformAction,
    pub(crate) reason_code: TransformReasonCode,
    pub(crate) occurrence_count: u64,
    pub(crate) first_internal_sequence: u64,
    pub(crate) failure_origin: Option<TransformFailureOrigin>,
}

impl TransformIssueDetailV3 {
    fn validate(&self) -> Result<(), DiagnosticValidationError> {
        if self.occurrence_count == 0 {
            return Err(invalid(
                "transform.issue.occurrence_count",
                "must be positive",
            ));
        }
        if !matches!(
            self.outcome,
            TransformOutcomeKind::ControlledLossMinor
                | TransformOutcomeKind::ControlledLossMajor
                | TransformOutcomeKind::ExplicitReject
                | TransformOutcomeKind::FatalError
                | TransformOutcomeKind::ObservationDegraded
        ) {
            return Err(invalid(
                "transform.issue.outcome",
                "must be an Issue outcome",
            ));
        }
        match self.outcome {
            TransformOutcomeKind::ExplicitReject if self.action != TransformAction::Reject => {
                return Err(invalid(
                    "transform.issue.action",
                    "explicit reject requires REJECT",
                ));
            }
            TransformOutcomeKind::FatalError if self.action != TransformAction::Terminate => {
                return Err(invalid(
                    "transform.issue.action",
                    "fatal error requires TERMINATE",
                ));
            }
            TransformOutcomeKind::ControlledLossMinor
            | TransformOutcomeKind::ControlledLossMajor
            | TransformOutcomeKind::ObservationDegraded
                if matches!(
                    self.action,
                    TransformAction::Reject | TransformAction::Terminate
                ) =>
            {
                return Err(invalid(
                    "transform.issue.action",
                    "non-failure Issue cannot use a control action",
                ));
            }
            _ => {}
        }
        if let Some(origin) = self.failure_origin {
            let expected = match origin {
                TransformFailureOrigin::DownstreamInput
                | TransformFailureOrigin::TargetCapability => (
                    TransformOutcomeKind::ExplicitReject,
                    TransformAction::Reject,
                ),
                TransformFailureOrigin::UpstreamPayload
                | TransformFailureOrigin::TargetEncoding
                | TransformFailureOrigin::InternalInvariant => {
                    (TransformOutcomeKind::FatalError, TransformAction::Terminate)
                }
            };
            if (self.outcome, self.action) != expected {
                return Err(invalid(
                    "transform.issue.failure_origin",
                    "does not match outcome/action",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct UsageObservationDegradedDetailV1 {
    pub(crate) reason: UsageIssueReason,
    pub(crate) affected_fields: UsageFieldSet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum BillingDiagnosticReasonV1 {
    ModelFree,
    RateCardNotReady,
    FxRateMissing,
    FxPairMissing,
    CreditBalanceExhausted,
    CreditStateUnavailable,
    SettlementUnknown,
}

impl BillingDiagnosticReasonV1 {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 7] = [
        Self::ModelFree,
        Self::RateCardNotReady,
        Self::FxRateMissing,
        Self::FxPairMissing,
        Self::CreditBalanceExhausted,
        Self::CreditStateUnavailable,
        Self::SettlementUnknown,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ModelFree => "MODEL_FREE",
            Self::RateCardNotReady => "RATE_CARD_NOT_READY",
            Self::FxRateMissing => "FX_RATE_MISSING",
            Self::FxPairMissing => "FX_PAIR_MISSING",
            Self::CreditBalanceExhausted => "CREDIT_BALANCE_EXHAUSTED",
            Self::CreditStateUnavailable => "CREDIT_STATE_UNAVAILABLE",
            Self::SettlementUnknown => "SETTLEMENT_UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct BillingDecisionDetailV1 {
    pub(crate) reason: BillingDiagnosticReasonV1,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "detail_kind",
    content = "detail",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub(crate) enum DiagnosticDetailV3 {
    SourceSelected(SourceSelectedDetailV1),
    SourceSelectionFailed(SourceSelectionFailedDetailV1),
    AclAllowed(AclDecisionDetailV1),
    AclDenied(AclDecisionDetailV1),
    GovernanceAdmitted,
    GovernanceRejected(GovernanceRejectedDetailV1),
    GovernanceFailed(GovernanceFailedDetailV1),
    ProviderKeySelected(ProviderKeySelectedDetailV1),
    ProviderKeySelectionFailed(ProviderKeySelectionFailedDetailV1),
    PatchEvaluated(PatchEvaluatedDetailV1),
    PatchLayer(PatchLayerDetailV1),
    PatchRuleApplied(PatchRuleAppliedDetailV1),
    PatchRuleOverridden(PatchRuleOverriddenDetailV1),
    PatchConflict(PatchConflictDetailV1),
    TransformSegmentSummarized(TransformSegmentSummaryDetailV3),
    TransformIssueGrouped(TransformIssueDetailV3),
    UsageObservationDegraded(UsageObservationDegradedDetailV1),
    BillingDecision(BillingDecisionDetailV1),
    CollectionTruncated(CollectionTruncatedDetailV1),
}

impl DiagnosticDetailV3 {
    pub(crate) const fn scope(&self) -> DiagnosticScopeV3 {
        match self {
            Self::SourceSelected(_) | Self::SourceSelectionFailed(_) => DiagnosticScopeV3::Source,
            Self::AclAllowed(_) | Self::AclDenied(_) => DiagnosticScopeV3::ApiKeyAcl,
            Self::GovernanceAdmitted | Self::GovernanceRejected(_) | Self::GovernanceFailed(_) => {
                DiagnosticScopeV3::ApiKeyGovernance
            }
            Self::ProviderKeySelected(_) | Self::ProviderKeySelectionFailed(_) => {
                DiagnosticScopeV3::ProviderKey
            }
            Self::PatchEvaluated(_)
            | Self::PatchLayer(_)
            | Self::PatchRuleApplied(_)
            | Self::PatchRuleOverridden(_)
            | Self::PatchConflict(_) => DiagnosticScopeV3::RequestPatch,
            Self::TransformSegmentSummarized(_) | Self::TransformIssueGrouped(_) => {
                DiagnosticScopeV3::Transform
            }
            Self::UsageObservationDegraded(_) => DiagnosticScopeV3::Usage,
            Self::BillingDecision(_) => DiagnosticScopeV3::Billing,
            Self::CollectionTruncated(_) => DiagnosticScopeV3::Evidence,
        }
    }

    pub(crate) const fn kind(&self) -> DiagnosticEventKindV3 {
        match self {
            Self::SourceSelected(_) => DiagnosticEventKindV3::SourceSelected,
            Self::SourceSelectionFailed(_) => DiagnosticEventKindV3::SourceSelectionFailed,
            Self::AclAllowed(_) => DiagnosticEventKindV3::AclAllowed,
            Self::AclDenied(_) => DiagnosticEventKindV3::AclDenied,
            Self::GovernanceAdmitted => DiagnosticEventKindV3::GovernanceAdmitted,
            Self::GovernanceRejected(_) => DiagnosticEventKindV3::GovernanceRejected,
            Self::GovernanceFailed(_) => DiagnosticEventKindV3::GovernanceFailed,
            Self::ProviderKeySelected(_) => DiagnosticEventKindV3::ProviderKeySelected,
            Self::ProviderKeySelectionFailed(_) => {
                DiagnosticEventKindV3::ProviderKeySelectionFailed
            }
            Self::PatchEvaluated(_) => DiagnosticEventKindV3::PatchEvaluated,
            Self::PatchLayer(_) => DiagnosticEventKindV3::PatchLayer,
            Self::PatchRuleApplied(_) => DiagnosticEventKindV3::PatchRuleApplied,
            Self::PatchRuleOverridden(_) => DiagnosticEventKindV3::PatchRuleOverridden,
            Self::PatchConflict(_) => DiagnosticEventKindV3::PatchConflict,
            Self::TransformSegmentSummarized(_) => {
                DiagnosticEventKindV3::TransformSegmentSummarized
            }
            Self::TransformIssueGrouped(_) => DiagnosticEventKindV3::TransformIssueGrouped,
            Self::UsageObservationDegraded(_) => DiagnosticEventKindV3::UsageObservationDegraded,
            Self::BillingDecision(_) => DiagnosticEventKindV3::BillingDecision,
            Self::CollectionTruncated(_) => DiagnosticEventKindV3::CollectionTruncated,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), DiagnosticValidationError> {
        match self {
            Self::SourceSelected(detail) => {
                positive_id("source.source_id", detail.source_id)?;
                validate_source_counts(
                    detail.total_count,
                    detail.eligible_count,
                    detail.protocol_match_count,
                )?;
                if detail.eligible_count == 0 {
                    return Err(invalid(
                        "source.eligible_count",
                        "must be positive when a Source is selected",
                    ));
                }
                if detail.reason == SourceSelectionReasonV1::ProtocolMatch
                    && detail.protocol_match_count == 0
                {
                    return Err(invalid(
                        "source.protocol_match_count",
                        "must be positive for PROTOCOL_MATCH",
                    ));
                }
                Ok(())
            }
            Self::SourceSelectionFailed(detail) => validate_source_counts(
                detail.total_count,
                detail.eligible_count,
                detail.protocol_match_count,
            ),
            Self::AclAllowed(detail) => validate_acl(detail, AclEffectV1::Allow),
            Self::AclDenied(detail) => validate_acl(detail, AclEffectV1::Deny),
            Self::GovernanceAdmitted => Ok(()),
            Self::GovernanceRejected(detail) => validate_governance_rejection(detail),
            Self::GovernanceFailed(_) => Ok(()),
            Self::ProviderKeySelected(detail) => {
                positive_id("provider_key.provider_key_id", detail.provider_key_id)?;
                if detail.eligible_count == 0 {
                    return Err(invalid(
                        "provider_key.eligible_count",
                        "must be positive when a key is selected",
                    ));
                }
                Ok(())
            }
            Self::ProviderKeySelectionFailed(detail) => {
                if detail.failure == ProviderKeySelectionFailureV1::NoEnabledKey
                    && detail.eligible_count != 0
                {
                    return Err(invalid(
                        "provider_key.eligible_count",
                        "must be zero for NO_ENABLED_KEY",
                    ));
                }
                Ok(())
            }
            Self::PatchEvaluated(detail) => validate_patch_evaluation(detail),
            Self::PatchLayer(detail) => validate_patch_layer(detail),
            Self::PatchRuleApplied(detail) => {
                positive_id("patch.variant_id", detail.variant_id)?;
                positive_id("patch.rule_id", detail.rule_id)?;
                if detail.application_order == 0 {
                    return Err(invalid("patch.application_order", "must start at one"));
                }
                Ok(())
            }
            Self::PatchRuleOverridden(detail) => {
                positive_id("patch.variant_id", detail.variant_id)?;
                positive_id("patch.rule_id", detail.rule_id)?;
                positive_id("patch.effective_rule_id", detail.effective_rule_id)
            }
            Self::PatchConflict(detail) => {
                positive_id("patch.lower_variant_id", detail.lower_variant_id)?;
                positive_id("patch.lower_rule_id", detail.lower_rule_id)?;
                positive_id("patch.higher_variant_id", detail.higher_variant_id)?;
                positive_id("patch.higher_rule_id", detail.higher_rule_id)?;
                if detail.placement != RequestPatchPlacement::Body {
                    return Err(invalid(
                        "patch.placement",
                        "conflicts are only defined for BODY targets",
                    ));
                }
                Ok(())
            }
            Self::TransformSegmentSummarized(detail) => detail.validate(),
            Self::TransformIssueGrouped(detail) => detail.validate(),
            Self::UsageObservationDegraded(detail) => {
                if detail.affected_fields.is_empty() {
                    return Err(invalid(
                        "usage.affected_fields",
                        "must identify at least one canonical Usage field",
                    ));
                }
                Ok(())
            }
            Self::BillingDecision(_) => Ok(()),
            Self::CollectionTruncated(detail) => validate_truncation(detail),
        }
    }

    pub(crate) fn summary(&self) -> DiagnosticSummaryV1 {
        let value = match self {
            Self::SourceSelected(detail) => format!(
                "Selected Source {} using {} mode ({}, {}/{} eligible, {} protocol matches).",
                detail.source_id,
                detail.mode.as_str(),
                detail.reason.as_str(),
                detail.eligible_count,
                detail.total_count,
                detail.protocol_match_count,
            ),
            Self::SourceSelectionFailed(detail) => format!(
                "Source selection failed in {} mode ({}, {}/{} eligible, {} protocol matches).",
                detail.mode.as_str(),
                detail.failure.as_str(),
                detail.eligible_count,
                detail.total_count,
                detail.protocol_match_count,
            ),
            Self::AclAllowed(detail) => acl_summary("allowed", detail),
            Self::AclDenied(detail) => acl_summary("denied", detail),
            Self::GovernanceAdmitted => "API Key governance admitted the request.".to_string(),
            Self::GovernanceRejected(detail) => format!(
                "API Key governance rejected the request on {} (observed {}, limit {}).",
                detail.dimension.as_str(),
                detail.observed,
                detail.limit,
            ),
            Self::GovernanceFailed(detail) => format!(
                "API Key governance evaluation failed ({}).",
                detail.failure.as_str(),
            ),
            Self::ProviderKeySelected(detail) => format!(
                "Selected Provider Key {} using {} from {} eligible keys.",
                detail.provider_key_id,
                detail.strategy.as_str(),
                detail.eligible_count,
            ),
            Self::ProviderKeySelectionFailed(detail) => format!(
                "Provider Key selection failed using {} from {} eligible keys ({}).",
                detail.strategy.as_str(),
                detail.eligible_count,
                detail.failure.as_str(),
            ),
            Self::PatchEvaluated(detail) => format!(
                "Evaluated Request Patch for Source {} ({} layers, {} applied, {} overridden, {} conflicts, executable {}).",
                detail.source_id,
                detail.relevant_layer_count,
                detail.applied_count,
                detail.overridden_count,
                detail.conflict_count,
                detail.executable,
            ),
            Self::PatchLayer(detail) => format!(
                "Request Patch Variant {} from {} is {} with {} rules.",
                detail.variant_id,
                detail.origin.as_str(),
                detail.status.as_str(),
                detail.rule_count,
            ),
            Self::PatchRuleApplied(detail) => format!(
                "Applied Request Patch rule {} from Variant {} at order {}.",
                detail.rule_id, detail.variant_id, detail.application_order,
            ),
            Self::PatchRuleOverridden(detail) => format!(
                "Request Patch rule {} from Variant {} was overridden by rule {}.",
                detail.rule_id, detail.variant_id, detail.effective_rule_id,
            ),
            Self::PatchConflict(detail) => format!(
                "Request Patch rule {} from Variant {} conflicts with rule {} from Variant {} ({}).",
                detail.lower_rule_id,
                detail.lower_variant_id,
                detail.higher_rule_id,
                detail.higher_variant_id,
                detail.target_relation.as_str(),
            ),
            Self::TransformSegmentSummarized(detail) => format!(
                "Transform {} observed {} facts with {} grouped Issues (highest {}).",
                detail.segment.as_str(),
                detail.total_fact_count,
                detail.issue_group_retained_count,
                detail.highest_outcome.as_str(),
            ),
            Self::TransformIssueGrouped(detail) => format!(
                "Transform {} grouped {} occurrences of {} for {} ({}).",
                detail.segment.as_str(),
                detail.occurrence_count,
                detail.outcome.as_str(),
                detail.semantic_unit.as_str(),
                detail.reason_code.as_str(),
            ),
            Self::UsageObservationDegraded(detail) => format!(
                "Usage observation degraded for {} across {} canonical fields.",
                detail.reason.as_str(),
                detail.affected_fields.fields().count(),
            ),
            Self::BillingDecision(detail) => format!(
                "Billing decision recorded with reason {}.",
                detail.reason.as_str(),
            ),
            Self::CollectionTruncated(detail) => format!(
                "Diagnostic collection reached its {} event limit; {} of {} observed facts were omitted.",
                detail.limit, detail.omitted, detail.observed,
            ),
        };
        DiagnosticSummaryV1::from_template(value)
    }
}

fn positive_id(field: &'static str, value: i64) -> Result<(), DiagnosticValidationError> {
    if value <= 0 {
        return Err(invalid(field, "must be positive"));
    }
    Ok(())
}

fn validate_source_counts(
    total_count: u32,
    eligible_count: u32,
    protocol_match_count: u32,
) -> Result<(), DiagnosticValidationError> {
    if eligible_count > total_count {
        return Err(invalid(
            "source.eligible_count",
            "cannot exceed total_count",
        ));
    }
    if protocol_match_count > eligible_count {
        return Err(invalid(
            "source.protocol_match_count",
            "cannot exceed eligible_count",
        ));
    }
    Ok(())
}

fn validate_acl(
    detail: &AclDecisionDetailV1,
    expected_effect: AclEffectV1,
) -> Result<(), DiagnosticValidationError> {
    if detail.effect != expected_effect {
        return Err(invalid("acl.effect", "does not match event kind"));
    }
    match detail.origin {
        AclDecisionOriginV1::Rule => {
            positive_id("acl.rule_id", detail.rule_id.unwrap_or_default())?;
            if detail.rule_scope.is_none() {
                return Err(invalid("acl.rule_scope", "is required for a RULE decision"));
            }
        }
        AclDecisionOriginV1::Default => {
            if detail.rule_id.is_some() || detail.rule_scope.is_some() {
                return Err(invalid("acl.rule", "must be absent for a DEFAULT decision"));
            }
        }
    }
    Ok(())
}

fn validate_governance_rejection(
    detail: &GovernanceRejectedDetailV1,
) -> Result<(), DiagnosticValidationError> {
    if detail.limit < 0 || detail.observed < 0 {
        return Err(invalid(
            "governance.count",
            "limit and observed must be non-negative",
        ));
    }
    if detail.retry_after_ms.is_some_and(|value| value < 0) {
        return Err(invalid("governance.retry_after_ms", "must be non-negative"));
    }
    Ok(())
}

fn validate_patch_evaluation(
    detail: &PatchEvaluatedDetailV1,
) -> Result<(), DiagnosticValidationError> {
    positive_id("patch.source_id", detail.source_id)?;
    if let Some(model_id) = detail.model_id {
        positive_id("patch.model_id", model_id)?;
    }
    if detail.relevant_layer_count as usize > MAX_PATCH_LAYER_EVENTS_V3 {
        return Err(invalid("patch.relevant_layer_count", "cannot exceed four"));
    }
    if detail.executable == detail.failure.is_some() {
        return Err(invalid(
            "patch.failure",
            "must be absent exactly when evaluation is executable",
        ));
    }
    Ok(())
}

fn validate_patch_layer(detail: &PatchLayerDetailV1) -> Result<(), DiagnosticValidationError> {
    positive_id("patch.variant_id", detail.variant_id)?;
    if detail.tombstone {
        if detail.enabled || detail.origin != PatchVariantOriginV1::ModelSuffix {
            return Err(invalid(
                "patch.tombstone",
                "must be a disabled MODEL_SUFFIX Variant",
            ));
        }
    } else if !detail.enabled {
        return Err(invalid(
            "patch.enabled",
            "disabled non-tombstone layers are not diagnostic facts",
        ));
    }
    Ok(())
}

fn validate_truncation(
    detail: &CollectionTruncatedDetailV1,
) -> Result<(), DiagnosticValidationError> {
    if detail.limit as usize != MAX_DIAGNOSTIC_EVENTS_V3 {
        return Err(invalid("truncation.limit", "must equal the V3 event cap"));
    }
    if detail.recorded as u64 + detail.omitted != detail.observed {
        return Err(invalid(
            "truncation.counts",
            "recorded plus omitted must equal observed",
        ));
    }
    if detail.omitted == 0
        || detail
            .omitted_applied
            .saturating_add(detail.omitted_overridden)
            .saturating_add(detail.omitted_conflict)
            > detail.omitted
    {
        return Err(invalid(
            "truncation.omitted",
            "must be positive and cover all category counts",
        ));
    }
    Ok(())
}

fn acl_summary(disposition: &str, detail: &AclDecisionDetailV1) -> String {
    match detail.origin {
        AclDecisionOriginV1::Rule => format!(
            "API Key ACL {} the request by {:?} rule {}.",
            disposition,
            detail.rule_scope.expect("validated RULE scope"),
            detail.rule_id.expect("validated RULE id"),
        ),
        AclDecisionOriginV1::Default => {
            format!("API Key ACL {disposition} the request by default action.")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticEventV3 {
    request_id: RequestRecordId,
    sequence: u16,
    scope: DiagnosticScopeV3,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV3,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: DiagnosticSummaryV1,
    detail: DiagnosticDetailV3,
}

impl DiagnosticEventV3 {
    fn try_new(
        request_id: RequestRecordId,
        sequence: usize,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV3,
    ) -> Result<Self, DiagnosticValidationError> {
        if !(1..=MAX_DIAGNOSTIC_EVENTS_V3).contains(&sequence) {
            return Err(invalid("event.sequence", "must be in 1..=128"));
        }
        if occurred_after_ms < 0 {
            return Err(invalid("event.occurred_after_ms", "must be non-negative"));
        }
        detail.validate()?;
        let scope = detail.scope();
        let kind = detail.kind();
        let summary = detail.summary();
        Ok(Self {
            request_id,
            sequence: sequence as u16,
            scope,
            stage,
            kind,
            event_schema_version: DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3,
            occurred_after_ms,
            summary,
            detail,
        })
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn sequence(&self) -> u16 {
        self.sequence
    }

    pub(crate) const fn scope(&self) -> DiagnosticScopeV3 {
        self.scope
    }

    pub(crate) const fn stage(&self) -> ExecutionStage {
        self.stage
    }

    pub(crate) const fn kind(&self) -> DiagnosticEventKindV3 {
        self.kind
    }

    pub(crate) const fn event_schema_version(&self) -> u16 {
        self.event_schema_version
    }

    pub(crate) const fn occurred_after_ms(&self) -> i64 {
        self.occurred_after_ms
    }

    pub(crate) fn summary(&self) -> &DiagnosticSummaryV1 {
        &self.summary
    }

    pub(crate) fn detail(&self) -> &DiagnosticDetailV3 {
        &self.detail
    }

    #[cfg(test)]
    pub(crate) fn set_request_id_for_test(&mut self, request_id: RequestRecordId) {
        self.request_id = request_id;
    }

    #[cfg(test)]
    pub(crate) fn set_sequence_for_test(&mut self, sequence: u16) {
        self.sequence = sequence;
    }

    #[cfg(test)]
    pub(crate) fn set_scope_for_test(&mut self, scope: DiagnosticScopeV3) {
        self.scope = scope;
    }

    #[cfg(test)]
    pub(crate) fn set_schema_version_for_test(&mut self, schema_version: u16) {
        self.event_schema_version = schema_version;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatchOmissionCategory {
    Applied,
    Overridden,
    Conflict,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OmissionAccumulatorV3 {
    first_stage: Option<ExecutionStage>,
    first_occurred_after_ms: Option<i64>,
    omitted: u64,
    omitted_applied: u64,
    omitted_overridden: u64,
    omitted_conflict: u64,
}

impl OmissionAccumulatorV3 {
    fn omit(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        category: Option<PatchOmissionCategory>,
    ) {
        self.first_stage.get_or_insert(stage);
        self.first_occurred_after_ms
            .get_or_insert(occurred_after_ms);
        self.omitted = self.omitted.saturating_add(1);
        match category {
            Some(PatchOmissionCategory::Applied) => {
                self.omitted_applied = self.omitted_applied.saturating_add(1);
            }
            Some(PatchOmissionCategory::Overridden) => {
                self.omitted_overridden = self.omitted_overridden.saturating_add(1);
            }
            Some(PatchOmissionCategory::Conflict) => {
                self.omitted_conflict = self.omitted_conflict.saturating_add(1);
            }
            None => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiagnosticCollectorV3 {
    request_id: RequestRecordId,
    events: Vec<DiagnosticEventV3>,
    observed: u64,
    seen_source: bool,
    seen_acl: bool,
    seen_governance: bool,
    seen_provider_key: bool,
    seen_billing: bool,
    seen_patch_evaluation: bool,
    patch_layer_events: usize,
    patch_detail_events: usize,
    transform_events: usize,
    seen_transform_segments: BTreeSet<TransformSegmentV3>,
    seen_usage_reasons: BTreeSet<UsageIssueReason>,
    omissions: OmissionAccumulatorV3,
}

impl DiagnosticCollectorV3 {
    pub(crate) fn new(request_id: RequestRecordId) -> Self {
        Self {
            request_id,
            events: Vec::with_capacity(MAX_DIAGNOSTIC_EVENTS_V3),
            observed: 0,
            seen_source: false,
            seen_acl: false,
            seen_governance: false,
            seen_provider_key: false,
            seen_billing: false,
            seen_patch_evaluation: false,
            patch_layer_events: 0,
            patch_detail_events: 0,
            transform_events: 0,
            seen_transform_segments: BTreeSet::new(),
            seen_usage_reasons: BTreeSet::new(),
            omissions: OmissionAccumulatorV3::default(),
        }
    }

    pub(crate) fn try_record(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV3,
    ) -> Result<bool, DiagnosticValidationError> {
        if matches!(
            detail,
            DiagnosticDetailV3::CollectionTruncated(_)
                | DiagnosticDetailV3::TransformSegmentSummarized(_)
                | DiagnosticDetailV3::TransformIssueGrouped(_)
        ) {
            return Err(invalid(
                "event.detail",
                "Transform batches and COLLECTION_TRUNCATED are collector-owned",
            ));
        }
        if occurred_after_ms < 0 {
            return Err(invalid("event.occurred_after_ms", "must be non-negative"));
        }

        detail.validate()?;
        let within_domain_budget = self.reserve_domain_slot(&detail)?;
        self.observed = self.observed.saturating_add(1);
        let category = patch_omission_category(&detail);
        if !within_domain_budget || self.events.len() >= MAX_RECORDED_DECISION_EVENTS_V3 {
            self.omissions.omit(stage, occurred_after_ms, category);
            return Ok(false);
        }

        let event = DiagnosticEventV3::try_new(
            self.request_id.clone(),
            self.events.len() + 1,
            stage,
            occurred_after_ms,
            detail,
        )?;
        self.events.push(event);
        Ok(true)
    }

    pub(crate) fn record_transform_segment(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        segment: TransformSegmentV3,
        details: Vec<DiagnosticDetailV3>,
    ) -> Result<bool, DiagnosticValidationError> {
        validate_transform_batch(segment, &details)?;
        if self.seen_transform_segments.contains(&segment) {
            return Ok(false);
        }
        if segment.is_response()
            && self
                .seen_transform_segments
                .iter()
                .copied()
                .any(TransformSegmentV3::is_response)
        {
            return Err(invalid(
                "transform.segment",
                "NON_STREAM_RESPONSE and STREAM_RESPONSE are mutually exclusive",
            ));
        }
        if self.transform_events.saturating_add(details.len()) > MAX_TRANSFORM_EVENTS_V3 {
            return Err(invalid(
                "transform.event_count",
                "exceeds the Transform domain budget",
            ));
        }
        if self.events.len().saturating_add(details.len()) > MAX_RECORDED_DECISION_EVENTS_V3 {
            return Err(invalid(
                "event.count",
                "fixed domain budgets exceed the sealed event limit",
            ));
        }

        let mut projected = Vec::with_capacity(details.len());
        for detail in details {
            projected.push(DiagnosticEventV3::try_new(
                self.request_id.clone(),
                self.events.len() + projected.len() + 1,
                stage,
                occurred_after_ms,
                detail,
            )?);
        }
        self.observed = self.observed.saturating_add(projected.len() as u64);
        self.transform_events += projected.len();
        self.seen_transform_segments.insert(segment);
        self.events.extend(projected);
        Ok(true)
    }

    pub(crate) fn record_patch_details<C, A, O>(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        conflicts: C,
        applied: A,
        overridden: O,
    ) -> Result<(), DiagnosticValidationError>
    where
        C: IntoIterator<Item = PatchConflictDetailV1>,
        A: IntoIterator<Item = PatchRuleAppliedDetailV1>,
        O: IntoIterator<Item = PatchRuleOverriddenDetailV1>,
    {
        for detail in conflicts {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV3::PatchConflict(detail),
            )?;
        }
        for detail in applied {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV3::PatchRuleApplied(detail),
            )?;
        }
        for detail in overridden {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV3::PatchRuleOverridden(detail),
            )?;
        }
        Ok(())
    }

    pub(crate) fn into_events(mut self) -> Vec<DiagnosticEventV3> {
        if self.omissions.omitted == 0 {
            return self.events;
        }

        let detail = CollectionTruncatedDetailV1 {
            limit: MAX_DIAGNOSTIC_EVENTS_V3 as u32,
            observed: self.observed,
            recorded: self.events.len() as u32,
            omitted: self.omissions.omitted,
            omitted_applied: self.omissions.omitted_applied,
            omitted_overridden: self.omissions.omitted_overridden,
            omitted_conflict: self.omissions.omitted_conflict,
        };
        let event = DiagnosticEventV3::try_new(
            self.request_id,
            self.events.len() + 1,
            self.omissions
                .first_stage
                .unwrap_or(ExecutionStage::Receive),
            self.omissions.first_occurred_after_ms.unwrap_or_default(),
            DiagnosticDetailV3::CollectionTruncated(detail),
        )
        .expect("collector-owned truncation detail must satisfy the V3 contract");
        self.events.push(event);
        self.events
    }

    #[cfg(test)]
    pub(crate) fn set_event_sequence_for_test(&mut self, index: usize, sequence: u16) {
        self.events[index].set_sequence_for_test(sequence);
    }

    #[cfg(test)]
    pub(crate) fn full_contract_for_test(request_id: RequestRecordId, target: &str) -> Self {
        let mut collector = Self::new(request_id);
        collector
            .try_record(
                ExecutionStage::Authentication,
                1,
                DiagnosticDetailV3::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow)),
            )
            .expect("ACL fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Capability,
                2,
                DiagnosticDetailV3::SourceSelected(SourceSelectedDetailV1 {
                    mode: SourceSelectionModeV1::InheritAll,
                    downstream_protocol: DownstreamProtocol::Openai,
                    reason: SourceSelectionReasonV1::ProtocolMatch,
                    source_id: 1,
                    total_count: 1,
                    eligible_count: 1,
                    protocol_match_count: 1,
                }),
            )
            .expect("source fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Patch,
                3,
                DiagnosticDetailV3::PatchEvaluated(PatchEvaluatedDetailV1 {
                    source_id: 1,
                    model_id: Some(1),
                    suffix: Some(DiagnosticTextV1::new(target)),
                    executable: true,
                    relevant_layer_count: MAX_PATCH_LAYER_EVENTS_V3 as u32,
                    applied_count: (MAX_PATCH_DETAIL_EVENTS_V3 - 2) as u32,
                    overridden_count: 2,
                    conflict_count: 1,
                    failure: None,
                }),
            )
            .expect("Patch evaluation fixture should be valid");
        for variant_id in 1..=MAX_PATCH_LAYER_EVENTS_V3 as i64 {
            collector
                .try_record(
                    ExecutionStage::Patch,
                    3,
                    DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
                        variant_id,
                        origin: PatchVariantOriginV1::SourceBase,
                        status: PatchLayerStatusV1::Effective,
                        rule_count: 1,
                        enabled: true,
                        tombstone: false,
                    }),
                )
                .expect("Patch layer fixture should be valid");
        }
        collector
            .record_patch_details(
                ExecutionStage::Patch,
                3,
                [PatchConflictDetailV1 {
                    lower_variant_id: 1,
                    lower_rule_id: 10_001,
                    lower_origin: PatchVariantOriginV1::SourceBase,
                    higher_variant_id: 2,
                    higher_rule_id: 10_002,
                    higher_origin: PatchVariantOriginV1::ModelBase,
                    placement: RequestPatchPlacement::Body,
                    lower_target: DiagnosticTextV1::new(target),
                    higher_target: DiagnosticTextV1::new(target),
                    target_relation: PatchTargetRelationV1::Equal,
                }],
                (0..MAX_PATCH_DETAIL_EVENTS_V3 - 2).map(|index| PatchRuleAppliedDetailV1 {
                    variant_id: 1,
                    rule_id: index as i64 + 1,
                    origin: PatchVariantOriginV1::SourceBase,
                    placement: RequestPatchPlacement::Body,
                    target: DiagnosticTextV1::new(target),
                    action: RequestPatchOperation::Set,
                    application_order: index as u32 + 1,
                }),
                (0..2).map(|index| PatchRuleOverriddenDetailV1 {
                    variant_id: 2,
                    rule_id: index + 20_001,
                    origin: PatchVariantOriginV1::ModelBase,
                    placement: RequestPatchPlacement::Body,
                    target: DiagnosticTextV1::new(target),
                    action: RequestPatchOperation::Set,
                    effective_rule_id: 1,
                }),
            )
            .expect("Patch detail fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Governance,
                4,
                DiagnosticDetailV3::GovernanceAdmitted,
            )
            .expect("governance fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Materialize,
                5,
                DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                    strategy: ProviderKeySelectionStrategyV1::Queue,
                    eligible_count: 1,
                    provider_key_id: 1,
                }),
            )
            .expect("Provider Key fixture should be valid");
        for (reason, field) in UsageIssueReason::ALL
            .into_iter()
            .zip(crate::usage::UsageField::ALL)
        {
            collector
                .try_record(
                    ExecutionStage::UpstreamResponse,
                    5,
                    DiagnosticDetailV3::UsageObservationDegraded(
                        UsageObservationDegradedDetailV1 {
                            reason,
                            affected_fields: UsageFieldSet::from_field(field),
                        },
                    ),
                )
                .expect("Usage diagnostic fixture should be valid");
        }
        for (segment, stage) in [
            (TransformSegmentV3::Request, ExecutionStage::Transform),
            (
                TransformSegmentV3::NonStreamResponse,
                ExecutionStage::UpstreamResponse,
            ),
        ] {
            collector
                .record_transform_segment(stage, 6, segment, full_transform_batch_for_test(segment))
                .expect("full Transform fixture should be valid");
        }
        collector
    }

    fn reserve_domain_slot(
        &mut self,
        detail: &DiagnosticDetailV3,
    ) -> Result<bool, DiagnosticValidationError> {
        let duplicate = match detail.scope() {
            DiagnosticScopeV3::Source => replace_true(&mut self.seen_source),
            DiagnosticScopeV3::ApiKeyAcl => replace_true(&mut self.seen_acl),
            DiagnosticScopeV3::ApiKeyGovernance => replace_true(&mut self.seen_governance),
            DiagnosticScopeV3::ProviderKey => replace_true(&mut self.seen_provider_key),
            DiagnosticScopeV3::RequestPatch => false,
            DiagnosticScopeV3::Transform => {
                return Err(invalid(
                    "transform.batch",
                    "Transform events must use record_transform_segment",
                ));
            }
            DiagnosticScopeV3::Usage => {
                let DiagnosticDetailV3::UsageObservationDegraded(detail) = detail else {
                    return Err(invalid("usage.detail", "must use the typed Usage detail"));
                };
                if !self.seen_usage_reasons.insert(detail.reason) {
                    return Err(invalid(
                        "usage.reason",
                        "only one aggregated event is allowed per reason",
                    ));
                }
                false
            }
            DiagnosticScopeV3::Billing => replace_true(&mut self.seen_billing),
            DiagnosticScopeV3::Evidence => unreachable!("manual truncation is rejected first"),
        };
        if duplicate {
            return Err(invalid(
                "event.scope",
                "only one non-Patch decision is allowed per scope",
            ));
        }

        match detail {
            DiagnosticDetailV3::PatchEvaluated(_) => {
                if replace_true(&mut self.seen_patch_evaluation) {
                    return Err(invalid(
                        "patch.evaluation",
                        "only one evaluation event is allowed",
                    ));
                }
            }
            DiagnosticDetailV3::PatchLayer(_) => {
                if self.patch_layer_events >= MAX_PATCH_LAYER_EVENTS_V3 {
                    return Ok(false);
                }
                self.patch_layer_events += 1;
            }
            DiagnosticDetailV3::PatchRuleApplied(_)
            | DiagnosticDetailV3::PatchRuleOverridden(_)
            | DiagnosticDetailV3::PatchConflict(_) => {
                if self.patch_detail_events >= MAX_PATCH_DETAIL_EVENTS_V3 {
                    return Ok(false);
                }
                self.patch_detail_events += 1;
            }
            _ => {}
        }
        Ok(true)
    }
}

#[cfg(test)]
fn full_transform_batch_for_test(segment: TransformSegmentV3) -> Vec<DiagnosticDetailV3> {
    use crate::service::transform::{TransformDiagnosticCollector, TransformDiagnosticFact};

    let phases = [
        TransformPhase::RequestDecode,
        TransformPhase::RequestEncode,
        TransformPhase::ResponseObserve,
        TransformPhase::ResponseDecode,
        TransformPhase::ResponseEncode,
        TransformPhase::StreamDecode,
        TransformPhase::StreamEncode,
    ];
    let semantics = [
        TransformSemanticUnit::RequestEnvelope,
        TransformSemanticUnit::ResponseEnvelope,
        TransformSemanticUnit::StreamFrame,
        TransformSemanticUnit::TopKParameter,
        TransformSemanticUnit::ToolDefinitions,
    ];
    let mut summary = TransformDiagnosticCollector::default();
    for index in 0..MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3 {
        summary.record(TransformDiagnosticFact {
            sequence: 0,
            phase: phases[index % phases.len()],
            semantic_unit: semantics[index / phases.len()],
            outcome: TransformOutcomeKind::ControlledLossMinor,
            action: TransformAction::Drop,
            reason_code: TransformReasonCode::UnsupportedContent,
            safe_summary: None,
        });
    }
    super::project_transform_segment(segment, false, &summary.into_summary(), None)
        .expect("full Transform fixture should project")
}

fn replace_true(value: &mut bool) -> bool {
    std::mem::replace(value, true)
}

fn patch_omission_category(detail: &DiagnosticDetailV3) -> Option<PatchOmissionCategory> {
    match detail {
        DiagnosticDetailV3::PatchRuleApplied(_) => Some(PatchOmissionCategory::Applied),
        DiagnosticDetailV3::PatchRuleOverridden(_) => Some(PatchOmissionCategory::Overridden),
        DiagnosticDetailV3::PatchConflict(_) => Some(PatchOmissionCategory::Conflict),
        _ => None,
    }
}

fn validate_transform_batch(
    segment: TransformSegmentV3,
    details: &[DiagnosticDetailV3],
) -> Result<(), DiagnosticValidationError> {
    if details.is_empty() || details.len() > MAX_TRANSFORM_EVENTS_PER_SEGMENT_V3 {
        return Err(invalid("transform.batch", "must contain one to 34 events"));
    }
    let Some(DiagnosticDetailV3::TransformSegmentSummarized(summary)) = details.last() else {
        return Err(invalid(
            "transform.batch",
            "Segment Summary must be the final event",
        ));
    };
    if summary.segment != segment {
        return Err(invalid(
            "transform.segment",
            "batch and Segment Summary do not match",
        ));
    }

    let mut issue_occurrences = 0_u64;
    let mut previous_sequence = None;
    let mut failure_origin_count = 0_usize;
    for detail in &details[..details.len() - 1] {
        let DiagnosticDetailV3::TransformIssueGrouped(issue) = detail else {
            return Err(invalid(
                "transform.batch",
                "only grouped Issues may precede Segment Summary",
            ));
        };
        issue.validate()?;
        if issue.segment != segment {
            return Err(invalid(
                "transform.segment",
                "Issue and batch segment do not match",
            ));
        }
        if previous_sequence.is_some_and(|value| value >= issue.first_internal_sequence) {
            return Err(invalid(
                "transform.issue.first_internal_sequence",
                "Issues must be ordered by first internal sequence",
            ));
        }
        previous_sequence = Some(issue.first_internal_sequence);
        issue_occurrences = issue_occurrences.saturating_add(issue.occurrence_count);
        failure_origin_count += usize::from(issue.failure_origin.is_some());
    }
    if failure_origin_count > 1 {
        return Err(invalid(
            "transform.issue.failure_origin",
            "at most one Issue per segment may carry failure origin",
        ));
    }
    if usize::try_from(summary.issue_group_retained_count).ok() != Some(details.len() - 1) {
        return Err(invalid(
            "transform.issue_group_retained_count",
            "must equal the grouped Issue event count",
        ));
    }
    let critical_fact_count = summary
        .controlled_loss_minor_count
        .saturating_add(summary.controlled_loss_major_count)
        .saturating_add(summary.explicit_reject_count)
        .saturating_add(summary.fatal_error_count)
        .saturating_add(summary.observation_degraded_count);
    if issue_occurrences.saturating_add(summary.omitted_issue_fact_count()) != critical_fact_count {
        return Err(invalid(
            "transform.issue_counts",
            "retained occurrences plus omissions must equal critical outcome facts",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";

    fn collector() -> DiagnosticCollectorV3 {
        DiagnosticCollectorV3::new(RequestRecordId::parse(REQUEST_ID).unwrap())
    }

    fn applied(index: usize) -> PatchRuleAppliedDetailV1 {
        PatchRuleAppliedDetailV1 {
            variant_id: 10,
            rule_id: index as i64 + 1,
            origin: PatchVariantOriginV1::SourceBase,
            placement: RequestPatchPlacement::Body,
            target: DiagnosticTextV1::new(&format!("field.{index}")),
            action: RequestPatchOperation::Set,
            application_order: index as u32 + 1,
        }
    }

    fn overridden(index: usize) -> PatchRuleOverriddenDetailV1 {
        PatchRuleOverriddenDetailV1 {
            variant_id: 20,
            rule_id: index as i64 + 1_000,
            origin: PatchVariantOriginV1::ModelBase,
            placement: RequestPatchPlacement::Query,
            target: DiagnosticTextV1::new(&format!("query-{index}")),
            action: RequestPatchOperation::Remove,
            effective_rule_id: 99,
        }
    }

    fn conflict(index: usize) -> PatchConflictDetailV1 {
        PatchConflictDetailV1 {
            lower_variant_id: 30,
            lower_rule_id: index as i64 + 2_000,
            lower_origin: PatchVariantOriginV1::SourceBase,
            higher_variant_id: 31,
            higher_rule_id: index as i64 + 3_000,
            higher_origin: PatchVariantOriginV1::ModelBase,
            placement: RequestPatchPlacement::Body,
            lower_target: DiagnosticTextV1::new("body.parent"),
            higher_target: DiagnosticTextV1::new("body.parent.child"),
            target_relation: PatchTargetRelationV1::LowerAncestorOfHigher,
        }
    }

    fn acl_allowed() -> DiagnosticDetailV3 {
        DiagnosticDetailV3::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow))
    }

    fn full_transform_batch(segment: TransformSegmentV3) -> Vec<DiagnosticDetailV3> {
        super::full_transform_batch_for_test(segment)
    }

    #[test]
    fn zero_events_are_valid_and_accepted_events_receive_contiguous_sequence() {
        assert!(collector().into_events().is_empty());

        let mut collector = collector();
        collector
            .try_record(ExecutionStage::Authentication, 4, acl_allowed())
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Capability,
                4,
                DiagnosticDetailV3::SourceSelectionFailed(SourceSelectionFailedDetailV1 {
                    mode: SourceSelectionModeV1::Explicit,
                    downstream_protocol: DownstreamProtocol::Openai,
                    failure: SourceSelectionFailureV1::NoEnabledSource,
                    total_count: 2,
                    eligible_count: 0,
                    protocol_match_count: 0,
                }),
            )
            .unwrap();

        let events = collector.into_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].sequence(), 1);
        assert_eq!(events[1].sequence(), 2);
        assert_eq!(events[0].occurred_after_ms(), events[1].occurred_after_ms());
        assert_eq!(events[0].request_id().as_str(), REQUEST_ID);
    }

    #[test]
    fn kind_scope_and_detail_are_derived_as_one_sealed_mapping() {
        let mut collector = collector();
        collector
            .try_record(ExecutionStage::Authentication, 1, acl_allowed())
            .unwrap();
        let events = collector.into_events();
        let event = &events[0];

        assert_eq!(event.scope(), DiagnosticScopeV3::ApiKeyAcl);
        assert_eq!(event.kind(), DiagnosticEventKindV3::AclAllowed);
        assert!(matches!(event.detail(), DiagnosticDetailV3::AclAllowed(_)));
        assert_eq!(event.event_schema_version(), 3);
        assert_eq!(event.stage(), ExecutionStage::Authentication);
        assert!(event.summary().value().contains("allowed"));
    }

    #[test]
    fn validation_rejects_mismatched_or_invalid_typed_combinations() {
        let mut invalid_acl = collector();
        let error = invalid_acl
            .try_record(
                ExecutionStage::Authentication,
                0,
                DiagnosticDetailV3::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Deny)),
            )
            .unwrap_err();
        assert_eq!(error.field, "acl.effect");

        let mut invalid_layer = collector();
        let error = invalid_layer
            .try_record(
                ExecutionStage::Patch,
                0,
                DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
                    variant_id: 1,
                    origin: PatchVariantOriginV1::SourceBase,
                    status: PatchLayerStatusV1::Dormant,
                    rule_count: 0,
                    enabled: false,
                    tombstone: false,
                }),
            )
            .unwrap_err();
        assert_eq!(error.field, "patch.enabled");
    }

    #[test]
    fn duplicate_non_patch_decisions_are_rejected_without_fabricating_truncation() {
        let mut collector = collector();
        collector
            .try_record(ExecutionStage::Authentication, 1, acl_allowed())
            .unwrap();
        let error = collector
            .try_record(ExecutionStage::Authentication, 2, acl_allowed())
            .unwrap_err();
        assert_eq!(error.field, "event.scope");

        let events = collector.into_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind(), DiagnosticEventKindV3::AclAllowed);
    }

    #[test]
    fn patch_budget_keeps_conflicts_then_applied_then_overridden_and_reports_exact_omissions() {
        let mut collector = collector();
        collector
            .record_patch_details(
                ExecutionStage::Patch,
                7,
                (0..100).map(conflict),
                (0..100).map(applied),
                (0..100).map(overridden),
            )
            .unwrap();

        let events = collector.into_events();
        assert_eq!(events.len(), MAX_PATCH_DETAIL_EVENTS_V3 + 1);
        assert!(
            events[..MAX_PATCH_DETAIL_EVENTS_V3]
                .iter()
                .all(|event| event.kind() == DiagnosticEventKindV3::PatchConflict)
        );
        let DiagnosticDetailV3::CollectionTruncated(detail) = events.last().unwrap().detail()
        else {
            panic!("last event must describe truncation")
        };
        assert_eq!(detail.observed, 300);
        assert_eq!(detail.recorded, MAX_PATCH_DETAIL_EVENTS_V3 as u32);
        assert_eq!(detail.omitted, (300 - MAX_PATCH_DETAIL_EVENTS_V3) as u64);
        assert_eq!(
            detail.omitted_conflict,
            (100 - MAX_PATCH_DETAIL_EVENTS_V3) as u64
        );
        assert_eq!(detail.omitted_applied, 100);
        assert_eq!(detail.omitted_overridden, 100);
    }

    #[test]
    fn patch_budget_boundary_reaches_reserved_v3_cap_only_when_truncation_is_required() {
        let mut exact = collector();
        exact
            .record_patch_details(
                ExecutionStage::Patch,
                1,
                std::iter::empty(),
                (0..MAX_PATCH_DETAIL_EVENTS_V3).map(applied),
                std::iter::empty(),
            )
            .unwrap();
        let exact = exact.into_events();
        assert_eq!(exact.len(), MAX_PATCH_DETAIL_EVENTS_V3);
        assert!(
            exact
                .iter()
                .all(|event| event.kind() != DiagnosticEventKindV3::CollectionTruncated)
        );

        let mut overflow = collector();
        overflow
            .record_patch_details(
                ExecutionStage::Patch,
                1,
                std::iter::empty(),
                (0..MAX_PATCH_DETAIL_EVENTS_V3 + 1).map(applied),
                std::iter::empty(),
            )
            .unwrap();
        let overflow = overflow.into_events();
        assert_eq!(overflow.len(), MAX_PATCH_DETAIL_EVENTS_V3 + 1);
        assert_eq!(
            overflow.last().unwrap().kind(),
            DiagnosticEventKindV3::CollectionTruncated
        );
    }

    #[test]
    fn patch_51_and_larger_batches_keep_exact_category_counts() {
        for total in [51usize, 61, 1_024] {
            let mut collector = collector();
            collector
                .record_patch_details(
                    ExecutionStage::Patch,
                    9,
                    std::iter::empty(),
                    (0..total).map(applied),
                    std::iter::empty(),
                )
                .unwrap();
            let events = collector.into_events();
            let DiagnosticDetailV3::CollectionTruncated(detail) = events.last().unwrap().detail()
            else {
                panic!("overflow must end with truncation")
            };
            assert_eq!(detail.observed, total as u64);
            assert_eq!(detail.recorded, MAX_PATCH_DETAIL_EVENTS_V3 as u32);
            assert_eq!(detail.omitted, (total - MAX_PATCH_DETAIL_EVENTS_V3) as u64);
            assert_eq!(detail.omitted_applied, detail.omitted);
            assert_eq!(detail.omitted_overridden, 0);
            assert_eq!(detail.omitted_conflict, 0);
        }
    }

    #[test]
    fn full_contract_budget_is_partitioned_and_caps_at_128() {
        let mut collector = collector();
        collector
            .try_record(ExecutionStage::Authentication, 1, acl_allowed())
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Capability,
                2,
                DiagnosticDetailV3::SourceSelected(SourceSelectedDetailV1 {
                    mode: SourceSelectionModeV1::InheritAll,
                    downstream_protocol: DownstreamProtocol::Openai,
                    reason: SourceSelectionReasonV1::ProtocolMatch,
                    source_id: 1,
                    total_count: 1,
                    eligible_count: 1,
                    protocol_match_count: 1,
                }),
            )
            .unwrap();
        for (reason, field) in UsageIssueReason::ALL
            .into_iter()
            .zip(crate::usage::UsageField::ALL)
        {
            collector
                .try_record(
                    ExecutionStage::UpstreamResponse,
                    5,
                    DiagnosticDetailV3::UsageObservationDegraded(
                        UsageObservationDegradedDetailV1 {
                            reason,
                            affected_fields: UsageFieldSet::from_field(field),
                        },
                    ),
                )
                .unwrap();
        }
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                2,
                TransformSegmentV3::Request,
                full_transform_batch(TransformSegmentV3::Request),
            )
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Patch,
                3,
                DiagnosticDetailV3::PatchEvaluated(PatchEvaluatedDetailV1 {
                    source_id: 1,
                    model_id: Some(1),
                    suffix: None,
                    executable: true,
                    relevant_layer_count: 4,
                    applied_count: 247,
                    overridden_count: 0,
                    conflict_count: 0,
                    failure: None,
                }),
            )
            .unwrap();
        for variant_id in 1..=4 {
            collector
                .try_record(
                    ExecutionStage::Patch,
                    3,
                    DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
                        variant_id,
                        origin: PatchVariantOriginV1::SourceBase,
                        status: PatchLayerStatusV1::Effective,
                        rule_count: 1,
                        enabled: true,
                        tombstone: false,
                    }),
                )
                .unwrap();
        }
        collector
            .record_patch_details(
                ExecutionStage::Patch,
                3,
                std::iter::empty(),
                (0..247).map(applied),
                std::iter::empty(),
            )
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Governance,
                4,
                DiagnosticDetailV3::GovernanceAdmitted,
            )
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Materialize,
                5,
                DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                    strategy: ProviderKeySelectionStrategyV1::Queue,
                    eligible_count: 1,
                    provider_key_id: 1,
                }),
            )
            .unwrap();
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                6,
                TransformSegmentV3::StreamResponse,
                full_transform_batch(TransformSegmentV3::StreamResponse),
            )
            .unwrap();

        let events = collector.into_events();
        assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V3);
        assert_eq!(
            events[127].kind(),
            DiagnosticEventKindV3::CollectionTruncated
        );
        assert_eq!(events[127].sequence(), 128);
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind() == DiagnosticEventKindV3::TransformIssueGrouped)
                .count(),
            66
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| {
                    event.kind() == DiagnosticEventKindV3::TransformSegmentSummarized
                })
                .count(),
            2
        );
    }

    #[test]
    fn summary_and_patch_text_truncate_at_utf8_boundaries_with_original_sizes() {
        let target = format!("{}界", "x".repeat(MAX_DIAGNOSTIC_TEXT_BYTES_V1 - 1));
        let normalized = DiagnosticTextV1::new(&target);
        assert!(normalized.truncated());
        assert_eq!(normalized.value().len(), MAX_DIAGNOSTIC_TEXT_BYTES_V1 - 1);
        assert_eq!(normalized.original_bytes(), target.len());
        assert!(
            normalized
                .value()
                .is_char_boundary(normalized.value().len())
        );

        let template = format!("{}界", "x".repeat(MAX_DIAGNOSTIC_SUMMARY_BYTES_V1 - 1));
        let summary = DiagnosticSummaryV1::from_template(template.clone());
        assert!(summary.truncated());
        assert_eq!(summary.value().len(), MAX_DIAGNOSTIC_SUMMARY_BYTES_V1 - 1);
        assert_eq!(summary.original_bytes(), template.len());
        assert!(summary.value().is_char_boundary(summary.value().len()));
    }

    #[test]
    fn public_shapes_have_no_payload_secret_value_description_or_raw_error_fields() {
        let source = include_str!("diagnostic.rs");
        let public_shape = source
            .split("#[cfg(test)]")
            .next()
            .expect("diagnostic implementation should precede tests");
        for forbidden in [
            "payload_json",
            "context_json",
            "details_json",
            "api_key_value",
            "provider_credential",
            "value_json",
            "failure_reason: String",
            "description: String",
            "raw_error",
        ] {
            assert!(
                !public_shape.contains(forbidden),
                "forbidden field: {forbidden}"
            );
        }
    }
}
