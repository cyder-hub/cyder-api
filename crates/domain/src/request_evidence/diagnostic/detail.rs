use crate::usage::observation::UsageIssueReason;
use serde::{Deserialize, Serialize};

use crate::{
    enums::{DownstreamProtocol, RequestPatchOperation, RequestPatchPlacement},
    usage::observation::UsageQuantityKey,
};

use super::contract::{
    DiagnosticEventKind, DiagnosticScope, DiagnosticSummary, DiagnosticText,
    DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS, MAX_PATCH_LAYER_EVENTS, invalid,
};

use crate::channel::{ApiRequestContractId, ChannelType, FrozenChannelApiIdentity};
use crate::request_evidence::ChannelApiSelectionReason;
use crate::request_patch::RequestPatchApplicability;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelApiPlanningFailure {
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
pub struct ChannelApiSelectedDetail {
    pub identity: FrozenChannelApiIdentity,
    pub downstream_protocol: DownstreamProtocol,
    pub reason: ChannelApiSelectionReason,
    pub total_count: u32,
    pub eligible_count: u32,
    pub protocol_match_count: u32,
    pub generation_selection: Option<crate::request_evidence::FrozenGenerationSelection>,
}

impl ChannelApiSelectedDetail {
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
        let rules = snapshot.identity().api().channel_type.definition();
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
        DiagnosticDetail::ChannelApiSelected(result.clone()).validate()?;
        Ok(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelApiPlanningFailedDetail {
    pub provider_id: i64,
    pub channel_type: ChannelType,
    pub operation: crate::enums::RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub failure: ChannelApiPlanningFailure,
    pub total_count: u32,
    pub eligible_count: u32,
    pub protocol_match_count: u32,
    pub generation_planning_failure:
        Option<crate::request_evidence::FrozenGenerationPlanningFailure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GovernanceDimension {
    UserEnabled,
    Rpm,
    Concurrency,
}

impl GovernanceDimension {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserEnabled => "USER_ENABLED",
            Self::Rpm => "RPM",
            Self::Concurrency => "CONCURRENCY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GovernanceFailureKind {
    RuntimeStateUnavailable,
}

impl GovernanceFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeStateUnavailable => "RUNTIME_STATE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GovernanceRejectedDetail {
    pub dimension: GovernanceDimension,
    pub limit: i64,
    pub observed: i64,
    pub retry_after_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GovernanceFailedDetail {
    pub failure: GovernanceFailureKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderKeySelectionStrategy {
    Queue,
    Random,
}

impl ProviderKeySelectionStrategy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "QUEUE",
            Self::Random => "RANDOM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderKeySelectionFailure {
    NoEnabledKey,
    RuntimeStateUnavailable,
}

impl ProviderKeySelectionFailure {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoEnabledKey => "NO_ENABLED_KEY",
            Self::RuntimeStateUnavailable => "RUNTIME_STATE_UNAVAILABLE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderKeySelectedDetail {
    pub strategy: ProviderKeySelectionStrategy,
    pub eligible_count: u32,
    pub provider_key_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderKeySelectionFailedDetail {
    pub strategy: ProviderKeySelectionStrategy,
    pub eligible_count: u32,
    pub failure: ProviderKeySelectionFailure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchVariantOrigin {
    ProviderBase,
    ModelBase,
    ProviderSuffix,
    ModelSuffix,
}

impl PatchVariantOrigin {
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
pub enum PatchEvaluationFailureKind {
    Conflict,
    InvalidConfiguration,
}

impl PatchEvaluationFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Conflict => "CONFLICT",
            Self::InvalidConfiguration => "INVALID_CONFIGURATION",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchLayerStatus {
    Effective,
    Overridden,
    Conflicted,
    Masked,
    Dormant,
}

impl PatchLayerStatus {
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
pub enum PatchTargetRelation {
    Equal,
    LowerAncestorOfHigher,
    LowerDescendantOfHigher,
}

impl PatchTargetRelation {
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
pub struct PatchEvaluatedDetail {
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub applicability: RequestPatchApplicability,
    pub model_id: Option<i64>,
    pub suffix: Option<DiagnosticText>,
    pub executable: bool,
    pub relevant_layer_count: u32,
    pub applied_count: u32,
    pub overridden_count: u32,
    pub conflict_count: u32,
    pub failure: Option<PatchEvaluationFailureKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchLayerDetail {
    pub applicability: RequestPatchApplicability,
    pub variant_id: i64,
    pub version_id: i64,
    pub origin: PatchVariantOrigin,
    pub status: PatchLayerStatus,
    pub rule_count: u32,
    pub enabled: bool,
    pub tombstone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRuleAppliedDetail {
    pub variant_id: i64,
    pub version_id: i64,
    pub rule_ordinal: u16,
    pub origin: PatchVariantOrigin,
    pub placement: RequestPatchPlacement,
    pub target: DiagnosticText,
    pub action: RequestPatchOperation,
    pub application_order: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRuleOverriddenDetail {
    pub variant_id: i64,
    pub version_id: i64,
    pub rule_ordinal: u16,
    pub origin: PatchVariantOrigin,
    pub placement: RequestPatchPlacement,
    pub target: DiagnosticText,
    pub action: RequestPatchOperation,
    pub effective_variant_id: i64,
    pub effective_version_id: i64,
    pub effective_rule_ordinal: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchConflictDetail {
    pub lower_variant_id: i64,
    pub lower_version_id: i64,
    pub lower_rule_ordinal: u16,
    pub lower_origin: PatchVariantOrigin,
    pub higher_variant_id: i64,
    pub higher_version_id: i64,
    pub higher_rule_ordinal: u16,
    pub higher_origin: PatchVariantOrigin,
    pub placement: RequestPatchPlacement,
    pub lower_target: DiagnosticText,
    pub higher_target: DiagnosticText,
    pub target_relation: PatchTargetRelation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionTruncatedDetail {
    pub limit: u32,
    pub observed: u64,
    pub recorded: u32,
    pub omitted: u64,
    pub omitted_applied: u64,
    pub omitted_overridden: u64,
    pub omitted_conflict: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageObservationDegradedDetail {
    pub reason: UsageIssueReason,
    pub quantity_key: Option<UsageQuantityKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillingDiagnosticReason {
    ModelFree,
    RateCardNotReady,
    FxRateMissing,
    FxPairMissing,
    CreditBalanceExhausted,
    CreditStateUnavailable,
    SettlementUnknown,
}

impl BillingDiagnosticReason {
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
pub struct BillingDecisionDetail {
    pub reason: BillingDiagnosticReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "detail_kind",
    content = "detail",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum DiagnosticDetail {
    ChannelApiSelected(ChannelApiSelectedDetail),
    ChannelApiPlanningFailed(ChannelApiPlanningFailedDetail),
    GovernanceAdmitted,
    GovernanceRejected(GovernanceRejectedDetail),
    GovernanceFailed(GovernanceFailedDetail),
    ProviderKeySelected(ProviderKeySelectedDetail),
    ProviderKeySelectionFailed(ProviderKeySelectionFailedDetail),
    PatchEvaluated(PatchEvaluatedDetail),
    PatchLayer(PatchLayerDetail),
    PatchRuleApplied(PatchRuleAppliedDetail),
    PatchRuleOverridden(PatchRuleOverriddenDetail),
    PatchConflict(PatchConflictDetail),
    UsageObservationDegraded(UsageObservationDegradedDetail),
    BillingDecision(BillingDecisionDetail),
    CollectionTruncated(CollectionTruncatedDetail),
}

impl DiagnosticDetail {
    pub const fn scope(&self) -> DiagnosticScope {
        match self {
            Self::ChannelApiSelected(_) | Self::ChannelApiPlanningFailed(_) => {
                DiagnosticScope::ChannelApi
            }
            Self::GovernanceAdmitted | Self::GovernanceRejected(_) | Self::GovernanceFailed(_) => {
                DiagnosticScope::UserGovernance
            }
            Self::ProviderKeySelected(_) | Self::ProviderKeySelectionFailed(_) => {
                DiagnosticScope::ProviderKey
            }
            Self::PatchEvaluated(_)
            | Self::PatchLayer(_)
            | Self::PatchRuleApplied(_)
            | Self::PatchRuleOverridden(_)
            | Self::PatchConflict(_) => DiagnosticScope::RequestPatch,
            Self::UsageObservationDegraded(_) => DiagnosticScope::Usage,
            Self::BillingDecision(_) => DiagnosticScope::Billing,
            Self::CollectionTruncated(_) => DiagnosticScope::Evidence,
        }
    }

    pub const fn kind(&self) -> DiagnosticEventKind {
        match self {
            Self::ChannelApiSelected(_) => DiagnosticEventKind::ChannelApiSelected,
            Self::ChannelApiPlanningFailed(_) => DiagnosticEventKind::ChannelApiPlanningFailed,
            Self::GovernanceAdmitted => DiagnosticEventKind::GovernanceAdmitted,
            Self::GovernanceRejected(_) => DiagnosticEventKind::GovernanceRejected,
            Self::GovernanceFailed(_) => DiagnosticEventKind::GovernanceFailed,
            Self::ProviderKeySelected(_) => DiagnosticEventKind::ProviderKeySelected,
            Self::ProviderKeySelectionFailed(_) => DiagnosticEventKind::ProviderKeySelectionFailed,
            Self::PatchEvaluated(_) => DiagnosticEventKind::PatchEvaluated,
            Self::PatchLayer(_) => DiagnosticEventKind::PatchLayer,
            Self::PatchRuleApplied(_) => DiagnosticEventKind::PatchRuleApplied,
            Self::PatchRuleOverridden(_) => DiagnosticEventKind::PatchRuleOverridden,
            Self::PatchConflict(_) => DiagnosticEventKind::PatchConflict,
            Self::UsageObservationDegraded(_) => DiagnosticEventKind::UsageObservationDegraded,
            Self::BillingDecision(_) => DiagnosticEventKind::BillingDecision,
            Self::CollectionTruncated(_) => DiagnosticEventKind::CollectionTruncated,
        }
    }

    pub fn validate(&self) -> Result<(), DiagnosticValidationError> {
        match self {
            Self::ChannelApiSelected(detail) => {
                let rules = detail.identity.api().channel_type.definition();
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
                if detail.reason == ChannelApiSelectionReason::OnlyLegalApi
                    && detail.eligible_count != 1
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
                    if detail.failure != ChannelApiPlanningFailure::NoLegalApi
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
                } else if detail.failure == ChannelApiPlanningFailure::NoLegalApi
                    && detail.operation == crate::enums::RequestOperation::Conversation
                {
                    return Err(invalid(
                        "channel.planning_failure",
                        "no-legal generation requires the frozen policy and exclusions",
                    ));
                }
                positive_id("channel.provider_id", detail.provider_id)?;
                if (detail.failure == ChannelApiPlanningFailure::NoLegalApi
                    && detail.eligible_count != 0)
                    || (detail.failure == ChannelApiPlanningFailure::AmbiguousApi
                        && detail.eligible_count < 2)
                {
                    return Err(invalid(
                        "channel.failure",
                        "must agree with the eligible API count",
                    ));
                }
                validate_channel_counts(
                    detail.channel_type,
                    detail.total_count,
                    detail.eligible_count,
                    detail.protocol_match_count,
                )
            }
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
                if detail.failure == ProviderKeySelectionFailure::NoEnabledKey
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
            Self::UsageObservationDegraded(_) => Ok(()),
            Self::BillingDecision(_) => Ok(()),
            Self::CollectionTruncated(detail) => validate_truncation(detail),
        }
    }

    pub fn summary(&self) -> DiagnosticSummary {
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
            Self::GovernanceAdmitted => "User governance admitted the request.".to_string(),
            Self::GovernanceRejected(detail) => format!(
                "User governance rejected the request on {} (observed {}, limit {}).",
                detail.dimension.as_str(),
                detail.observed,
                detail.limit,
            ),
            Self::GovernanceFailed(detail) => format!(
                "User governance evaluation failed ({}).",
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
        DiagnosticSummary::from_template(value)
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
    total_count: u32,
    eligible_count: u32,
    protocol_match_count: u32,
) -> Result<(), DiagnosticValidationError> {
    let definition = channel_type.definition();
    if usize::try_from(total_count)
        .ok()
        .is_none_or(|count| count > definition.apis.len())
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

fn validate_governance_rejection(
    detail: &GovernanceRejectedDetail,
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
    detail: &PatchEvaluatedDetail,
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
    if detail.relevant_layer_count as usize > MAX_PATCH_LAYER_EVENTS {
        return Err(invalid("patch.relevant_layer_count", "cannot exceed four"));
    }
    if detail.executable == detail.failure.is_some() {
        return Err(invalid(
            "patch.failure",
            "must be absent exactly when evaluation is executable",
        ));
    }
    if (detail.executable && detail.conflict_count != 0)
        || (detail.failure == Some(PatchEvaluationFailureKind::Conflict)
            && detail.conflict_count == 0)
    {
        return Err(invalid(
            "patch.conflict_count",
            "must agree with executability and conflict failure",
        ));
    }
    Ok(())
}

fn validate_patch_layer(detail: &PatchLayerDetail) -> Result<(), DiagnosticValidationError> {
    positive_id("patch.variant_id", detail.variant_id)?;
    positive_id("patch.version_id", detail.version_id)?;
    if detail.tombstone {
        if detail.enabled || detail.origin != PatchVariantOrigin::ModelSuffix {
            return Err(invalid(
                "patch.tombstone",
                "must be a disabled MODEL_SUFFIX Variant",
            ));
        }
    }
    if !detail.enabled
        && !matches!(
            detail.status,
            PatchLayerStatus::Dormant | PatchLayerStatus::Masked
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
    detail: &CollectionTruncatedDetail,
) -> Result<(), DiagnosticValidationError> {
    if detail.limit as usize != MAX_DIAGNOSTIC_EVENTS {
        return Err(invalid("truncation.limit", "must equal the event cap"));
    }
    if detail.recorded as usize >= MAX_DIAGNOSTIC_EVENTS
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
