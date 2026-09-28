use serde::{Deserialize, Serialize};

use crate::{
    enums::{DownstreamProtocol, RequestPatchOperation, RequestPatchPlacement},
    {
        request_evidence::{
            TRANSFORM_DIAGNOSTIC_LIMIT, TransformAction, TransformFailureOrigin,
            TransformOutcomeKind, TransformPhase, TransformReasonCode, TransformSemanticUnit,
        },
        usage::v2::{UsageQuantityKey, UsageV2IssueReason},
    },
};

use super::contract::{
    DiagnosticEventKindV5, DiagnosticScopeV5, DiagnosticSummaryV1, DiagnosticTextV1,
    DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V5, MAX_PATCH_LAYER_EVENTS_V5,
    MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V5, invalid,
};

use crate::channel::{ApiRequestContractId, ChannelType, FrozenChannelApiIdentity};
use crate::request_evidence::ChannelApiSelectionReason;
use crate::request_patch::RequestPatchApplicability;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelApiPlanningFailureV2 {
    InstanceUnavailable,
    UnsupportedOperation,
    NoLegalApi,
    AmbiguousApi,
    UnsupportedRequestContract,
    InvalidPatch,
    UnsupportedControlField,
    CriticalSemanticMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelApiSelectedDetailV3 {
    pub identity: FrozenChannelApiIdentity,
    pub downstream_protocol: DownstreamProtocol,
    pub reason: ChannelApiSelectionReason,
    pub total_count: u32,
    pub eligible_count: u32,
    pub protocol_match_count: u32,
    pub generation_selection: Option<crate::request_evidence::FrozenGenerationSelection>,
}

impl ChannelApiSelectedDetailV3 {
    pub fn capture(
        snapshot: &crate::request_evidence::SelectedChannelApiSnapshot,
        downstream_protocol: DownstreamProtocol,
    ) -> Result<Self, DiagnosticValidationError> {
        use crate::request_evidence::GenerationCandidateDisposition;
        let selection = snapshot.generation_selection();
        let desired = match downstream_protocol {
            DownstreamProtocol::Openai => crate::enums::UpstreamProtocol::Openai,
            DownstreamProtocol::Responses => crate::enums::UpstreamProtocol::Responses,
            DownstreamProtocol::Anthropic => crate::enums::UpstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini => crate::enums::UpstreamProtocol::Gemini,
        };
        let rules = snapshot
            .identity()
            .rules_definition()
            .map_err(|_| invalid("channel.identity", "requires supported frozen rules"))?;
        let (total_count, eligible_count, protocol_match_count) = if let Some(proof) = selection {
            let eligible: Vec<_> = proof
                .candidates()
                .iter()
                .filter(|candidate| {
                    matches!(
                        candidate.disposition,
                        GenerationCandidateDisposition::Eligible { .. }
                    )
                })
                .collect();
            (
                proof.candidates().len() as u32,
                eligible.len() as u32,
                eligible
                    .iter()
                    .filter(|candidate| {
                        rules
                            .api(candidate.api_id)
                            .is_ok_and(|api| api.request_contract.wire_protocol() == desired)
                    })
                    .count() as u32,
            )
        } else {
            (
                1,
                1,
                u32::from(snapshot.identity().request_contract().wire_protocol() == desired),
            )
        };
        let result = Self {
            identity: snapshot.identity(),
            downstream_protocol,
            reason: snapshot.selection_reason(),
            total_count,
            eligible_count,
            protocol_match_count,
            generation_selection: selection.cloned(),
        };
        DiagnosticDetailV5::ChannelApiSelected(result.clone()).validate()?;
        Ok(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelApiPlanningFailedDetailV3 {
    pub provider_id: i64,
    pub channel_type: ChannelType,
    pub operation: crate::enums::RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub failure: ChannelApiPlanningFailureV2,
    pub total_count: u32,
    pub eligible_count: u32,
    pub protocol_match_count: u32,
    pub generation_planning_failure:
        Option<crate::request_evidence::FrozenGenerationPlanningFailure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AclDecisionOriginV1 {
    Rule,
    Default,
}

impl AclDecisionOriginV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "RULE",
            Self::Default => "DEFAULT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AclEffectV1 {
    Allow,
    Deny,
}

impl AclEffectV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Deny => "DENY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AclRuleScopeV1 {
    Provider,
    Model,
}

impl AclRuleScopeV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "PROVIDER",
            Self::Model => "MODEL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AclDecisionDetailV1 {
    pub origin: AclDecisionOriginV1,
    pub effect: AclEffectV1,
    pub rule_id: Option<i64>,
    pub rule_scope: Option<AclRuleScopeV1>,
}

impl AclDecisionDetailV1 {
    pub fn rule(rule_id: i64, rule_scope: AclRuleScopeV1, effect: AclEffectV1) -> Self {
        Self {
            origin: AclDecisionOriginV1::Rule,
            effect,
            rule_id: Some(rule_id),
            rule_scope: Some(rule_scope),
        }
    }

    pub fn default(effect: AclEffectV1) -> Self {
        Self {
            origin: AclDecisionOriginV1::Default,
            effect,
            rule_id: None,
            rule_scope: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GovernanceDimensionV1 {
    UserEnabled,
    Rpm,
    Concurrency,
    DailyRequests,
    DailyTokens,
    MonthlyTokens,
}

impl GovernanceDimensionV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserEnabled => "USER_ENABLED",
            Self::Rpm => "RPM",
            Self::Concurrency => "CONCURRENCY",
            Self::DailyRequests => "DAILY_REQUESTS",
            Self::DailyTokens => "DAILY_TOKENS",
            Self::MonthlyTokens => "MONTHLY_TOKENS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GovernanceFailureKindV1 {
    RuntimeStateUnavailable,
}

impl GovernanceFailureKindV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeStateUnavailable => "RUNTIME_STATE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GovernanceRejectedDetailV1 {
    pub dimension: GovernanceDimensionV1,
    pub limit: i64,
    pub observed: i64,
    pub retry_after_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GovernanceFailedDetailV1 {
    pub failure: GovernanceFailureKindV1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderKeySelectionStrategyV1 {
    Queue,
    Random,
}

impl ProviderKeySelectionStrategyV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "QUEUE",
            Self::Random => "RANDOM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderKeySelectionFailureV1 {
    NoEnabledKey,
    RuntimeStateUnavailable,
}

impl ProviderKeySelectionFailureV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoEnabledKey => "NO_ENABLED_KEY",
            Self::RuntimeStateUnavailable => "RUNTIME_STATE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderKeySelectedDetailV1 {
    pub strategy: ProviderKeySelectionStrategyV1,
    pub eligible_count: u32,
    pub provider_key_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderKeySelectionFailedDetailV1 {
    pub strategy: ProviderKeySelectionStrategyV1,
    pub eligible_count: u32,
    pub failure: ProviderKeySelectionFailureV1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchVariantOriginV2 {
    ProviderBase,
    ModelBase,
    ProviderSuffix,
    ModelSuffix,
}

impl PatchVariantOriginV2 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderBase => "PROVIDER_BASE",
            Self::ModelBase => "MODEL_BASE",
            Self::ProviderSuffix => "PROVIDER_SUFFIX",
            Self::ModelSuffix => "MODEL_SUFFIX",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchEvaluationFailureKindV2 {
    Conflict,
    InvalidConfiguration,
}

impl PatchEvaluationFailureKindV2 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Conflict => "CONFLICT",
            Self::InvalidConfiguration => "INVALID_CONFIGURATION",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchLayerStatusV1 {
    Effective,
    Overridden,
    Conflicted,
    Masked,
    Dormant,
}

impl PatchLayerStatusV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Effective => "EFFECTIVE",
            Self::Overridden => "OVERRIDDEN",
            Self::Conflicted => "CONFLICTED",
            Self::Masked => "MASKED",
            Self::Dormant => "DORMANT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchTargetRelationV1 {
    Equal,
    LowerAncestorOfHigher,
    LowerDescendantOfHigher,
}

impl PatchTargetRelationV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "EQUAL",
            Self::LowerAncestorOfHigher => "LOWER_ANCESTOR_OF_HIGHER",
            Self::LowerDescendantOfHigher => "LOWER_DESCENDANT_OF_HIGHER",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchEvaluatedDetailV2 {
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub applicability: RequestPatchApplicability,
    pub model_id: Option<i64>,
    pub suffix: Option<DiagnosticTextV1>,
    pub executable: bool,
    pub relevant_layer_count: u32,
    pub applied_count: u32,
    pub overridden_count: u32,
    pub conflict_count: u32,
    pub failure: Option<PatchEvaluationFailureKindV2>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchLayerDetailV2 {
    pub applicability: RequestPatchApplicability,
    pub variant_id: i64,
    pub version_id: i64,
    pub origin: PatchVariantOriginV2,
    pub status: PatchLayerStatusV1,
    pub rule_count: u32,
    pub enabled: bool,
    pub tombstone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRuleAppliedDetailV2 {
    pub variant_id: i64,
    pub version_id: i64,
    pub rule_ordinal: u16,
    pub origin: PatchVariantOriginV2,
    pub placement: RequestPatchPlacement,
    pub target: DiagnosticTextV1,
    pub action: RequestPatchOperation,
    pub application_order: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRuleOverriddenDetailV2 {
    pub variant_id: i64,
    pub version_id: i64,
    pub rule_ordinal: u16,
    pub origin: PatchVariantOriginV2,
    pub placement: RequestPatchPlacement,
    pub target: DiagnosticTextV1,
    pub action: RequestPatchOperation,
    pub effective_variant_id: i64,
    pub effective_version_id: i64,
    pub effective_rule_ordinal: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchConflictDetailV2 {
    pub lower_variant_id: i64,
    pub lower_version_id: i64,
    pub lower_rule_ordinal: u16,
    pub lower_origin: PatchVariantOriginV2,
    pub higher_variant_id: i64,
    pub higher_version_id: i64,
    pub higher_rule_ordinal: u16,
    pub higher_origin: PatchVariantOriginV2,
    pub placement: RequestPatchPlacement,
    pub lower_target: DiagnosticTextV1,
    pub higher_target: DiagnosticTextV1,
    pub target_relation: PatchTargetRelationV1,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionTruncatedDetailV1 {
    pub limit: u32,
    pub observed: u64,
    pub recorded: u32,
    pub omitted: u64,
    pub omitted_applied: u64,
    pub omitted_overridden: u64,
    pub omitted_conflict: u64,
}

pub use crate::request_evidence::TransformSegmentV3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformSegmentSummaryDetailV3 {
    pub segment: TransformSegmentV3,
    pub total_fact_count: u64,
    pub internal_retained_count: u32,
    pub internal_dropped_count: u64,
    pub issue_group_retained_count: u32,
    pub omitted_fatal_issue_fact_count: u64,
    pub omitted_reject_issue_fact_count: u64,
    pub omitted_major_loss_issue_fact_count: u64,
    pub omitted_observation_degraded_issue_fact_count: u64,
    pub omitted_minor_loss_issue_fact_count: u64,
    pub passthrough_count: u64,
    pub lossless_count: u64,
    pub controlled_loss_minor_count: u64,
    pub controlled_loss_major_count: u64,
    pub explicit_reject_count: u64,
    pub fatal_error_count: u64,
    pub observation_degraded_count: u64,
    pub highest_outcome: TransformOutcomeKind,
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
        if self.issue_group_retained_count as usize > MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V5 {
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
        let expected_highest = TransformOutcomeKind::SUMMARY_PRIORITY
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformIssueDetailV3 {
    pub segment: TransformSegmentV3,
    pub phase: TransformPhase,
    pub semantic_unit: TransformSemanticUnit,
    pub outcome: TransformOutcomeKind,
    pub action: TransformAction,
    pub reason_code: TransformReasonCode,
    pub occurrence_count: u64,
    pub first_internal_sequence: u64,
    pub failure_origin: Option<TransformFailureOrigin>,
}

impl TransformIssueDetailV3 {
    pub(super) fn validate(&self) -> Result<(), DiagnosticValidationError> {
        if self.occurrence_count == 0 {
            return Err(invalid(
                "transform.issue.occurrence_count",
                "must be positive",
            ));
        }
        if self.first_internal_sequence == 0 {
            return Err(invalid(
                "transform.issue.first_internal_sequence",
                "must start at one",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageObservationDegradedDetailV1 {
    pub reason: UsageV2IssueReason,
    pub quantity_key: Option<UsageQuantityKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillingDiagnosticReasonV1 {
    ModelFree,
    RateCardNotReady,
    FxRateMissing,
    FxPairMissing,
    CreditBalanceExhausted,
    CreditStateUnavailable,
    SettlementUnknown,
}

impl BillingDiagnosticReasonV1 {
    #[cfg(any(test, feature = "test-support"))]
    pub const ALL: [Self; 7] = [
        Self::ModelFree,
        Self::RateCardNotReady,
        Self::FxRateMissing,
        Self::FxPairMissing,
        Self::CreditBalanceExhausted,
        Self::CreditStateUnavailable,
        Self::SettlementUnknown,
    ];

    pub const fn as_str(self) -> &'static str {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingDecisionDetailV1 {
    pub reason: BillingDiagnosticReasonV1,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "detail_kind",
    content = "detail",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum DiagnosticDetailV5 {
    ChannelApiSelected(ChannelApiSelectedDetailV3),
    ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3),
    AclAllowed(AclDecisionDetailV1),
    AclDenied(AclDecisionDetailV1),
    GovernanceAdmitted,
    GovernanceRejected(GovernanceRejectedDetailV1),
    GovernanceFailed(GovernanceFailedDetailV1),
    ProviderKeySelected(ProviderKeySelectedDetailV1),
    ProviderKeySelectionFailed(ProviderKeySelectionFailedDetailV1),
    PatchEvaluated(PatchEvaluatedDetailV2),
    PatchLayer(PatchLayerDetailV2),
    PatchRuleApplied(PatchRuleAppliedDetailV2),
    PatchRuleOverridden(PatchRuleOverriddenDetailV2),
    PatchConflict(PatchConflictDetailV2),
    TransformSegmentSummarized(TransformSegmentSummaryDetailV3),
    TransformIssueGrouped(TransformIssueDetailV3),
    UsageObservationDegraded(UsageObservationDegradedDetailV1),
    BillingDecision(BillingDecisionDetailV1),
    CollectionTruncated(CollectionTruncatedDetailV1),
}

impl DiagnosticDetailV5 {
    pub const fn scope(&self) -> DiagnosticScopeV5 {
        match self {
            Self::ChannelApiSelected(_) | Self::ChannelApiPlanningFailed(_) => {
                DiagnosticScopeV5::ChannelApi
            }
            Self::AclAllowed(_) | Self::AclDenied(_) => DiagnosticScopeV5::ApiKeyAcl,
            Self::GovernanceAdmitted | Self::GovernanceRejected(_) | Self::GovernanceFailed(_) => {
                DiagnosticScopeV5::ApiKeyGovernance
            }
            Self::ProviderKeySelected(_) | Self::ProviderKeySelectionFailed(_) => {
                DiagnosticScopeV5::ProviderKey
            }
            Self::PatchEvaluated(_)
            | Self::PatchLayer(_)
            | Self::PatchRuleApplied(_)
            | Self::PatchRuleOverridden(_)
            | Self::PatchConflict(_) => DiagnosticScopeV5::RequestPatch,
            Self::TransformSegmentSummarized(_) | Self::TransformIssueGrouped(_) => {
                DiagnosticScopeV5::Transform
            }
            Self::UsageObservationDegraded(_) => DiagnosticScopeV5::Usage,
            Self::BillingDecision(_) => DiagnosticScopeV5::Billing,
            Self::CollectionTruncated(_) => DiagnosticScopeV5::Evidence,
        }
    }

    pub const fn kind(&self) -> DiagnosticEventKindV5 {
        match self {
            Self::ChannelApiSelected(_) => DiagnosticEventKindV5::ChannelApiSelected,
            Self::ChannelApiPlanningFailed(_) => DiagnosticEventKindV5::ChannelApiPlanningFailed,
            Self::AclAllowed(_) => DiagnosticEventKindV5::AclAllowed,
            Self::AclDenied(_) => DiagnosticEventKindV5::AclDenied,
            Self::GovernanceAdmitted => DiagnosticEventKindV5::GovernanceAdmitted,
            Self::GovernanceRejected(_) => DiagnosticEventKindV5::GovernanceRejected,
            Self::GovernanceFailed(_) => DiagnosticEventKindV5::GovernanceFailed,
            Self::ProviderKeySelected(_) => DiagnosticEventKindV5::ProviderKeySelected,
            Self::ProviderKeySelectionFailed(_) => {
                DiagnosticEventKindV5::ProviderKeySelectionFailed
            }
            Self::PatchEvaluated(_) => DiagnosticEventKindV5::PatchEvaluated,
            Self::PatchLayer(_) => DiagnosticEventKindV5::PatchLayer,
            Self::PatchRuleApplied(_) => DiagnosticEventKindV5::PatchRuleApplied,
            Self::PatchRuleOverridden(_) => DiagnosticEventKindV5::PatchRuleOverridden,
            Self::PatchConflict(_) => DiagnosticEventKindV5::PatchConflict,
            Self::TransformSegmentSummarized(_) => {
                DiagnosticEventKindV5::TransformSegmentSummarized
            }
            Self::TransformIssueGrouped(_) => DiagnosticEventKindV5::TransformIssueGrouped,
            Self::UsageObservationDegraded(_) => DiagnosticEventKindV5::UsageObservationDegraded,
            Self::BillingDecision(_) => DiagnosticEventKindV5::BillingDecision,
            Self::CollectionTruncated(_) => DiagnosticEventKindV5::CollectionTruncated,
        }
    }

    pub fn validate(&self) -> Result<(), DiagnosticValidationError> {
        match self {
            Self::ChannelApiSelected(detail) => {
                let rules = detail
                    .identity
                    .rules_definition()
                    .map_err(|_| invalid("channel.identity", "requires supported frozen rules"))?;
                let frozen_api = rules
                    .api(detail.identity.api().api_id)
                    .map_err(|_| invalid("channel.identity", "must identify a declared API"))?;
                if detail.reason == ChannelApiSelectionReason::AdminDiagnostic {
                    if detail.generation_selection.is_some()
                        || detail.total_count != 1
                        || detail.eligible_count != 1
                    {
                        return Err(invalid(
                            "channel.selection",
                            "ADMIN_DIAGNOSTIC requires one explicit API without a normal selection proof",
                        ));
                    }
                } else if frozen_api
                    .operations
                    .contains(&crate::enums::RequestOperation::Conversation)
                {
                    let proof = detail.generation_selection.as_ref().ok_or_else(|| {
                        invalid("channel.selection", "generation proof is required")
                    })?;
                    proof
                        .validate_target(
                            detail.identity,
                            detail.downstream_protocol,
                            detail.reason.try_into().map_err(|_| {
                                invalid("channel.reason", "requires a current generation reason")
                            })?,
                        )
                        .map_err(|_| invalid("channel.selection", "must match frozen selection"))?;
                    let eligible_count = proof.candidates().iter().filter(|candidate| matches!(candidate.disposition, crate::request_evidence::GenerationCandidateDisposition::Eligible { .. })).count();
                    let protocol_match_count = proof.candidates().iter().filter(|candidate| {
                        matches!(candidate.disposition, crate::request_evidence::GenerationCandidateDisposition::Eligible { .. })
                            && rules.api(candidate.api_id).is_ok_and(|api| {
                                let desired = match detail.downstream_protocol {
                                    DownstreamProtocol::Openai => crate::enums::UpstreamProtocol::Openai,
                                    DownstreamProtocol::Responses => crate::enums::UpstreamProtocol::Responses,
                                    DownstreamProtocol::Anthropic => crate::enums::UpstreamProtocol::Anthropic,
                                    DownstreamProtocol::Gemini => crate::enums::UpstreamProtocol::Gemini,
                                };
                                api.request_contract.wire_protocol() == desired
                            })
                    }).count();
                    if usize::try_from(detail.total_count).ok() != Some(proof.candidates().len())
                        || usize::try_from(detail.eligible_count).ok() != Some(eligible_count)
                        || usize::try_from(detail.protocol_match_count).ok()
                            != Some(protocol_match_count)
                    {
                        return Err(invalid(
                            "channel.counts",
                            "must match the complete frozen candidate proof",
                        ));
                    }
                } else if detail.generation_selection.is_some()
                    || detail.reason != ChannelApiSelectionReason::OnlyLegalApi
                {
                    return Err(invalid(
                        "channel.selection",
                        "utility requires ONLY_LEGAL_API without generation proof",
                    ));
                }
                validate_channel_counts(
                    detail.identity.api().channel_type,
                    detail.identity.rules_version(),
                    detail.total_count,
                    detail.eligible_count,
                    detail.protocol_match_count,
                )?;
                if detail.eligible_count == 0 {
                    return Err(invalid(
                        "channel.eligible_count",
                        "must be positive for a selected API",
                    ));
                }
                if (detail.reason == ChannelApiSelectionReason::OnlyLegalApi
                    && detail.eligible_count != 1)
                    || (detail.reason == ChannelApiSelectionReason::ChannelDefault
                        && detail
                            .identity
                            .rules_definition()
                            .map_err(|_| {
                                invalid("channel.identity", "must identify a declared API")
                            })?
                            .initial_default_api()
                            != detail.identity.api().api_id)
                {
                    return Err(invalid(
                        "channel.reason",
                        "must agree with the eligible set and selected API",
                    ));
                }
                if detail.reason == ChannelApiSelectionReason::ProtocolMatch {
                    let wire = match detail.downstream_protocol {
                        DownstreamProtocol::Openai => crate::enums::UpstreamProtocol::Openai,
                        DownstreamProtocol::Responses => crate::enums::UpstreamProtocol::Responses,
                        DownstreamProtocol::Anthropic => crate::enums::UpstreamProtocol::Anthropic,
                        DownstreamProtocol::Gemini => crate::enums::UpstreamProtocol::Gemini,
                    };
                    if detail.protocol_match_count == 0
                        || detail.identity.request_contract().wire_protocol() != wire
                    {
                        return Err(invalid(
                            "channel.protocol_match_count",
                            "must identify a genuinely matching selected wire",
                        ));
                    }
                }
                Ok(())
            }
            Self::ChannelApiPlanningFailed(detail) => {
                if let Some(proof) = &detail.generation_planning_failure {
                    if detail.failure != ChannelApiPlanningFailureV2::NoLegalApi
                        || detail.operation != crate::enums::RequestOperation::Conversation
                        || proof.policy().provider_id() != detail.provider_id
                        || proof.policy().channel_type() != detail.channel_type
                        || proof.downstream_protocol() != detail.downstream_protocol
                        || usize::try_from(detail.total_count).ok()
                            != Some(proof.candidates().len())
                        || detail.eligible_count != 0
                        || detail.protocol_match_count != 0
                    {
                        return Err(invalid(
                            "channel.planning_failure",
                            "must match the frozen no-legal candidate proof",
                        ));
                    }
                } else if detail.failure == ChannelApiPlanningFailureV2::NoLegalApi
                    && detail.operation == crate::enums::RequestOperation::Conversation
                {
                    return Err(invalid(
                        "channel.planning_failure",
                        "no-legal generation requires the frozen policy and exclusions",
                    ));
                }
                positive_id("channel.provider_id", detail.provider_id)?;
                if (detail.failure == ChannelApiPlanningFailureV2::NoLegalApi
                    && detail.eligible_count != 0)
                    || (detail.failure == ChannelApiPlanningFailureV2::AmbiguousApi
                        && detail.eligible_count < 2)
                {
                    return Err(invalid(
                        "channel.failure",
                        "must agree with the eligible API count",
                    ));
                }
                validate_channel_counts(
                    detail.channel_type,
                    detail
                        .generation_planning_failure
                        .as_ref()
                        .map(|proof| proof.policy().rules_version())
                        .unwrap_or(crate::channel::CHANNEL_RULES_VERSION),
                    detail.total_count,
                    detail.eligible_count,
                    detail.protocol_match_count,
                )
            }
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
                positive_id("patch.version_id", detail.version_id)?;
                if detail.rule_ordinal == 0 {
                    return Err(invalid("patch.rule_ordinal", "must start at one"));
                }
                if detail.application_order == 0 {
                    return Err(invalid("patch.application_order", "must start at one"));
                }
                Ok(())
            }
            Self::PatchRuleOverridden(detail) => {
                positive_id("patch.variant_id", detail.variant_id)?;
                positive_id("patch.version_id", detail.version_id)?;
                positive_id("patch.effective_variant_id", detail.effective_variant_id)?;
                positive_id("patch.effective_version_id", detail.effective_version_id)?;
                if detail.rule_ordinal == 0 || detail.effective_rule_ordinal == 0 {
                    return Err(invalid("patch.rule_ordinal", "must start at one"));
                }
                Ok(())
            }
            Self::PatchConflict(detail) => {
                positive_id("patch.lower_variant_id", detail.lower_variant_id)?;
                positive_id("patch.lower_version_id", detail.lower_version_id)?;
                positive_id("patch.higher_variant_id", detail.higher_variant_id)?;
                positive_id("patch.higher_version_id", detail.higher_version_id)?;
                if detail.lower_rule_ordinal == 0 || detail.higher_rule_ordinal == 0 {
                    return Err(invalid("patch.rule_ordinal", "must start at one"));
                }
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
            Self::UsageObservationDegraded(_) => Ok(()),
            Self::BillingDecision(_) => Ok(()),
            Self::CollectionTruncated(detail) => validate_truncation(detail),
        }
    }

    pub fn summary(&self) -> DiagnosticSummaryV1 {
        let value = match self {
            Self::ChannelApiSelected(detail) => format!(
                "Selected {:?}/{:?} for instance {} ({}, {}/{} eligible, {} protocol matches).",
                detail.identity.api().channel_type,
                detail.identity.api().api_id,
                detail.identity.provider_id(),
                detail.reason.as_str(),
                detail.eligible_count,
                detail.total_count,
                detail.protocol_match_count,
            ),
            Self::ChannelApiPlanningFailed(detail) => format!(
                "Channel API planning failed for instance {} ({:?}, {}/{} eligible, {} protocol matches).",
                detail.provider_id,
                detail.failure,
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
                "Evaluated Request Patch for instance {} ({} layers, {} applied, {} overridden, {} conflicts, executable {}).",
                detail.provider_id,
                detail.relevant_layer_count,
                detail.applied_count,
                detail.overridden_count,
                detail.conflict_count,
                detail.executable,
            ),
            Self::PatchLayer(detail) => format!(
                "Request Patch Variant {} Version {} from {} is {} with {} rules.",
                detail.variant_id,
                detail.version_id,
                detail.origin.as_str(),
                detail.status.as_str(),
                detail.rule_count,
            ),
            Self::PatchRuleApplied(detail) => format!(
                "Applied Request Patch rule {} from Variant {} Version {} at order {}.",
                detail.rule_ordinal, detail.variant_id, detail.version_id, detail.application_order,
            ),
            Self::PatchRuleOverridden(detail) => format!(
                "Request Patch rule {} from Variant {} Version {} was overridden by rule {} from Variant {} Version {}.",
                detail.rule_ordinal,
                detail.variant_id,
                detail.version_id,
                detail.effective_rule_ordinal,
                detail.effective_variant_id,
                detail.effective_version_id,
            ),
            Self::PatchConflict(detail) => format!(
                "Request Patch rule {} from Variant {} Version {} conflicts with rule {} from Variant {} Version {} ({}).",
                detail.lower_rule_ordinal,
                detail.lower_variant_id,
                detail.lower_version_id,
                detail.higher_rule_ordinal,
                detail.higher_variant_id,
                detail.higher_version_id,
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
                "Usage observation degraded for {}{}.",
                detail.reason.as_str(),
                if detail.quantity_key.is_some() {
                    " on one typed quantity"
                } else {
                    ""
                },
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

fn validate_channel_counts(
    channel_type: ChannelType,
    rules_version: crate::channel::ChannelRulesVersion,
    total_count: u32,
    eligible_count: u32,
    protocol_match_count: u32,
) -> Result<(), DiagnosticValidationError> {
    let frozen = crate::channel::channel_rules_definition(channel_type, rules_version)
        .map_err(|_| invalid("channel.channel_type", "requires supported frozen rules"))?;
    if usize::try_from(total_count)
        .ok()
        .is_none_or(|count| count > frozen.apis().len())
    {
        return Err(invalid(
            "channel.total_count",
            "cannot exceed the finite code-owned API set",
        ));
    }
    if eligible_count > total_count {
        return Err(invalid(
            "channel.eligible_count",
            "cannot exceed total_count",
        ));
    }
    if protocol_match_count > eligible_count {
        return Err(invalid(
            "channel.protocol_match_count",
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
    detail: &PatchEvaluatedDetailV2,
) -> Result<(), DiagnosticValidationError> {
    positive_id("patch.provider_id", detail.provider_id)?;
    if !detail.request_contract.accepts_patch() {
        return Err(invalid(
            "patch.request_contract",
            "utility contracts do not accept Patch",
        ));
    }
    if detail.executable && detail.applicability != RequestPatchApplicability::Applicable {
        return Err(invalid(
            "patch.applicability",
            "inapplicable Patch cannot be executable",
        ));
    }
    if let Some(model_id) = detail.model_id {
        positive_id("patch.model_id", model_id)?;
    }
    if detail.relevant_layer_count as usize > MAX_PATCH_LAYER_EVENTS_V5 {
        return Err(invalid("patch.relevant_layer_count", "cannot exceed four"));
    }
    if detail.executable == detail.failure.is_some() {
        return Err(invalid(
            "patch.failure",
            "must be absent exactly when evaluation is executable",
        ));
    }
    if (detail.executable && detail.conflict_count != 0)
        || (detail.failure == Some(PatchEvaluationFailureKindV2::Conflict)
            && detail.conflict_count == 0)
    {
        return Err(invalid(
            "patch.conflict_count",
            "must agree with executability and conflict failure",
        ));
    }
    Ok(())
}

fn validate_patch_layer(detail: &PatchLayerDetailV2) -> Result<(), DiagnosticValidationError> {
    positive_id("patch.variant_id", detail.variant_id)?;
    positive_id("patch.version_id", detail.version_id)?;
    if detail.tombstone {
        if detail.enabled || detail.origin != PatchVariantOriginV2::ModelSuffix {
            return Err(invalid(
                "patch.tombstone",
                "must be a disabled MODEL_SUFFIX Variant",
            ));
        }
    }
    if !detail.enabled
        && !matches!(
            detail.status,
            PatchLayerStatusV1::Dormant | PatchLayerStatusV1::Masked
        )
    {
        return Err(invalid(
            "patch.status",
            "disabled layers must remain dormant or masked",
        ));
    }
    Ok(())
}

fn validate_truncation(
    detail: &CollectionTruncatedDetailV1,
) -> Result<(), DiagnosticValidationError> {
    if detail.limit as usize != MAX_DIAGNOSTIC_EVENTS_V5 {
        return Err(invalid("truncation.limit", "must equal the V5 event cap"));
    }
    if detail.recorded as usize >= MAX_DIAGNOSTIC_EVENTS_V5
        || u64::from(detail.recorded).checked_add(detail.omitted) != Some(detail.observed)
    {
        return Err(invalid(
            "truncation.counts",
            "recorded plus omitted must equal observed",
        ));
    }
    if detail.omitted == 0
        || detail
            .omitted_applied
            .checked_add(detail.omitted_overridden)
            .and_then(|sum| sum.checked_add(detail.omitted_conflict))
            .is_none_or(|sum| sum > detail.omitted)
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
