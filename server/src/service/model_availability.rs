use thiserror::Error;

use crate::{
    service::{
        cache::types::{
            CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider,
        },
        provider_http::normalize_provider_base_url,
        request_patch::resolve_request_patch_plan,
        source_selector::{
            SourceSelection, SourceSelectionError, SourceSelectionFailure, select_source,
            upstream_wire_family,
        },
        upstream_profile::{SourceOperationError, UpstreamOperation, resolve_source_operation_url},
    },
    utils::acl::{ACL_EVALUATOR, AclDecision, AclDecisionOrigin},
};
use cyder_domain::{
    api_key::{ApiKeyAuthenticationState, classify_api_key_authentication_snapshot},
    enums::{Action, RequestOperation, UpstreamProtocol},
    logical_model::{
        AvailabilityCellConclusion, AvailabilityCellKey, AvailabilityCellResult,
        AvailabilityReasonCode, AvailabilityStage, AvailabilityStageDecision,
        AvailabilityStageStatus, LogicalPublicNameEntry, RequestedModelVariant,
        availability_cell_spec,
    },
    model::validate_model_operation,
    request_patch::RequestPatchEvaluation,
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
    pub acl_decision: AclDecision,
}

#[derive(Debug, Clone)]
pub struct ModelAvailabilityTarget {
    pub provider: CacheProvider,
    pub model: CacheModel,
    pub source_selection: Option<SourceSelection>,
    pub upstream_protocol: Option<UpstreamProtocol>,
}

#[derive(Debug, Clone)]
pub struct ModelAvailabilityEvaluation {
    pub public_name: LogicalPublicNameEntry,
    pub logical_model: CacheLogicalModel,
    pub cell: AvailabilityCellResult,
    pub api_key: Option<ModelAvailabilityApiKeyEvaluation>,
    pub target: Option<ModelAvailabilityTarget>,
    pub source_selection_error: Option<SourceSelectionError>,
    pub request_patch: Option<RequestPatchEvaluation>,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelAvailabilityInput<'a> {
    pub catalog: &'a CacheModelsCatalog,
    pub public_name: &'a LogicalPublicNameEntry,
    pub cell: AvailabilityCellKey,
    pub api_key: Option<&'a CacheApiKey>,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedSourceCapabilityEvaluation {
    pub upstream_operation: AvailabilityStageDecision,
    pub protocol_bridge: AvailabilityStageDecision,
}

impl SelectedSourceCapabilityEvaluation {
    pub fn executable(self) -> bool {
        self.upstream_operation.status == AvailabilityStageStatus::Passed
            && self.protocol_bridge.status == AvailabilityStageStatus::Passed
    }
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

    let (api_key_stage, api_key_evaluation, api_key_active, acl_stage, acl_allowed) =
        evaluate_api_key(input.api_key, logical_model.id, input.now_ms)?;

    let (target_stage, resolved_target) = resolve_physical_target(input.catalog, logical_model);

    let operation_stage = if !cell_applicable {
        not_applicable(AvailabilityStage::OperationCapability)
    } else if validate_model_operation(logical_model.model_kind, input.cell.operation()).is_ok() {
        decision(
            AvailabilityStage::OperationCapability,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::OperationSupported,
        )
    } else {
        decision(
            AvailabilityStage::OperationCapability,
            AvailabilityStageStatus::Blocked,
            AvailabilityReasonCode::OperationModelKindMismatch,
        )
    };

    let (source_stage, source_selection, source_selection_error) = if !cell_applicable {
        (
            not_applicable(AvailabilityStage::SourceSelection),
            None,
            None,
        )
    } else if let Some(target) = &resolved_target {
        match select_source(
            &target.provider,
            &target.model,
            input.cell.downstream_protocol(),
        ) {
            Ok(selection) => (
                decision(
                    AvailabilityStage::SourceSelection,
                    AvailabilityStageStatus::Passed,
                    AvailabilityReasonCode::SourceSelected,
                ),
                Some(selection),
                None,
            ),
            Err(error) => {
                let reason = source_selection_reason(error.failure);
                (
                    decision(
                        AvailabilityStage::SourceSelection,
                        AvailabilityStageStatus::Blocked,
                        reason,
                    ),
                    None,
                    Some(error),
                )
            }
        }
    } else {
        (prerequisite(AvailabilityStage::SourceSelection), None, None)
    };

    let selected_source_capability = source_selection
        .as_ref()
        .map(|selection| evaluate_selected_source_capability(input.cell, &selection.source));
    let upstream_stage = if !cell_applicable {
        not_applicable(AvailabilityStage::UpstreamOperation)
    } else if let Some(capability) = selected_source_capability {
        capability.upstream_operation
    } else {
        prerequisite(AvailabilityStage::UpstreamOperation)
    };

    let protocol_stage = if !cell_applicable {
        not_applicable(AvailabilityStage::ProtocolBridge)
    } else if let Some(capability) = selected_source_capability {
        capability.protocol_bridge
    } else {
        prerequisite(AvailabilityStage::ProtocolBridge)
    };

    let (patch_stage, request_patch, patch_plan_executable, suffix_exposed) =
        evaluate_request_patch(
            input.catalog,
            resolved_target.as_ref(),
            source_selection.as_ref(),
            input.public_name.suffix.as_deref(),
            input.cell.operation(),
            cell_applicable,
        );

    let trace = vec![
        logical_state,
        api_key_stage,
        acl_stage,
        target_stage,
        operation_stage,
        source_stage,
        upstream_stage,
        protocol_stage,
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
        && stage_passed(source_stage)
        && stage_passed(upstream_stage)
        && stage_passed(protocol_stage)
        && patch_plan_executable;
    let directory_visible = plan_executable
        && cell_spec.directory_bearing
        && (input.public_name.suffix.is_none() || suffix_exposed);
    let request_usable = input
        .api_key
        .map(|_| plan_executable && api_key_active && acl_allowed);
    let request_directory_visible = input
        .api_key
        .map(|_| directory_visible && api_key_active && acl_allowed);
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
        upstream_protocol: source_selection
            .as_ref()
            .map(|selection| upstream_wire_family(&selection.source)),
        provider: target.provider,
        model: target.model,
        source_selection,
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
        source_selection_error,
        request_patch,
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
    logical_model_id: i64,
    now_ms: i64,
) -> Result<
    (
        AvailabilityStageDecision,
        Option<ModelAvailabilityApiKeyEvaluation>,
        bool,
        AvailabilityStageDecision,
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
            decision(
                AvailabilityStage::LogicalAcl,
                AvailabilityStageStatus::NotEvaluated,
                AvailabilityReasonCode::LogicalAclNotEvaluated,
            ),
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
            decision(
                AvailabilityStage::ApiKeyState,
                AvailabilityStageStatus::Blocked,
                AvailabilityReasonCode::ApiKeyDisabled,
            ),
            false,
        ),
        ApiKeyAuthenticationState::Expired { .. } => (
            ModelAvailabilityApiKeyState::Expired,
            decision(
                AvailabilityStage::ApiKeyState,
                AvailabilityStageStatus::Blocked,
                AvailabilityReasonCode::ApiKeyExpired,
            ),
            false,
        ),
        ApiKeyAuthenticationState::InvalidOrDeleted => {
            return Err(ModelAvailabilityInvariantError::InvalidApiKeySnapshot);
        }
    };

    let acl_decision = ACL_EVALUATOR.evaluate_logical(
        &api_key.name,
        &api_key.default_action,
        &api_key.acl_rules,
        logical_model_id,
    );
    let allowed = acl_decision.is_allowed();
    let acl_stage = decision(
        AvailabilityStage::LogicalAcl,
        if allowed {
            AvailabilityStageStatus::Passed
        } else {
            AvailabilityStageStatus::Blocked
        },
        acl_reason(&acl_decision),
    );
    Ok((
        key_stage,
        Some(ModelAvailabilityApiKeyEvaluation {
            api_key_id: api_key.id,
            name: api_key.name.clone(),
            state,
            acl_decision,
        }),
        active,
        acl_stage,
        allowed,
    ))
}

fn acl_reason(decision: &AclDecision) -> AvailabilityReasonCode {
    match (&decision.origin, &decision.effect) {
        (AclDecisionOrigin::Rule { .. }, Action::Allow) => {
            AvailabilityReasonCode::LogicalAclAllowedByRule
        }
        (AclDecisionOrigin::Rule { .. }, Action::Deny) => {
            AvailabilityReasonCode::LogicalAclDeniedByRule
        }
        (AclDecisionOrigin::Default, Action::Allow) => {
            AvailabilityReasonCode::LogicalAclAllowedByDefault
        }
        (AclDecisionOrigin::Default, Action::Deny) => {
            AvailabilityReasonCode::LogicalAclDeniedByDefault
        }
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
    if model.model_kind != logical_model.model_kind {
        return (
            blocked(
                AvailabilityStage::TargetResolution,
                AvailabilityReasonCode::TargetKindInvariant,
            ),
            None,
        );
    }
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

fn source_selection_reason(failure: SourceSelectionFailure) -> AvailabilityReasonCode {
    match failure {
        SourceSelectionFailure::InvalidModeBindingState
        | SourceSelectionFailure::BindingProviderMismatch
        | SourceSelectionFailure::BindingSourceMissing
        | SourceSelectionFailure::DuplicateSource
        | SourceSelectionFailure::DuplicateDefault => {
            AvailabilityReasonCode::SourceSelectionInvariant
        }
        SourceSelectionFailure::ExplicitEmpty
        | SourceSelectionFailure::NoEnabledSource
        | SourceSelectionFailure::NoProtocolMatch
        | SourceSelectionFailure::ProviderDefaultMissing
        | SourceSelectionFailure::ProviderDefaultUnavailable
        | SourceSelectionFailure::ModelDefaultMissing
        | SourceSelectionFailure::ModelDefaultUnavailable => {
            AvailabilityReasonCode::SourceSelectionUnavailable
        }
    }
}

pub fn evaluate_selected_source_capability(
    cell: AvailabilityCellKey,
    source: &crate::service::cache::types::CacheUpstreamSource,
) -> SelectedSourceCapabilityEvaluation {
    let upstream_operation = evaluate_upstream_operation(cell.operation(), source);
    let upstream_protocol = upstream_wire_family(source);
    let protocol_bridge = if protocol_bridge_supported(
        cell.operation(),
        cell.downstream_protocol(),
        upstream_protocol,
    ) {
        decision(
            AvailabilityStage::ProtocolBridge,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::ProtocolBridgeSupported,
        )
    } else {
        decision(
            AvailabilityStage::ProtocolBridge,
            AvailabilityStageStatus::Blocked,
            AvailabilityReasonCode::ProtocolBridgeUnsupported,
        )
    };
    SelectedSourceCapabilityEvaluation {
        upstream_operation,
        protocol_bridge,
    }
}

fn evaluate_upstream_operation(
    operation: RequestOperation,
    source: &crate::service::cache::types::CacheUpstreamSource,
) -> AvailabilityStageDecision {
    let upstream_protocol = upstream_wire_family(source);
    let result = match operation {
        RequestOperation::Generation if upstream_protocol == UpstreamProtocol::Openai => {
            resolve_source_operation_url(source, UpstreamOperation::ChatCompletions).map(drop)
        }
        RequestOperation::Generation => normalize_provider_base_url(&source.base_url)
            .map(drop)
            .map_err(SourceOperationError::InvalidTargetUrl),
        RequestOperation::Embedding => {
            resolve_source_operation_url(source, UpstreamOperation::Embeddings).map(drop)
        }
        RequestOperation::Rerank => {
            resolve_source_operation_url(source, UpstreamOperation::Rerank).map(drop)
        }
        RequestOperation::CountTokens if upstream_protocol == UpstreamProtocol::Gemini => {
            normalize_provider_base_url(&source.base_url)
                .map(drop)
                .map_err(SourceOperationError::InvalidTargetUrl)
        }
        RequestOperation::CountTokens | RequestOperation::ModelsList => {
            Err(SourceOperationError::UnsupportedProfile)
        }
    };
    match result {
        Ok(()) => decision(
            AvailabilityStage::UpstreamOperation,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::UpstreamOperationSupported,
        ),
        Err(SourceOperationError::UnsupportedProfile | SourceOperationError::OperationDisabled) => {
            blocked(
                AvailabilityStage::UpstreamOperation,
                AvailabilityReasonCode::UpstreamOperationUnsupported,
            )
        }
        Err(
            SourceOperationError::SourceDisabled
            | SourceOperationError::MissingOperationConfiguration
            | SourceOperationError::InvalidTargetUrl(_),
        ) => blocked(
            AvailabilityStage::UpstreamOperation,
            AvailabilityReasonCode::UpstreamProfileInvariant,
        ),
    }
}

pub const fn protocol_bridge_supported(
    operation: RequestOperation,
    downstream_protocol: cyder_domain::enums::DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
) -> bool {
    use cyder_domain::enums::DownstreamProtocol;

    match operation {
        RequestOperation::Generation => true,
        RequestOperation::Embedding | RequestOperation::Rerank => {
            matches!(downstream_protocol, DownstreamProtocol::Openai)
                && matches!(upstream_protocol, UpstreamProtocol::Openai)
        }
        RequestOperation::CountTokens => {
            matches!(downstream_protocol, DownstreamProtocol::Gemini)
                && matches!(upstream_protocol, UpstreamProtocol::Gemini)
        }
        RequestOperation::ModelsList => false,
    }
}

fn evaluate_request_patch(
    catalog: &CacheModelsCatalog,
    target: Option<&ResolvedPhysicalTarget>,
    source_selection: Option<&SourceSelection>,
    suffix: Option<&str>,
    operation: RequestOperation,
    cell_applicable: bool,
) -> (
    AvailabilityStageDecision,
    Option<RequestPatchEvaluation>,
    bool,
    bool,
) {
    if !cell_applicable {
        return (
            not_applicable(AvailabilityStage::RequestPatch),
            None,
            false,
            false,
        );
    }
    if operation != RequestOperation::Generation {
        return (
            decision(
                AvailabilityStage::RequestPatch,
                AvailabilityStageStatus::Passed,
                AvailabilityReasonCode::PatchPlanExecutable,
            ),
            None,
            true,
            false,
        );
    }
    let (Some(target), Some(selection)) = (target, source_selection) else {
        return (
            prerequisite(AvailabilityStage::RequestPatch),
            None,
            false,
            false,
        );
    };
    let evaluation = resolve_request_patch_plan(
        &catalog.request_patch_variants,
        selection.source.id,
        Some(target.model.id),
        suffix,
    );
    let suffix_exposed = evaluation.exposed_in_models;
    let executable = evaluation.executable;
    let stage = if executable && evaluation.effective_rules.is_empty() {
        decision(
            AvailabilityStage::RequestPatch,
            AvailabilityStageStatus::Passed,
            AvailabilityReasonCode::PatchPlanExecutable,
        )
    } else if executable {
        decision(
            AvailabilityStage::RequestPatch,
            AvailabilityStageStatus::NotEvaluated,
            AvailabilityReasonCode::RequestInputRequired,
        )
    } else if evaluation.has_conflicts {
        blocked(
            AvailabilityStage::RequestPatch,
            AvailabilityReasonCode::PatchConfigurationConflict,
        )
    } else if suffix.is_some() {
        blocked(
            AvailabilityStage::RequestPatch,
            AvailabilityReasonCode::PatchSuffixUnavailable,
        )
    } else {
        blocked(
            AvailabilityStage::RequestPatch,
            AvailabilityReasonCode::PatchConfigurationInvalid,
        )
    };
    (stage, Some(evaluation), executable, suffix_exposed)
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
mod tests;
