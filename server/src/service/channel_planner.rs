use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity, ChannelRulesVersion},
    enums::{DownstreamProtocol, RequestOperation, UpstreamProtocol},
    request_evidence::{
        ChannelApiPlanningFailureV2, ChannelApiSelectionReason, FrozenGenerationApiPolicy,
        FrozenGenerationPlanningFailure, FrozenGenerationPlanningFailureInput,
        FrozenGenerationSelection, GenerationCandidateDisposition, GenerationCandidateEvidence,
        GenerationCandidateExclusion, GenerationCandidateLoss, TransformFailureOrigin,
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
    Disabled,
    StreamingUnsupported,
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
    pub generation_planning_failure: Option<FrozenGenerationPlanningFailure>,
}

struct EligibleCandidate {
    identity: ChannelApiIdentity,
    request_contract: ApiRequestContractId,
    request_patch: Option<RequestPatchEvaluation>,
    generation_assessment: Option<GenerationRequestAssessment>,
    generation_summary: Option<TransformOutcomeSummary>,
}

/// A body-independent answer to “which channel APIs could serve this operation?”.
/// It deliberately carries no winner: request-aware planning must still prove
/// semantic legality before selecting one API from the frozen instance policy.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplicitDiagnosticChannelApi {
    pub identity: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub rules_version: ChannelRulesVersion,
}

/// Validates an administrator-selected API against the saved target without
/// applying ordinary enabled/default selection policy. Capability, ACL,
/// credential, Patch, and evidence checks remain owned by the diagnostic
/// target resolver.
pub fn evaluate_explicit_diagnostic_channel_api(
    provider: &CacheProvider,
    model: &CacheModel,
    api: ChannelApiIdentity,
    operation: RequestOperation,
    is_stream: bool,
) -> Result<ExplicitDiagnosticChannelApi, ChannelPlanningFailure> {
    let definition = provider.channel_type.definition();
    if provider.id <= 0
        || provider.version_id <= 0
        || model.id <= 0
        || model.version_id <= 0
        || model.provider_id != provider.id
        || api.channel_type != provider.channel_type
        || provider.channel_type != provider.channel_config.channel_type()
        || definition.validate().is_err()
        || provider
            .channel_config
            .validate_version(provider.channel_type, provider.config_structure_version)
            .is_err()
        || provider.channel_config.resolved_api_root().is_err()
    {
        return Err(ChannelPlanningFailure::InstanceUnavailable);
    }
    let selected = definition
        .api(api.api_id)
        .map_err(|_| ChannelPlanningFailure::NoLegalApi)?;
    if !selected.implements_operation(operation) {
        return Err(ChannelPlanningFailure::UnsupportedOperation);
    }
    if is_stream && !selected.supports_streaming {
        return Err(ChannelPlanningFailure::UnsupportedRequestContract);
    }
    Ok(ExplicitDiagnosticChannelApi {
        identity: api,
        request_contract: selected.request_contract,
        rules_version: definition.rules_version,
    })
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
    if !input.model.supports_operation(input.operation) {
        return Err(fail(ChannelPlanningFailure::UnsupportedOperation, trace));
    }
    if input.requested_patch_suffix.is_some()
        && !matches!(
            input.operation,
            RequestOperation::Conversation
                | RequestOperation::ImageGeneration
                | RequestOperation::ImageEdit
        )
    {
        return Err(fail(ChannelPlanningFailure::InvalidPatch, trace));
    }

    let mut candidates = Vec::new();
    let mut saw_invalid_patch = false;
    let mut request_patch_failure: Option<RequestPatchEvaluation> = None;
    for (index, api) in definition.apis.iter().enumerate() {
        if !api.implements_operation(input.operation) {
            continue;
        }
        if input.operation == RequestOperation::Conversation
            && input
                .provider
                .channel_config
                .generation_api_policy()
                .disabled_apis()
                .contains(&api.id)
        {
            trace[index].disposition = ChannelCandidateDisposition::Disabled;
            continue;
        }
        if input.is_stream && !api.supports_streaming {
            trace[index].disposition = ChannelCandidateDisposition::StreamingUnsupported;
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
    generation_api_policy: FrozenGenerationApiPolicy,
    generation_selection: Option<FrozenGenerationSelection>,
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
    pub fn generation_api_policy(&self) -> &FrozenGenerationApiPolicy {
        &self.generation_api_policy
    }
    pub fn generation_selection(&self) -> Option<&FrozenGenerationSelection> {
        self.generation_selection.as_ref()
    }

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

pub struct DiagnosticChannelPlanningInput<'a> {
    pub provider: &'a CacheProvider,
    pub model: &'a CacheModel,
    pub identity: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub rules_version: ChannelRulesVersion,
    pub request_patch: Option<&'a RequestPatchEvaluation>,
    pub original_policy: &'a FrozenGenerationApiPolicy,
    pub downstream_protocol: DownstreamProtocol,
    pub operation: RequestOperation,
    pub request_body: Option<&'a Value>,
    pub upstream_model: &'a str,
    pub is_stream: bool,
    pub transform_context: &'a TransformContext,
}

/// Builds the request-aware transform plan for one already-validated explicit
/// diagnostic API. It does not run normal API selection or credential choice.
pub fn plan_diagnostic_channel_api(
    input: DiagnosticChannelPlanningInput<'_>,
) -> Result<ChannelApiPlan, ChannelPlanningError> {
    let mut trace = vec![ChannelCandidateTrace {
        api: input.identity,
        request_contract: input.request_contract,
        disposition: ChannelCandidateDisposition::Eligible,
        loss_level: None,
        transform_origin: None,
        transform_unit: None,
        transform_reason: None,
    }];
    let (generation_assessment, generation_summary) =
        if input.operation == RequestOperation::Conversation {
            let Some(body) = input.request_body else {
                return Err(ChannelPlanningError {
                    generation_planning_failure: None,
                    failure: ChannelPlanningFailure::UnsupportedRequestContract,
                    counts: ChannelPlanningCounts::default(),
                    trace,
                    transform_failure: None,
                    request_patch_failure: None,
                });
            };
            match assess_generation_request(
                input.transform_context,
                body.clone(),
                input.downstream_protocol,
                input.identity,
                input.upstream_model,
                input.is_stream,
                input.provider.channel_config.request_policy(),
            ) {
                Ok(success) => {
                    trace[0].loss_level = Some(success.value.loss_level());
                    (Some(success.value), Some(success.summary))
                }
                Err(error) => {
                    trace[0].disposition = ChannelCandidateDisposition::SemanticRejected;
                    trace[0].transform_origin = Some(error.origin);
                    trace[0].transform_unit = Some(error.semantic_unit);
                    trace[0].transform_reason = Some(error.reason_code);
                    let failure = classify_transform_failures(std::slice::from_ref(&error));
                    return Err(ChannelPlanningError {
                        generation_planning_failure: None,
                        failure,
                        counts: ChannelPlanningCounts {
                            total_count: 1,
                            eligible_count: 0,
                            protocol_match_count: 0,
                            compatible_credential_count: 1,
                        },
                        trace,
                        transform_failure: Some((input.identity, error)),
                        request_patch_failure: None,
                    });
                }
            }
        } else {
            (None, None)
        };
    Ok(ChannelApiPlan {
        generation_api_policy: input.original_policy.clone(),
        generation_selection: None,
        identity: input.identity,
        request_contract: input.request_contract,
        rules_version: input.rules_version,
        selection_reason: ChannelApiSelectionReason::AdminDiagnostic,
        counts: ChannelPlanningCounts {
            total_count: 1,
            eligible_count: 1,
            protocol_match_count: u32::from(
                input.request_contract.wire_protocol()
                    == downstream_wire(input.downstream_protocol),
            ),
            compatible_credential_count: 1,
        },
        request_patch: input.request_patch.cloned(),
        generation_assessment,
        generation_summary,
        trace,
    })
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
    let total_count = count(if input.operation == RequestOperation::Conversation {
        definition
            .apis
            .iter()
            .filter(|api| api.implements_operation(RequestOperation::Conversation))
            .count()
    } else {
        definition.apis.len()
    });
    let fail = |failure,
                trace: Vec<ChannelCandidateTrace>,
                eligible_count,
                protocol_matches,
                credentials,
                transform_failure,
                request_patch_failure| {
        let generation_planning_failure = if input.operation == RequestOperation::Conversation
            && matches!(
                failure,
                ChannelPlanningFailure::NoLegalApi
                    | ChannelPlanningFailure::InvalidPatch
                    | ChannelPlanningFailure::UnsupportedControlField
                    | ChannelPlanningFailure::CriticalSemanticMismatch
                    | ChannelPlanningFailure::UnsupportedRequestContract
            )
            && trace
                .iter()
                .filter(|candidate| {
                    candidate
                        .request_contract
                        .implemented_operations()
                        .contains(&RequestOperation::Conversation)
                })
                .all(|candidate| candidate.disposition != ChannelCandidateDisposition::Eligible)
        {
            FrozenGenerationApiPolicy::capture(
                input.provider.id,
                input.provider.version_id,
                input.provider.channel_type,
                input
                    .provider
                    .channel_config
                    .generation_api_policy()
                    .clone(),
            )
            .ok()
            .and_then(|policy| {
                FrozenGenerationPlanningFailure::try_from(FrozenGenerationPlanningFailureInput {
                    policy,
                    model_id: input.model.id,
                    model_version_id: input.model.version_id,
                    downstream_protocol: input.downstream_protocol,
                    candidates: generation_candidates(&trace),
                })
                .ok()
            })
        } else {
            None
        };
        Err(ChannelPlanningError {
            generation_planning_failure,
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

    // The channel request policy is frozen from the same Provider version that
    // owns the selected API; Transform never re-reads configuration.
    let frozen_request_policy = input.provider.channel_config.request_policy();
    let mut eligible = Vec::new();
    let mut transform_failures = Vec::new();
    let mut representative_transform_failure = None;
    for candidate in static_set.candidates {
        let index = trace
            .iter()
            .position(|entry| entry.api == candidate.identity)
            .expect("static candidate originates from this trace");
        let (assessment, generation_summary) = if input.operation == RequestOperation::Conversation
        {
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
                frozen_request_policy,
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
    let invariant_error = || ChannelPlanningError {
        generation_planning_failure: None,
        failure: ChannelPlanningFailure::InstanceUnavailable,
        counts: ChannelPlanningCounts {
            total_count,
            eligible_count,
            protocol_match_count,
            compatible_credential_count,
        },
        trace: trace.clone(),
        transform_failure: None,
        request_patch_failure: None,
    };
    let generation_api_policy = FrozenGenerationApiPolicy::capture(
        input.provider.id,
        input.provider.version_id,
        input.provider.channel_type,
        input
            .provider
            .channel_config
            .generation_api_policy()
            .clone(),
    )
    .map_err(|_| invariant_error())?;
    let generation_selection = if input.operation == RequestOperation::Conversation {
        Some(
            FrozenGenerationSelection::try_new(
                generation_api_policy.clone(),
                input.model.id,
                input.model.version_id,
                input.downstream_protocol,
                generation_candidates(&trace),
            )
            .map_err(|_| invariant_error())?,
        )
    } else {
        None
    };
    let (selected_index, selection_reason) = if let Some(proof) = &generation_selection {
        (
            eligible
                .iter()
                .position(|candidate| candidate.identity.api_id == proof.selected_api())
                .ok_or_else(invariant_error)?,
            proof.selection_reason().into(),
        )
    } else {
        if eligible.len() != 1 {
            return fail(
                ChannelPlanningFailure::AmbiguousApi,
                trace,
                eligible_count,
                protocol_match_count,
                compatible_credential_count,
                None,
                None,
            );
        }
        (0, ChannelApiSelectionReason::OnlyLegalApi)
    };
    let selected = eligible.swap_remove(selected_index);
    Ok(ChannelApiPlan {
        generation_api_policy,
        generation_selection,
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

fn generation_candidates(trace: &[ChannelCandidateTrace]) -> Vec<GenerationCandidateEvidence> {
    trace
        .iter()
        .filter(|candidate| {
            candidate
                .request_contract
                .implemented_operations()
                .contains(&RequestOperation::Conversation)
        })
        .map(|candidate| {
            let disposition = match candidate.disposition {
                ChannelCandidateDisposition::Eligible => GenerationCandidateDisposition::Eligible {
                    loss: match candidate
                        .loss_level
                        .expect("generation eligibility requires assessment")
                    {
                        GenerationLossLevel::Lossless => GenerationCandidateLoss::Lossless,
                        GenerationLossLevel::ControlledMinor => {
                            GenerationCandidateLoss::ControlledMinor
                        }
                    },
                },
                other => GenerationCandidateDisposition::Excluded {
                    reason: match other {
                        ChannelCandidateDisposition::Disabled => {
                            GenerationCandidateExclusion::Disabled
                        }
                        ChannelCandidateDisposition::StreamingUnsupported => {
                            GenerationCandidateExclusion::StreamingUnsupported
                        }
                        ChannelCandidateDisposition::InvalidPatch => {
                            GenerationCandidateExclusion::PatchContractMismatch
                        }
                        ChannelCandidateDisposition::SemanticRejected => {
                            GenerationCandidateExclusion::SemanticRejected
                        }
                        _ => GenerationCandidateExclusion::UnsupportedOperation,
                    },
                },
            };
            GenerationCandidateEvidence {
                api_id: candidate.api.api_id,
                disposition,
            }
        })
        .collect()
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
