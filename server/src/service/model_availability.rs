use cyder_database::user_group::GroupAccessSnapshot;
use thiserror::Error;

use crate::service::{
    cache::types::{CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider},
    channel_planner::{
        ChannelPlanningFailure, StaticChannelApiCandidate, StaticChannelApiInput,
        evaluate_static_channel_apis,
    },
};
use cyder_domain::{
    api_key::{ApiKeyAuthenticationState, classify_api_key_authentication_snapshot},
    enums::{DownstreamProtocol, RequestOperation},
    logical_model::{
        AvailabilityCellConclusion, AvailabilityCellKey, AvailabilityCellResult,
        AvailabilityReasonCode, AvailabilityStage, AvailabilityStageDecision,
        AvailabilityStageStatus, LogicalPublicNameEntry, RequestedModelVariant,
        availability_cell_spec,
    },
    request_patch::RequestPatchEvaluation,
    user_group::{
        LayerDecision, ModelAccessDecision, ModelAccessTarget, PhysicalModelIdentity,
        evaluate_user_model_access,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelAvailabilityApiKeyState {
    Active,
    Disabled,
    Expired,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelAvailabilityApiKeyEvaluation {
    pub api_key_id: i64,
    pub name: String,
    pub state: ModelAvailabilityApiKeyState,
    pub group_access_decision: Option<ModelAccessDecision>,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelAvailabilityGroupAccess<'a> {
    pub user_id: i64,
    pub snapshot: &'a GroupAccessSnapshot,
}

/// Static directory result. `candidate_apis` is intentionally plural and is
/// never a request execution choice; only the body-aware planner can select one.
#[derive(Debug, Clone)]
pub struct ModelAvailabilityTarget {
    pub provider: CacheProvider,
    pub model: CacheModel,
    pub candidate_apis: Vec<StaticChannelApiCandidate>,
}

#[derive(Debug, Clone)]
pub struct ModelAvailabilityEvaluation {
    pub public_name: LogicalPublicNameEntry,
    pub logical_model: CacheLogicalModel,
    pub cell: AvailabilityCellResult,
    pub api_key: Option<ModelAvailabilityApiKeyEvaluation>,
    pub target: Option<ModelAvailabilityTarget>,
    pub static_channel_error: Option<ChannelPlanningFailure>,
    pub request_patch_failure: Option<RequestPatchEvaluation>,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelAvailabilityInput<'a> {
    pub catalog: &'a CacheModelsCatalog,
    pub public_name: &'a LogicalPublicNameEntry,
    pub cell: AvailabilityCellKey,
    pub api_key: Option<&'a CacheApiKey>,
    pub group_access: Option<ModelAvailabilityGroupAccess<'a>>,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct DirectModelDirectoryInput<'a> {
    pub catalog: &'a CacheModelsCatalog,
    pub provider: &'a CacheProvider,
    pub model: &'a CacheModel,
    pub downstream_protocol: DownstreamProtocol,
    pub requested_patch_suffix: Option<&'a str>,
}

fn operation_capability_name(operation: RequestOperation) -> Option<&'static str> {
    match operation {
        RequestOperation::Conversation => Some("CONVERSATION"),
        RequestOperation::ImageGeneration => Some("IMAGE_GENERATION"),
        RequestOperation::ImageEdit => Some("IMAGE_EDIT"),
        RequestOperation::Embedding => Some("EMBEDDING"),
        RequestOperation::Rerank => Some("RERANK"),
        RequestOperation::CountTokens => Some("COUNT_TOKENS"),
    }
}

/// Evaluates direct-name directory visibility without selecting a request API.
/// The same static Channel API proof is shared with Logical Model availability;
/// request-body-aware API selection remains exclusively in the runtime planner.
pub fn is_direct_model_directory_visible(input: DirectModelDirectoryInput<'_>) -> bool {
    if !input.model.is_direct_access_enabled {
        return false;
    }
    [
        RequestOperation::Conversation,
        RequestOperation::ImageGeneration,
        RequestOperation::ImageEdit,
        RequestOperation::Embedding,
        RequestOperation::Rerank,
        RequestOperation::CountTokens,
    ]
    .into_iter()
    .filter(|operation| {
        input.requested_patch_suffix.is_none() || *operation == RequestOperation::Conversation
    })
    .filter(|operation| input.model.supports_operation(*operation))
    .filter(|operation| AvailabilityCellKey::try_new(input.downstream_protocol, *operation).is_ok())
    .any(|operation| {
        evaluate_static_channel_apis(StaticChannelApiInput {
            provider: input.provider,
            model: input.model,
            request_patch_variants: &input.catalog.request_patch_variants,
            requested_patch_suffix: input.requested_patch_suffix,
            operation,
            is_stream: false,
        })
        .is_ok_and(|set| {
            input.requested_patch_suffix.is_none()
                || set.candidates.iter().any(|candidate| {
                    candidate
                        .request_patch
                        .as_ref()
                        .is_some_and(|patch| patch.exposed_in_models)
                })
        })
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelAvailabilityInvariantError {
    #[error("Logical public-name entry is not owned by the supplied Catalog snapshot")]
    PublicNameNotInCatalog,
    #[error("Logical public-name entry references a missing Logical Model")]
    LogicalModelMissing,
    #[error("Logical public-name entry does not match its Logical Model family")]
    PublicNameFamilyMismatch,
    #[error("selected API key snapshot cannot represent a deleted key")]
    InvalidApiKeySnapshot,
    #[error("selected API key requires a trusted User group access snapshot")]
    MissingGroupAccess,
    #[error("resolved model access target has an invalid stable identity")]
    InvalidAccessTarget,
}

#[derive(Debug, Clone)]
struct ResolvedPhysicalTarget {
    provider: CacheProvider,
    model: CacheModel,
}

pub fn evaluate_model_availability(
    input: ModelAvailabilityInput<'_>,
) -> Result<ModelAvailabilityEvaluation, ModelAvailabilityInvariantError> {
    if !input
        .catalog
        .logical_public_names
        .iter()
        .any(|entry| entry == input.public_name)
    {
        return Err(ModelAvailabilityInvariantError::PublicNameNotInCatalog);
    }
    let logical_model = input
        .catalog
        .logical_models
        .iter()
        .find(|logical_model| logical_model.id == input.public_name.logical_model_id)
        .ok_or(ModelAvailabilityInvariantError::LogicalModelMissing)?;
    validate_public_name_family(input.public_name, logical_model)?;

    let variant = if input.public_name.suffix.is_some() {
        RequestedModelVariant::Suffix
    } else {
        RequestedModelVariant::Base
    };
    let cell_spec = availability_cell_spec(input.cell);
    let cell_applicable = cell_spec.is_applicable(variant);
    let logical_state = decision(
        AvailabilityStage::LogicalModelState,
        if logical_model.is_enabled {
            AvailabilityStageStatus::Passed
        } else {
            AvailabilityStageStatus::Blocked
        },
        if logical_model.is_enabled {
            AvailabilityReasonCode::LogicalModelEnabled
        } else {
            AvailabilityReasonCode::LogicalModelDisabled
        },
    );
    let (target_stage, resolved_target) = resolve_physical_target(input.catalog, logical_model);
    let (api_key_stage, mut api_key_evaluation, api_key_active) =
        evaluate_api_key(input.api_key, input.now_ms)?;
    let (group_stage, group_allowed) = match (input.api_key, input.group_access) {
        (None, _) => (
            decision(
                AvailabilityStage::GroupAccess,
                AvailabilityStageStatus::NotEvaluated,
                AvailabilityReasonCode::GroupAccessNotEvaluated,
            ),
            true,
        ),
        (Some(_), None) => return Err(ModelAvailabilityInvariantError::MissingGroupAccess),
        (Some(_), Some(access)) => {
            if let Some(target) = resolved_target.as_ref() {
                let physical = PhysicalModelIdentity::try_new(target.provider.id, target.model.id)
                    .map_err(|_| ModelAvailabilityInvariantError::InvalidAccessTarget)?;
                let target = ModelAccessTarget::logical(logical_model.id, physical)
                    .map_err(|_| ModelAvailabilityInvariantError::InvalidAccessTarget)?;
                let result = evaluate_user_model_access(
                    access.user_id,
                    &access.snapshot.members,
                    &access.snapshot.groups,
                    target,
                );
                if let Some(key) = api_key_evaluation.as_mut() {
                    key.group_access_decision = Some(result);
                }
                (
                    decision(
                        AvailabilityStage::GroupAccess,
                        if result.is_allowed() {
                            AvailabilityStageStatus::Passed
                        } else {
                            AvailabilityStageStatus::Blocked
                        },
                        group_reason(result),
                    ),
                    result.is_allowed(),
                )
            } else {
                (
                    decision(
                        AvailabilityStage::GroupAccess,
                        AvailabilityStageStatus::NotEvaluated,
                        AvailabilityReasonCode::GroupAccessTargetUnavailable,
                    ),
                    false,
                )
            }
        }
    };

    let operation_supported = resolved_target.as_ref().is_some_and(|target| {
        target.model.supports_operation(input.cell.operation())
            && (logical_model.capability_policy == "FOLLOW_TARGET"
                || logical_model.declared_capabilities.iter().any(|value| {
                    target
                        .model
                        .capabilities
                        .iter()
                        .any(|target| target == value)
                        && operation_capability_name(input.cell.operation()) == Some(value.as_str())
                }))
    });
    let operation_stage = if !cell_applicable {
        not_applicable(AvailabilityStage::OperationCapability)
    } else if operation_supported {
        decision(
            AvailabilityStage::OperationCapability,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::OperationSupported,
        )
    } else {
        blocked(
            AvailabilityStage::OperationCapability,
            AvailabilityReasonCode::OperationCapabilityMissing,
        )
    };

    let static_result = if cell_applicable && stage_passed(operation_stage) {
        resolved_target.as_ref().map(|target| {
            evaluate_static_channel_apis(StaticChannelApiInput {
                provider: &target.provider,
                model: &target.model,
                request_patch_variants: &input.catalog.request_patch_variants,
                requested_patch_suffix: input.public_name.suffix.as_deref(),
                operation: input.cell.operation(),
                is_stream: false,
            })
        })
    } else {
        None
    };
    let (channel_stage, candidates, static_channel_error, request_patch_failure) =
        match static_result {
            None if !cell_applicable => (
                not_applicable(AvailabilityStage::ChannelApiAvailability),
                Vec::new(),
                None,
                None,
            ),
            None => (
                prerequisite(AvailabilityStage::ChannelApiAvailability),
                Vec::new(),
                None,
                None,
            ),
            Some(Ok(set)) => (
                decision(
                    AvailabilityStage::ChannelApiAvailability,
                    AvailabilityStageStatus::Passed,
                    AvailabilityReasonCode::ChannelApiAvailable,
                ),
                set.candidates,
                None,
                None,
            ),
            Some(Err(error)) => {
                let reason = if error.failure == ChannelPlanningFailure::InstanceUnavailable {
                    AvailabilityReasonCode::ChannelConfigInvalid
                } else {
                    AvailabilityReasonCode::ChannelApiUnavailable
                };
                (
                    blocked(AvailabilityStage::ChannelApiAvailability, reason),
                    Vec::new(),
                    Some(error.failure),
                    error.request_patch_failure,
                )
            }
        };

    let patch_stage = if !cell_applicable {
        not_applicable(AvailabilityStage::RequestPatch)
    } else if !stage_passed(target_stage) || !stage_passed(operation_stage) {
        prerequisite(AvailabilityStage::RequestPatch)
    } else if static_channel_error == Some(ChannelPlanningFailure::InvalidPatch) {
        blocked(
            AvailabilityStage::RequestPatch,
            if input.public_name.suffix.is_some() {
                AvailabilityReasonCode::PatchSuffixUnavailable
            } else {
                AvailabilityReasonCode::PatchConfigurationInvalid
            },
        )
    } else if !stage_passed(channel_stage) {
        prerequisite(AvailabilityStage::RequestPatch)
    } else if candidates.iter().any(|candidate| {
        candidate
            .request_patch
            .as_ref()
            .is_some_and(|patch| !patch.effective_rules.is_empty())
    }) {
        decision(
            AvailabilityStage::RequestPatch,
            AvailabilityStageStatus::NotEvaluated,
            AvailabilityReasonCode::RequestInputRequired,
        )
    } else {
        decision(
            AvailabilityStage::RequestPatch,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::PatchPlanExecutable,
        )
    };

    let trace = vec![
        logical_state,
        api_key_stage,
        group_stage,
        target_stage,
        operation_stage,
        channel_stage,
        patch_stage,
    ];
    debug_assert_eq!(
        trace.iter().map(|item| item.stage).collect::<Vec<_>>(),
        AvailabilityStage::ALL
    );
    let plan_executable = cell_applicable
        && stage_passed(logical_state)
        && stage_passed(target_stage)
        && stage_passed(operation_stage)
        && stage_passed(channel_stage)
        && !candidates.is_empty();
    let suffix_exposed = input.public_name.suffix.is_none()
        || candidates.iter().any(|candidate| {
            candidate
                .request_patch
                .as_ref()
                .is_some_and(|patch| patch.exposed_in_models)
        });
    let directory_visible = plan_executable && cell_spec.directory_bearing && suffix_exposed;
    let request_usable = input
        .api_key
        .map(|_| plan_executable && api_key_active && group_allowed);
    let request_directory_visible = input
        .api_key
        .map(|_| directory_visible && api_key_active && group_allowed);
    let conclusion = if !cell_applicable {
        AvailabilityCellConclusion::NotApplicable
    } else if plan_executable && request_usable.unwrap_or(true) {
        AvailabilityCellConclusion::Executable
    } else {
        AvailabilityCellConclusion::Blocked
    };
    let primary_blocker = trace
        .iter()
        .find(|item| item.status == AvailabilityStageStatus::Blocked)
        .copied();
    let target = resolved_target.map(|target| ModelAvailabilityTarget {
        provider: target.provider,
        model: target.model,
        candidate_apis: candidates,
    });

    Ok(ModelAvailabilityEvaluation {
        public_name: input.public_name.clone(),
        logical_model: logical_model.clone(),
        cell: AvailabilityCellResult {
            key: input.cell,
            conclusion,
            trace,
            primary_blocker,
            plan_executable,
            directory_visible,
            request_usable,
            request_directory_visible,
        },
        api_key: api_key_evaluation,
        target,
        static_channel_error,
        request_patch_failure,
    })
}

fn validate_public_name_family(
    public_name: &LogicalPublicNameEntry,
    logical_model: &CacheLogicalModel,
) -> Result<(), ModelAvailabilityInvariantError> {
    let expected_public_name = public_name.suffix.as_deref().map_or_else(
        || public_name.base_name.clone(),
        |suffix| format!("{}-{suffix}", public_name.base_name),
    );
    if public_name.logical_model_id == logical_model.id
        && public_name.base_name == logical_model.name
        && public_name.public_name == expected_public_name
    {
        Ok(())
    } else {
        Err(ModelAvailabilityInvariantError::PublicNameFamilyMismatch)
    }
}

fn evaluate_api_key(
    api_key: Option<&CacheApiKey>,
    now_ms: i64,
) -> Result<
    (
        AvailabilityStageDecision,
        Option<ModelAvailabilityApiKeyEvaluation>,
        bool,
    ),
    ModelAvailabilityInvariantError,
> {
    let Some(api_key) = api_key else {
        return Ok((
            decision(
                AvailabilityStage::ApiKeyState,
                AvailabilityStageStatus::NotEvaluated,
                AvailabilityReasonCode::ApiKeyNotSelected,
            ),
            None,
            true,
        ));
    };
    let (state, key_stage, active) = match classify_api_key_authentication_snapshot(
        &api_key.name,
        api_key.is_enabled,
        api_key.expires_at,
        false,
        now_ms,
    ) {
        ApiKeyAuthenticationState::Active => (
            ModelAvailabilityApiKeyState::Active,
            decision(
                AvailabilityStage::ApiKeyState,
                AvailabilityStageStatus::Passed,
                AvailabilityReasonCode::ApiKeyActive,
            ),
            true,
        ),
        ApiKeyAuthenticationState::Disabled { .. } => (
            ModelAvailabilityApiKeyState::Disabled,
            blocked(
                AvailabilityStage::ApiKeyState,
                AvailabilityReasonCode::ApiKeyDisabled,
            ),
            false,
        ),
        ApiKeyAuthenticationState::Expired { .. } => (
            ModelAvailabilityApiKeyState::Expired,
            blocked(
                AvailabilityStage::ApiKeyState,
                AvailabilityReasonCode::ApiKeyExpired,
            ),
            false,
        ),
        ApiKeyAuthenticationState::InvalidOrDeleted => {
            return Err(ModelAvailabilityInvariantError::InvalidApiKeySnapshot);
        }
    };
    Ok((
        key_stage,
        Some(ModelAvailabilityApiKeyEvaluation {
            api_key_id: api_key.id,
            name: api_key.name.clone(),
            state,
            group_access_decision: None,
        }),
        active,
    ))
}

fn group_reason(decision: ModelAccessDecision) -> AvailabilityReasonCode {
    let layers = [
        decision.physical,
        decision.logical.unwrap_or(LayerDecision::DefaultAllow),
    ];
    if layers.contains(&LayerDecision::ExplicitDeny) {
        AvailabilityReasonCode::GroupAccessDeniedByRule
    } else if layers.contains(&LayerDecision::Deny) {
        AvailabilityReasonCode::GroupAccessDeniedByDefault
    } else if layers.contains(&LayerDecision::ExplicitAllow) {
        AvailabilityReasonCode::GroupAccessAllowedByRule
    } else {
        AvailabilityReasonCode::GroupAccessAllowedByDefault
    }
}

fn resolve_physical_target(
    catalog: &CacheModelsCatalog,
    logical_model: &CacheLogicalModel,
) -> (AvailabilityStageDecision, Option<ResolvedPhysicalTarget>) {
    let Some(model) = catalog
        .models
        .iter()
        .find(|model| model.id == logical_model.target_model_id)
    else {
        return (
            blocked(
                AvailabilityStage::TargetResolution,
                AvailabilityReasonCode::TargetModelMissing,
            ),
            None,
        );
    };
    let Some(provider) = catalog
        .providers
        .iter()
        .find(|provider| provider.id == model.provider_id)
    else {
        return (
            blocked(
                AvailabilityStage::TargetResolution,
                AvailabilityReasonCode::TargetProviderMissing,
            ),
            None,
        );
    };
    if !provider.is_enabled {
        return (
            blocked(
                AvailabilityStage::TargetResolution,
                AvailabilityReasonCode::TargetProviderDisabled,
            ),
            None,
        );
    }
    if !model.is_enabled {
        return (
            blocked(
                AvailabilityStage::TargetResolution,
                AvailabilityReasonCode::TargetModelDisabled,
            ),
            None,
        );
    }
    (
        decision(
            AvailabilityStage::TargetResolution,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::TargetResolved,
        ),
        Some(ResolvedPhysicalTarget {
            provider: provider.clone(),
            model: model.clone(),
        }),
    )
}

fn decision(
    stage: AvailabilityStage,
    status: AvailabilityStageStatus,
    reason_code: AvailabilityReasonCode,
) -> AvailabilityStageDecision {
    AvailabilityStageDecision {
        stage,
        status,
        reason_code,
    }
}

fn blocked(
    stage: AvailabilityStage,
    reason_code: AvailabilityReasonCode,
) -> AvailabilityStageDecision {
    decision(stage, AvailabilityStageStatus::Blocked, reason_code)
}

fn prerequisite(stage: AvailabilityStage) -> AvailabilityStageDecision {
    decision(
        stage,
        AvailabilityStageStatus::NotEvaluated,
        AvailabilityReasonCode::PrerequisiteBlocked,
    )
}

fn not_applicable(stage: AvailabilityStage) -> AvailabilityStageDecision {
    decision(
        stage,
        AvailabilityStageStatus::NotApplicable,
        AvailabilityReasonCode::SuffixOperationNotApplicable,
    )
}

fn stage_passed(decision: AvailabilityStageDecision) -> bool {
    decision.status == AvailabilityStageStatus::Passed
}

#[cfg(test)]
#[path = "model_availability/tests.rs"]
mod tests;
