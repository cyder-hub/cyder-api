use serde::Serialize;

use crate::{
    domain::{
        request_evidence::{
            TRANSFORM_DIAGNOSTIC_LIMIT, TransformAction, TransformFailureOrigin,
            TransformOutcomeKind, TransformPhase, TransformReasonCode, TransformSemanticUnit,
        },
        usage::{UsageFieldSet, UsageIssueReason},
    },
    schema::enum_def::{DownstreamProtocol, RequestPatchOperation, RequestPatchPlacement},
};

use super::contract::{
    DiagnosticEventKindV3, DiagnosticScopeV3, DiagnosticSummaryV1, DiagnosticTextV1,
    DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V3, MAX_PATCH_LAYER_EVENTS_V3,
    MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V3, invalid,
};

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

    pub(super) const fn is_response(self) -> bool {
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

    pub(super) fn validate(&self) -> Result<(), DiagnosticValidationError> {
        if self.total_fact_count == 0 {
            return Err(invalid(
                "transform.total_fact_count",
                "must be positive for an observed segment",
            ));
        }
        if self.internal_retained_count as usize > TRANSFORM_DIAGNOSTIC_LIMIT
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
    pub(super) fn validate(&self) -> Result<(), DiagnosticValidationError> {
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
