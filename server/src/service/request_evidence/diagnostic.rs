use serde::Serialize;
use thiserror::Error;

use crate::schema::enum_def::{
    DownstreamProtocol, ExecutionStage, RequestPatchOperation, RequestPatchPlacement,
};

use super::RequestRecordId;

pub(crate) const DIAGNOSTIC_EVENT_SCHEMA_VERSION_V1: u16 = 1;
pub(crate) const MAX_DIAGNOSTIC_EVENTS_V1: usize = 256;
pub(crate) const MAX_DIAGNOSTIC_SUMMARY_BYTES_V1: usize = 512;
pub(crate) const MAX_DIAGNOSTIC_TEXT_BYTES_V1: usize = 1024;
pub(crate) const MAX_PATCH_LAYER_EVENTS_V1: usize = 4;
pub(crate) const MAX_PATCH_DETAIL_EVENTS_V1: usize = 246;

const MAX_RECORDED_DECISION_EVENTS_V1: usize = MAX_DIAGNOSTIC_EVENTS_V1 - 1;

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
pub(crate) enum DiagnosticScopeV1 {
    Source,
    ApiKeyAcl,
    ApiKeyGovernance,
    ProviderKey,
    RequestPatch,
    Evidence,
}

impl DiagnosticScopeV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "SOURCE",
            Self::ApiKeyAcl => "API_KEY_ACL",
            Self::ApiKeyGovernance => "API_KEY_GOVERNANCE",
            Self::ProviderKey => "PROVIDER_KEY",
            Self::RequestPatch => "REQUEST_PATCH",
            Self::Evidence => "EVIDENCE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DiagnosticEventKindV1 {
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
    CollectionTruncated,
}

impl DiagnosticEventKindV1 {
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
    DailyBudget,
    MonthlyBudget,
}

impl GovernanceDimensionV1 {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Rpm => "RPM",
            Self::Concurrency => "CONCURRENCY",
            Self::DailyRequests => "DAILY_REQUESTS",
            Self::DailyTokens => "DAILY_TOKENS",
            Self::MonthlyTokens => "MONTHLY_TOKENS",
            Self::DailyBudget => "DAILY_BUDGET",
            Self::MonthlyBudget => "MONTHLY_BUDGET",
        }
    }

    const fn is_budget(self) -> bool {
        matches!(self, Self::DailyBudget | Self::MonthlyBudget)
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
    pub(crate) currency: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "detail_kind",
    content = "detail",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub(crate) enum DiagnosticDetailV1 {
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
    CollectionTruncated(CollectionTruncatedDetailV1),
}

impl DiagnosticDetailV1 {
    pub(crate) const fn scope(&self) -> DiagnosticScopeV1 {
        match self {
            Self::SourceSelected(_) | Self::SourceSelectionFailed(_) => DiagnosticScopeV1::Source,
            Self::AclAllowed(_) | Self::AclDenied(_) => DiagnosticScopeV1::ApiKeyAcl,
            Self::GovernanceAdmitted | Self::GovernanceRejected(_) | Self::GovernanceFailed(_) => {
                DiagnosticScopeV1::ApiKeyGovernance
            }
            Self::ProviderKeySelected(_) | Self::ProviderKeySelectionFailed(_) => {
                DiagnosticScopeV1::ProviderKey
            }
            Self::PatchEvaluated(_)
            | Self::PatchLayer(_)
            | Self::PatchRuleApplied(_)
            | Self::PatchRuleOverridden(_)
            | Self::PatchConflict(_) => DiagnosticScopeV1::RequestPatch,
            Self::CollectionTruncated(_) => DiagnosticScopeV1::Evidence,
        }
    }

    pub(crate) const fn kind(&self) -> DiagnosticEventKindV1 {
        match self {
            Self::SourceSelected(_) => DiagnosticEventKindV1::SourceSelected,
            Self::SourceSelectionFailed(_) => DiagnosticEventKindV1::SourceSelectionFailed,
            Self::AclAllowed(_) => DiagnosticEventKindV1::AclAllowed,
            Self::AclDenied(_) => DiagnosticEventKindV1::AclDenied,
            Self::GovernanceAdmitted => DiagnosticEventKindV1::GovernanceAdmitted,
            Self::GovernanceRejected(_) => DiagnosticEventKindV1::GovernanceRejected,
            Self::GovernanceFailed(_) => DiagnosticEventKindV1::GovernanceFailed,
            Self::ProviderKeySelected(_) => DiagnosticEventKindV1::ProviderKeySelected,
            Self::ProviderKeySelectionFailed(_) => {
                DiagnosticEventKindV1::ProviderKeySelectionFailed
            }
            Self::PatchEvaluated(_) => DiagnosticEventKindV1::PatchEvaluated,
            Self::PatchLayer(_) => DiagnosticEventKindV1::PatchLayer,
            Self::PatchRuleApplied(_) => DiagnosticEventKindV1::PatchRuleApplied,
            Self::PatchRuleOverridden(_) => DiagnosticEventKindV1::PatchRuleOverridden,
            Self::PatchConflict(_) => DiagnosticEventKindV1::PatchConflict,
            Self::CollectionTruncated(_) => DiagnosticEventKindV1::CollectionTruncated,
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
    if detail.dimension.is_budget() {
        let Some(currency) = detail.currency.as_deref() else {
            return Err(invalid(
                "governance.currency",
                "is required for budget rejection",
            ));
        };
        if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
            return Err(invalid(
                "governance.currency",
                "must be three uppercase ASCII letters",
            ));
        }
    } else if detail.currency.is_some() {
        return Err(invalid(
            "governance.currency",
            "must be absent outside budget rejection",
        ));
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
    if detail.relevant_layer_count as usize > MAX_PATCH_LAYER_EVENTS_V1 {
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
    if detail.limit as usize != MAX_DIAGNOSTIC_EVENTS_V1 {
        return Err(invalid("truncation.limit", "must equal the V1 event cap"));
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
pub(crate) struct DiagnosticEventV1 {
    request_id: RequestRecordId,
    sequence: u16,
    scope: DiagnosticScopeV1,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV1,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: DiagnosticSummaryV1,
    detail: DiagnosticDetailV1,
}

impl DiagnosticEventV1 {
    fn try_new(
        request_id: RequestRecordId,
        sequence: usize,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV1,
    ) -> Result<Self, DiagnosticValidationError> {
        if !(1..=MAX_DIAGNOSTIC_EVENTS_V1).contains(&sequence) {
            return Err(invalid("event.sequence", "must be in 1..=256"));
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
            event_schema_version: DIAGNOSTIC_EVENT_SCHEMA_VERSION_V1,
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

    pub(crate) const fn scope(&self) -> DiagnosticScopeV1 {
        self.scope
    }

    pub(crate) const fn stage(&self) -> ExecutionStage {
        self.stage
    }

    pub(crate) const fn kind(&self) -> DiagnosticEventKindV1 {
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

    pub(crate) fn detail(&self) -> &DiagnosticDetailV1 {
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
    pub(crate) fn set_scope_for_test(&mut self, scope: DiagnosticScopeV1) {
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
struct OmissionAccumulatorV1 {
    first_stage: Option<ExecutionStage>,
    first_occurred_after_ms: Option<i64>,
    omitted: u64,
    omitted_applied: u64,
    omitted_overridden: u64,
    omitted_conflict: u64,
}

impl OmissionAccumulatorV1 {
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
pub(crate) struct DiagnosticCollectorV1 {
    request_id: RequestRecordId,
    events: Vec<DiagnosticEventV1>,
    observed: u64,
    seen_source: bool,
    seen_acl: bool,
    seen_governance: bool,
    seen_provider_key: bool,
    seen_patch_evaluation: bool,
    patch_layer_events: usize,
    patch_detail_events: usize,
    omissions: OmissionAccumulatorV1,
}

impl DiagnosticCollectorV1 {
    pub(crate) fn new(request_id: RequestRecordId) -> Self {
        Self {
            request_id,
            events: Vec::with_capacity(MAX_DIAGNOSTIC_EVENTS_V1),
            observed: 0,
            seen_source: false,
            seen_acl: false,
            seen_governance: false,
            seen_provider_key: false,
            seen_patch_evaluation: false,
            patch_layer_events: 0,
            patch_detail_events: 0,
            omissions: OmissionAccumulatorV1::default(),
        }
    }

    pub(crate) fn try_record(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV1,
    ) -> Result<bool, DiagnosticValidationError> {
        if matches!(detail, DiagnosticDetailV1::CollectionTruncated(_)) {
            return Err(invalid(
                "event.detail",
                "COLLECTION_TRUNCATED is collector-owned",
            ));
        }
        if occurred_after_ms < 0 {
            return Err(invalid("event.occurred_after_ms", "must be non-negative"));
        }

        detail.validate()?;
        let within_domain_budget = self.reserve_domain_slot(&detail)?;
        self.observed = self.observed.saturating_add(1);
        let category = patch_omission_category(&detail);
        if !within_domain_budget || self.events.len() >= MAX_RECORDED_DECISION_EVENTS_V1 {
            self.omissions.omit(stage, occurred_after_ms, category);
            return Ok(false);
        }

        let event = DiagnosticEventV1::try_new(
            self.request_id.clone(),
            self.events.len() + 1,
            stage,
            occurred_after_ms,
            detail,
        )?;
        self.events.push(event);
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
                DiagnosticDetailV1::PatchConflict(detail),
            )?;
        }
        for detail in applied {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV1::PatchRuleApplied(detail),
            )?;
        }
        for detail in overridden {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV1::PatchRuleOverridden(detail),
            )?;
        }
        Ok(())
    }

    pub(crate) fn into_events(mut self) -> Vec<DiagnosticEventV1> {
        if self.omissions.omitted == 0 {
            return self.events;
        }

        let detail = CollectionTruncatedDetailV1 {
            limit: MAX_DIAGNOSTIC_EVENTS_V1 as u32,
            observed: self.observed,
            recorded: self.events.len() as u32,
            omitted: self.omissions.omitted,
            omitted_applied: self.omissions.omitted_applied,
            omitted_overridden: self.omissions.omitted_overridden,
            omitted_conflict: self.omissions.omitted_conflict,
        };
        let event = DiagnosticEventV1::try_new(
            self.request_id,
            self.events.len() + 1,
            self.omissions
                .first_stage
                .unwrap_or(ExecutionStage::Receive),
            self.omissions.first_occurred_after_ms.unwrap_or_default(),
            DiagnosticDetailV1::CollectionTruncated(detail),
        )
        .expect("collector-owned truncation detail must satisfy the V1 contract");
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
                DiagnosticDetailV1::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow)),
            )
            .expect("ACL fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Capability,
                2,
                DiagnosticDetailV1::SourceSelected(SourceSelectedDetailV1 {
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
                DiagnosticDetailV1::PatchEvaluated(PatchEvaluatedDetailV1 {
                    source_id: 1,
                    model_id: Some(1),
                    suffix: Some(DiagnosticTextV1::new(target)),
                    executable: true,
                    relevant_layer_count: MAX_PATCH_LAYER_EVENTS_V1 as u32,
                    applied_count: (MAX_PATCH_DETAIL_EVENTS_V1 - 2) as u32,
                    overridden_count: 2,
                    conflict_count: 1,
                    failure: None,
                }),
            )
            .expect("Patch evaluation fixture should be valid");
        for variant_id in 1..=MAX_PATCH_LAYER_EVENTS_V1 as i64 {
            collector
                .try_record(
                    ExecutionStage::Patch,
                    3,
                    DiagnosticDetailV1::PatchLayer(PatchLayerDetailV1 {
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
                (0..MAX_PATCH_DETAIL_EVENTS_V1 - 2).map(|index| PatchRuleAppliedDetailV1 {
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
                DiagnosticDetailV1::GovernanceAdmitted,
            )
            .expect("governance fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Materialize,
                5,
                DiagnosticDetailV1::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                    strategy: ProviderKeySelectionStrategyV1::Queue,
                    eligible_count: 1,
                    provider_key_id: 1,
                }),
            )
            .expect("Provider Key fixture should be valid");
        collector
    }

    fn reserve_domain_slot(
        &mut self,
        detail: &DiagnosticDetailV1,
    ) -> Result<bool, DiagnosticValidationError> {
        let duplicate = match detail.scope() {
            DiagnosticScopeV1::Source => replace_true(&mut self.seen_source),
            DiagnosticScopeV1::ApiKeyAcl => replace_true(&mut self.seen_acl),
            DiagnosticScopeV1::ApiKeyGovernance => replace_true(&mut self.seen_governance),
            DiagnosticScopeV1::ProviderKey => replace_true(&mut self.seen_provider_key),
            DiagnosticScopeV1::RequestPatch => false,
            DiagnosticScopeV1::Evidence => unreachable!("manual truncation is rejected first"),
        };
        if duplicate {
            return Err(invalid(
                "event.scope",
                "only one non-Patch decision is allowed per scope",
            ));
        }

        match detail {
            DiagnosticDetailV1::PatchEvaluated(_) => {
                if replace_true(&mut self.seen_patch_evaluation) {
                    return Err(invalid(
                        "patch.evaluation",
                        "only one evaluation event is allowed",
                    ));
                }
            }
            DiagnosticDetailV1::PatchLayer(_) => {
                if self.patch_layer_events >= MAX_PATCH_LAYER_EVENTS_V1 {
                    return Ok(false);
                }
                self.patch_layer_events += 1;
            }
            DiagnosticDetailV1::PatchRuleApplied(_)
            | DiagnosticDetailV1::PatchRuleOverridden(_)
            | DiagnosticDetailV1::PatchConflict(_) => {
                if self.patch_detail_events >= MAX_PATCH_DETAIL_EVENTS_V1 {
                    return Ok(false);
                }
                self.patch_detail_events += 1;
            }
            _ => {}
        }
        Ok(true)
    }
}

fn replace_true(value: &mut bool) -> bool {
    std::mem::replace(value, true)
}

fn patch_omission_category(detail: &DiagnosticDetailV1) -> Option<PatchOmissionCategory> {
    match detail {
        DiagnosticDetailV1::PatchRuleApplied(_) => Some(PatchOmissionCategory::Applied),
        DiagnosticDetailV1::PatchRuleOverridden(_) => Some(PatchOmissionCategory::Overridden),
        DiagnosticDetailV1::PatchConflict(_) => Some(PatchOmissionCategory::Conflict),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";

    fn collector() -> DiagnosticCollectorV1 {
        DiagnosticCollectorV1::new(RequestRecordId::parse(REQUEST_ID).unwrap())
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

    fn acl_allowed() -> DiagnosticDetailV1 {
        DiagnosticDetailV1::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow))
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
                DiagnosticDetailV1::SourceSelectionFailed(SourceSelectionFailedDetailV1 {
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

        assert_eq!(event.scope(), DiagnosticScopeV1::ApiKeyAcl);
        assert_eq!(event.kind(), DiagnosticEventKindV1::AclAllowed);
        assert!(matches!(event.detail(), DiagnosticDetailV1::AclAllowed(_)));
        assert_eq!(event.event_schema_version(), 1);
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
                DiagnosticDetailV1::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Deny)),
            )
            .unwrap_err();
        assert_eq!(error.field, "acl.effect");

        let mut invalid_governance = collector();
        let error = invalid_governance
            .try_record(
                ExecutionStage::Governance,
                0,
                DiagnosticDetailV1::GovernanceRejected(GovernanceRejectedDetailV1 {
                    dimension: GovernanceDimensionV1::DailyBudget,
                    limit: 1,
                    observed: 1,
                    currency: Some("usd".to_string()),
                    retry_after_ms: Some(1),
                }),
            )
            .unwrap_err();
        assert_eq!(error.field, "governance.currency");

        let mut invalid_layer = collector();
        let error = invalid_layer
            .try_record(
                ExecutionStage::Patch,
                0,
                DiagnosticDetailV1::PatchLayer(PatchLayerDetailV1 {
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
        assert_eq!(events[0].kind(), DiagnosticEventKindV1::AclAllowed);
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
        assert_eq!(events.len(), MAX_PATCH_DETAIL_EVENTS_V1 + 1);
        assert!(
            events[..100]
                .iter()
                .all(|event| event.kind() == DiagnosticEventKindV1::PatchConflict)
        );
        assert!(
            events[100..200]
                .iter()
                .all(|event| event.kind() == DiagnosticEventKindV1::PatchRuleApplied)
        );
        assert!(
            events[200..246]
                .iter()
                .all(|event| event.kind() == DiagnosticEventKindV1::PatchRuleOverridden)
        );
        let DiagnosticDetailV1::CollectionTruncated(detail) = events.last().unwrap().detail()
        else {
            panic!("last event must describe truncation")
        };
        assert_eq!(detail.observed, 300);
        assert_eq!(detail.recorded, 246);
        assert_eq!(detail.omitted, 54);
        assert_eq!(detail.omitted_conflict, 0);
        assert_eq!(detail.omitted_applied, 0);
        assert_eq!(detail.omitted_overridden, 54);
    }

    #[test]
    fn complete_budget_boundary_reaches_256_only_when_truncation_is_required() {
        let mut exact = collector();
        exact
            .record_patch_details(
                ExecutionStage::Patch,
                1,
                std::iter::empty(),
                (0..MAX_PATCH_DETAIL_EVENTS_V1).map(applied),
                std::iter::empty(),
            )
            .unwrap();
        let exact = exact.into_events();
        assert_eq!(exact.len(), 246);
        assert!(
            exact
                .iter()
                .all(|event| event.kind() != DiagnosticEventKindV1::CollectionTruncated)
        );

        let mut overflow = collector();
        overflow
            .record_patch_details(
                ExecutionStage::Patch,
                1,
                std::iter::empty(),
                (0..MAX_PATCH_DETAIL_EVENTS_V1 + 1).map(applied),
                std::iter::empty(),
            )
            .unwrap();
        let overflow = overflow.into_events();
        assert_eq!(overflow.len(), 247);
        assert_eq!(
            overflow.last().unwrap().kind(),
            DiagnosticEventKindV1::CollectionTruncated
        );
    }

    #[test]
    fn patch_247_and_larger_batches_keep_exact_category_counts() {
        for total in [247usize, 257, 1_024] {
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
            let DiagnosticDetailV1::CollectionTruncated(detail) = events.last().unwrap().detail()
            else {
                panic!("overflow must end with truncation")
            };
            assert_eq!(detail.observed, total as u64);
            assert_eq!(detail.recorded, MAX_PATCH_DETAIL_EVENTS_V1 as u32);
            assert_eq!(detail.omitted, (total - MAX_PATCH_DETAIL_EVENTS_V1) as u64);
            assert_eq!(detail.omitted_applied, detail.omitted);
            assert_eq!(detail.omitted_overridden, 0);
            assert_eq!(detail.omitted_conflict, 0);
        }
    }

    #[test]
    fn full_contract_budget_retains_late_non_patch_decisions_and_caps_at_256() {
        let mut collector = collector();
        collector
            .try_record(ExecutionStage::Authentication, 1, acl_allowed())
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Capability,
                2,
                DiagnosticDetailV1::SourceSelected(SourceSelectedDetailV1 {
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
        collector
            .try_record(
                ExecutionStage::Patch,
                3,
                DiagnosticDetailV1::PatchEvaluated(PatchEvaluatedDetailV1 {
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
                    DiagnosticDetailV1::PatchLayer(PatchLayerDetailV1 {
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
                DiagnosticDetailV1::GovernanceAdmitted,
            )
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Materialize,
                5,
                DiagnosticDetailV1::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                    strategy: ProviderKeySelectionStrategyV1::Queue,
                    eligible_count: 1,
                    provider_key_id: 1,
                }),
            )
            .unwrap();

        let events = collector.into_events();
        assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V1);
        assert_eq!(
            events[253].kind(),
            DiagnosticEventKindV1::GovernanceAdmitted
        );
        assert_eq!(
            events[254].kind(),
            DiagnosticEventKindV1::ProviderKeySelected
        );
        assert_eq!(
            events[255].kind(),
            DiagnosticEventKindV1::CollectionTruncated
        );
        assert_eq!(events[255].sequence(), 256);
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
