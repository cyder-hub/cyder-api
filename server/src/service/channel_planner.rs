use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity, ChannelRulesVersion},
    enums::{DownstreamProtocol, RequestOperation, UpstreamProtocol},
    request_evidence::{
        ChannelApiPlanningFailureV2, ChannelApiSelectionReason, TransformFailureOrigin,
        TransformReasonCode, TransformSemanticUnit,
    },
    request_patch::RequestPatchEvaluation,
};
use cyder_transform::{
    GenerationLossLevel, GenerationRequestAssessment, TransformContext, TransformFailure,
    TransformOutcomeSummary, assess_generation_request,
};
use serde_json::Value;

use crate::service::{
    cache::types::{CacheModel, CacheProvider, CacheProviderKey},
    request_patch::resolve_request_patch_plan,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelPlanningFailure {
    InstanceUnavailable,
    UnsupportedOperation,
    CredentialUnavailable,
    NoLegalApi,
    AmbiguousApi,
    UnsupportedRequestContract,
    InvalidPatch,
    UnsupportedControlField,
    CriticalSemanticMismatch,
}

impl ChannelPlanningFailure {
    pub const fn evidence_kind(self) -> ChannelApiPlanningFailureV2 {
        match self {
            Self::InstanceUnavailable | Self::CredentialUnavailable => {
                ChannelApiPlanningFailureV2::InstanceUnavailable
            }
            Self::UnsupportedOperation => ChannelApiPlanningFailureV2::UnsupportedOperation,
            Self::NoLegalApi => ChannelApiPlanningFailureV2::NoLegalApi,
            Self::AmbiguousApi => ChannelApiPlanningFailureV2::AmbiguousApi,
            Self::UnsupportedRequestContract => {
                ChannelApiPlanningFailureV2::UnsupportedRequestContract
            }
            Self::InvalidPatch => ChannelApiPlanningFailureV2::InvalidPatch,
            Self::UnsupportedControlField => ChannelApiPlanningFailureV2::UnsupportedControlField,
            Self::CriticalSemanticMismatch => ChannelApiPlanningFailureV2::CriticalSemanticMismatch,
        }
    }

    pub const fn as_key(self) -> &'static str {
        match self {
            Self::InstanceUnavailable => "instance_unavailable",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::CredentialUnavailable => "credential_unavailable",
            Self::NoLegalApi => "no_legal_api",
            Self::AmbiguousApi => "ambiguous_api",
            Self::UnsupportedRequestContract => "unsupported_request_contract",
            Self::InvalidPatch => "invalid_patch",
            Self::UnsupportedControlField => "unsupported_control_field",
            Self::CriticalSemanticMismatch => "critical_semantic_mismatch",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChannelPlanningCounts {
    pub total_count: u32,
    pub eligible_count: u32,
    pub protocol_match_count: u32,
    pub compatible_credential_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelCandidateDisposition {
    Eligible,
    UnsupportedOperation,
    CredentialUnavailable,
    InvalidPatch,
    SemanticRejected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelCandidateTrace {
    pub api: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub disposition: ChannelCandidateDisposition,
    pub loss_level: Option<GenerationLossLevel>,
    pub transform_origin: Option<TransformFailureOrigin>,
    pub transform_unit: Option<TransformSemanticUnit>,
    pub transform_reason: Option<TransformReasonCode>,
}

#[derive(Clone, Debug)]
pub struct ChannelPlanningError {
    pub failure: ChannelPlanningFailure,
    pub counts: ChannelPlanningCounts,
    pub trace: Vec<ChannelCandidateTrace>,
    pub transform_failure: Option<(ChannelApiIdentity, TransformFailure)>,
    pub request_patch_failure: Option<RequestPatchEvaluation>,
}

struct EligibleCandidate {
    identity: ChannelApiIdentity,
    request_contract: ApiRequestContractId,
    loss_level: GenerationLossLevel,
    is_default_generation: bool,
    request_patch: Option<RequestPatchEvaluation>,
    generation_assessment: Option<GenerationRequestAssessment>,
    generation_summary: Option<TransformOutcomeSummary>,
}

/// A body-independent answer to “which channel APIs could serve this operation?”.
/// It deliberately carries no winner: request-aware planning must still prove
/// semantic legality and rank loss before selecting one API.
#[derive(Debug, Clone)]
pub struct StaticChannelApiCandidate {
    pub identity: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub request_patch: Option<RequestPatchEvaluation>,
}

#[derive(Debug, Clone)]
pub struct StaticChannelApiSet {
    pub rules_version: ChannelRulesVersion,
    pub candidates: Vec<StaticChannelApiCandidate>,
    pub trace: Vec<ChannelCandidateTrace>,
}

#[derive(Debug, Clone)]
pub struct StaticChannelApiError {
    pub failure: ChannelPlanningFailure,
    pub trace: Vec<ChannelCandidateTrace>,
    pub request_patch_failure: Option<RequestPatchEvaluation>,
}

pub struct StaticChannelApiInput<'a> {
    pub provider: &'a CacheProvider,
    pub model: &'a CacheModel,
    pub request_patch_variants: &'a [cyder_domain::request_patch::CatalogRequestPatchVariant],
    pub requested_patch_suffix: Option<&'a str>,
    pub operation: RequestOperation,
    pub is_stream: bool,
}

pub fn evaluate_static_channel_apis(
    input: StaticChannelApiInput<'_>,
) -> Result<StaticChannelApiSet, StaticChannelApiError> {
    let definition = input.provider.channel_type.definition();
    let mut trace = definition
        .apis
        .iter()
        .map(|api| ChannelCandidateTrace {
            api: ChannelApiIdentity {
                channel_type: definition.channel_type,
                api_id: api.id,
            },
            request_contract: api.request_contract,
            disposition: ChannelCandidateDisposition::UnsupportedOperation,
            loss_level: None,
            transform_origin: None,
            transform_unit: None,
            transform_reason: None,
        })
        .collect::<Vec<_>>();
    let fail = |failure, trace| StaticChannelApiError {
        failure,
        trace,
        request_patch_failure: None,
    };

    if input.provider.id <= 0
        || input.provider.version_id <= 0
        || input.model.id <= 0
        || input.model.version_id <= 0
        || input.model.provider_id != input.provider.id
        || !input.provider.is_enabled
        || !input.model.is_enabled
        || input.provider.channel_type != input.provider.channel_config.channel_type()
        || definition.validate().is_err()
        || input
            .provider
            .channel_config
            .validate_version(
                input.provider.channel_type,
                input.provider.config_structure_version,
            )
            .is_err()
        || input.provider.channel_config.resolved_api_root().is_err()
    {
        return Err(fail(ChannelPlanningFailure::InstanceUnavailable, trace));
    }
    if definition
        .validate_model_operation(input.model.model_kind, input.operation)
        .is_err()
    {
        return Err(fail(ChannelPlanningFailure::UnsupportedOperation, trace));
    }
    if input.requested_patch_suffix.is_some() && input.operation != RequestOperation::Generation {
        return Err(fail(ChannelPlanningFailure::InvalidPatch, trace));
    }

    let mut candidates = Vec::new();
    let mut saw_invalid_patch = false;
    let mut request_patch_failure: Option<RequestPatchEvaluation> = None;
    for (index, api) in definition.apis.iter().enumerate() {
        if api.operation != input.operation || (input.is_stream && !api.supports_streaming) {
            continue;
        }
        let identity = ChannelApiIdentity {
            channel_type: definition.channel_type,
            api_id: api.id,
        };
        let request_patch = if api.request_contract.accepts_patch() {
            let evaluation = resolve_request_patch_plan(
                input.request_patch_variants,
                input.provider.id,
                input.provider.channel_type,
                api.request_contract,
                Some(input.model.id),
                input.requested_patch_suffix,
            );
            if !evaluation.executable {
                let relevant_layers = evaluation
                    .layers
                    .iter()
                    .filter(|layer| layer.variant_id.is_some())
                    .count();
                let retained_layers = request_patch_failure.as_ref().map_or(0, |retained| {
                    retained
                        .layers
                        .iter()
                        .filter(|layer| layer.variant_id.is_some())
                        .count()
                });
                if relevant_layers > retained_layers {
                    request_patch_failure = Some(evaluation.clone());
                }
                saw_invalid_patch = true;
                trace[index].disposition = ChannelCandidateDisposition::InvalidPatch;
                continue;
            }
            Some(evaluation)
        } else if input.requested_patch_suffix.is_some() {
            saw_invalid_patch = true;
            trace[index].disposition = ChannelCandidateDisposition::InvalidPatch;
            continue;
        } else {
            None
        };
        trace[index].disposition = ChannelCandidateDisposition::Eligible;
        candidates.push(StaticChannelApiCandidate {
            identity,
            request_contract: api.request_contract,
            request_patch,
        });
    }
    if candidates.is_empty() {
        return Err(StaticChannelApiError {
            failure: if saw_invalid_patch {
                ChannelPlanningFailure::InvalidPatch
            } else {
                ChannelPlanningFailure::NoLegalApi
            },
            trace,
            request_patch_failure,
        });
    }
    Ok(StaticChannelApiSet {
        rules_version: definition.rules_version,
        candidates,
        trace,
    })
}

/// Immutable request-aware API choice. It contains the one transform proof and
/// one Patch plan for the selected API, never the rejected candidate bodies.
pub struct ChannelApiPlan {
    identity: ChannelApiIdentity,
    request_contract: ApiRequestContractId,
    rules_version: ChannelRulesVersion,
    selection_reason: ChannelApiSelectionReason,
    counts: ChannelPlanningCounts,
    request_patch: Option<RequestPatchEvaluation>,
    generation_assessment: Option<GenerationRequestAssessment>,
    generation_summary: Option<TransformOutcomeSummary>,
    trace: Vec<ChannelCandidateTrace>,
}

impl std::fmt::Debug for ChannelApiPlan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ChannelApiPlan")
            .field("identity", &self.identity)
            .field("request_contract", &self.request_contract)
            .field("rules_version", &self.rules_version)
            .field("selection_reason", &self.selection_reason)
            .field("counts", &self.counts)
            .field("request_patch", &self.request_patch.is_some())
            .field("generation_body", &"<redacted>")
            .field("trace", &self.trace)
            .finish()
    }
}

impl ChannelApiPlan {
    pub const fn identity(&self) -> ChannelApiIdentity {
        self.identity
    }

    pub const fn request_contract(&self) -> ApiRequestContractId {
        self.request_contract
    }

    pub const fn rules_version(&self) -> ChannelRulesVersion {
        self.rules_version
    }

    pub const fn selection_reason(&self) -> ChannelApiSelectionReason {
        self.selection_reason
    }

    pub const fn counts(&self) -> ChannelPlanningCounts {
        self.counts
    }

    pub fn request_patch(&self) -> Option<&RequestPatchEvaluation> {
        self.request_patch.as_ref()
    }

    pub fn generation_assessment(&self) -> Option<&GenerationRequestAssessment> {
        self.generation_assessment.as_ref()
    }

    pub fn generation_summary(&self) -> Option<&TransformOutcomeSummary> {
        self.generation_summary.as_ref()
    }

    pub fn into_generation_assessment(self) -> Option<GenerationRequestAssessment> {
        self.generation_assessment
    }

    pub fn trace(&self) -> &[ChannelCandidateTrace] {
        &self.trace
    }
}

pub struct ChannelPlanningInput<'a> {
    pub provider: &'a CacheProvider,
    pub model: &'a CacheModel,
    pub credentials: &'a [CacheProviderKey],
    pub request_patch_variants: &'a [cyder_domain::request_patch::CatalogRequestPatchVariant],
    pub requested_patch_suffix: Option<&'a str>,
    pub downstream_protocol: DownstreamProtocol,
    pub operation: RequestOperation,
    pub request_body: Option<&'a Value>,
    pub upstream_model: &'a str,
    pub is_stream: bool,
    pub transform_context: &'a TransformContext,
}

pub fn plan_channel_api(
    input: ChannelPlanningInput<'_>,
) -> Result<ChannelApiPlan, ChannelPlanningError> {
    let definition = input.provider.channel_type.definition();
    let total_count = count(definition.apis.len());
    let fail = |failure,
                trace: Vec<ChannelCandidateTrace>,
                eligible_count,
                protocol_matches,
                credentials,
                transform_failure,
                request_patch_failure| {
        Err(ChannelPlanningError {
            failure,
            counts: ChannelPlanningCounts {
                total_count,
                eligible_count,
                protocol_match_count: protocol_matches,
                compatible_credential_count: credentials,
            },
            trace,
            transform_failure,
            request_patch_failure,
        })
    };
    let static_set = match evaluate_static_channel_apis(StaticChannelApiInput {
        provider: input.provider,
        model: input.model,
        request_patch_variants: input.request_patch_variants,
        requested_patch_suffix: input.requested_patch_suffix,
        operation: input.operation,
        is_stream: input.is_stream,
    }) {
        Ok(set) => set,
        Err(error) => {
            return fail(
                error.failure,
                error.trace,
                0,
                0,
                0,
                None,
                error.request_patch_failure,
            );
        }
    };
    let mut trace = static_set.trace;

    let compatible_credential_count = count(
        input
            .credentials
            .iter()
            .filter(|credential| {
                credential.provider_id == input.provider.id
                    && credential.credential_form == definition.credential_form
            })
            .count(),
    );
    if compatible_credential_count == 0 {
        for candidate in &mut trace {
            if candidate.disposition == ChannelCandidateDisposition::Eligible {
                candidate.disposition = ChannelCandidateDisposition::CredentialUnavailable;
            }
        }
        return fail(
            ChannelPlanningFailure::CredentialUnavailable,
            trace,
            0,
            0,
            compatible_credential_count,
            None,
            None,
        );
    }

    let mut eligible = Vec::new();
    let mut transform_failures = Vec::new();
    let mut representative_transform_failure = None;
    for candidate in static_set.candidates {
        let index = trace
            .iter()
            .position(|entry| entry.api == candidate.identity)
            .expect("static candidate originates from this trace");
        let (assessment, generation_summary) = if input.operation == RequestOperation::Generation {
            let Some(body) = input.request_body else {
                return fail(
                    ChannelPlanningFailure::UnsupportedRequestContract,
                    trace,
                    0,
                    0,
                    compatible_credential_count,
                    None,
                    None,
                );
            };
            match assess_generation_request(
                input.transform_context,
                body.clone(),
                input.downstream_protocol,
                candidate.identity,
                input.upstream_model,
                input.is_stream,
            ) {
                Ok(success) => (Some(success.value), Some(success.summary)),
                Err(error) => {
                    trace[index].disposition = ChannelCandidateDisposition::SemanticRejected;
                    trace[index].transform_origin = Some(error.origin);
                    trace[index].transform_unit = Some(error.semantic_unit);
                    trace[index].transform_reason = Some(error.reason_code);
                    if representative_transform_failure.is_none() {
                        representative_transform_failure =
                            Some((candidate.identity, error.clone()));
                    }
                    transform_failures.push(error);
                    continue;
                }
            }
        } else {
            (None, None)
        };
        let loss_level = assessment.as_ref().map_or(
            GenerationLossLevel::Lossless,
            GenerationRequestAssessment::loss_level,
        );
        trace[index].disposition = ChannelCandidateDisposition::Eligible;
        trace[index].loss_level = Some(loss_level);
        eligible.push(EligibleCandidate {
            identity: candidate.identity,
            request_contract: candidate.request_contract,
            loss_level,
            is_default_generation: candidate
                .identity
                .definition()
                .expect("static candidate definition is valid")
                .is_default_generation,
            request_patch: candidate.request_patch,
            generation_assessment: assessment,
            generation_summary,
        });
    }

    if eligible.is_empty() {
        let failure = if !transform_failures.is_empty() {
            classify_transform_failures(&transform_failures)
        } else {
            ChannelPlanningFailure::NoLegalApi
        };
        return fail(
            failure,
            trace,
            0,
            0,
            compatible_credential_count,
            representative_transform_failure,
            None,
        );
    }

    let desired_wire = downstream_wire(input.downstream_protocol);
    let eligible_count = count(eligible.len());
    let protocol_match_count = count(
        eligible
            .iter()
            .filter(|candidate| candidate.request_contract.wire_protocol() == desired_wire)
            .count(),
    );
    let (selected_index, selection_reason) =
        select_candidate(&eligible, desired_wire).map_err(|_| ChannelPlanningError {
            failure: ChannelPlanningFailure::AmbiguousApi,
            counts: ChannelPlanningCounts {
                total_count,
                eligible_count,
                protocol_match_count,
                compatible_credential_count,
            },
            trace: trace.clone(),
            transform_failure: None,
            request_patch_failure: None,
        })?;
    let selected = eligible.swap_remove(selected_index);
    Ok(ChannelApiPlan {
        identity: selected.identity,
        request_contract: selected.request_contract,
        rules_version: static_set.rules_version,
        selection_reason,
        counts: ChannelPlanningCounts {
            total_count,
            eligible_count,
            protocol_match_count,
            compatible_credential_count,
        },
        request_patch: selected.request_patch,
        generation_assessment: selected.generation_assessment,
        generation_summary: selected.generation_summary,
        trace,
    })
}

fn select_candidate(
    candidates: &[EligibleCandidate],
    desired_wire: UpstreamProtocol,
) -> Result<(usize, ChannelApiSelectionReason), ()> {
    if candidates.len() == 1 {
        return Ok((0, ChannelApiSelectionReason::OnlyLegalApi));
    }
    let best_loss = candidates
        .iter()
        .map(|candidate| candidate.loss_level)
        .min()
        .ok_or(())?;
    let loss_winners = candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.loss_level == best_loss)
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if loss_winners.len() == 1 {
        return Ok((loss_winners[0], ChannelApiSelectionReason::LowestLoss));
    }
    let protocol_winners = loss_winners
        .iter()
        .copied()
        .filter(|index| candidates[*index].request_contract.wire_protocol() == desired_wire)
        .collect::<Vec<_>>();
    if protocol_winners.len() == 1 {
        return Ok((
            protocol_winners[0],
            ChannelApiSelectionReason::ProtocolMatch,
        ));
    }
    let finalists = if protocol_winners.is_empty() {
        loss_winners
    } else {
        protocol_winners
    };
    let defaults = finalists
        .into_iter()
        .filter(|index| candidates[*index].is_default_generation)
        .collect::<Vec<_>>();
    match defaults.as_slice() {
        [index] => Ok((*index, ChannelApiSelectionReason::ChannelDefault)),
        _ => Err(()),
    }
}

fn classify_transform_failures(failures: &[TransformFailure]) -> ChannelPlanningFailure {
    if failures
        .iter()
        .all(|failure| failure.reason_code == TransformReasonCode::InvalidProtocolShape)
    {
        return ChannelPlanningFailure::UnsupportedRequestContract;
    }
    if failures.iter().any(|failure| {
        matches!(
            failure.reason_code,
            TransformReasonCode::UnknownSemanticUnit
                | TransformReasonCode::UnsupportedTopK
                | TransformReasonCode::UnsupportedToolDefinitions
                | TransformReasonCode::UnsupportedToolRoleMessage
                | TransformReasonCode::UnsupportedStructuredError
                | TransformReasonCode::UnsupportedRefusal
                | TransformReasonCode::UnsupportedContent
                | TransformReasonCode::UnsupportedImageDetail
        )
    }) {
        ChannelPlanningFailure::UnsupportedControlField
    } else {
        ChannelPlanningFailure::CriticalSemanticMismatch
    }
}

pub const fn downstream_wire(protocol: DownstreamProtocol) -> UpstreamProtocol {
    match protocol {
        DownstreamProtocol::Openai => UpstreamProtocol::Openai,
        DownstreamProtocol::Responses => UpstreamProtocol::Responses,
        DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[path = "channel_planner/tests.rs"]
mod tests;
