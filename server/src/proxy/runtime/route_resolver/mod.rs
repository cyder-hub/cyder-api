use std::{fmt, sync::Arc};

use chrono::Utc;
use cyder_tools::log::error;
use serde_json::Value;

use crate::service::{
    app_state::AppState,
    cache::types::{CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider},
    channel_planner::{
        ChannelApiPlan, ChannelPlanningError, ChannelPlanningFailure, ChannelPlanningInput,
        DiagnosticChannelPlanningInput, plan_channel_api, plan_diagnostic_channel_api,
    },
    model_availability::{
        ModelAvailabilityEvaluation, ModelAvailabilityGroupAccess, ModelAvailabilityInput,
        ModelAvailabilityInvariantError, evaluate_model_availability,
    },
    model_diagnostics::target::{
        DiagnosticChannelTarget, DiagnosticChannelTargetInput, DiagnosticTargetError,
        resolve_diagnostic_channel_target,
    },
    provider_credential::{
        ProviderCredentialSelectionOutcome, SelectedProviderCredential, select_provider_credential,
    },
    request_evidence::RequestEvidenceHandle,
    user_model_access::UserModelAccessLease,
};
use cyder_domain::{
    channel::{ChannelApiId, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput},
    enums::{DownstreamProtocol, RequestOperation},
    logical_model::{
        AvailabilityCellConclusion, AvailabilityCellKey, AvailabilityReasonCode, AvailabilityStage,
        LogicalPublicNameEntry,
    },
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
    request_evidence::{
        ChannelApiPlanningFailedDetailV3, ChannelApiSelectedDetailV3, DiagnosticDetailV5,
        FrozenRequestPatchSnapshot, LogicalModelSnapshot, ModelSnapshot,
        ProviderKeySelectedDetailV1, ProviderKeySelectionFailedDetailV1,
        ProviderKeySelectionFailureV1, ProviderKeySelectionStrategyV1, ProviderSnapshot,
        SelectedChannelApiSnapshot, TransformSegmentV3,
    },
    user_group::{ModelAccessTarget, PhysicalModelIdentity},
};
use cyder_transform::{TransformContext, protocols_share_wire_format};

use super::super::requested_model::{enabled_patch_suffixes, parse_patch_suffix};

pub(crate) struct ExecutionTarget {
    pub provider: Arc<CacheProvider>,
    pub model: Arc<CacheModel>,
    pub downstream_protocol: DownstreamProtocol,
    pub channel_api: ChannelApiPlan,
    pub frozen_channel_api: FrozenChannelApiIdentity,
    pub selected_credential: SelectedProviderCredential,
    pub requested_patch_suffix: Option<String>,
    pub hosted_image_tool: Option<HostedImageToolTarget>,
    pub requires_image_resources: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct HostedImageToolTarget {
    pub model: Arc<CacheModel>,
    pub identity: cyder_transform::responses_image_tool::FrozenHostedImageToolIdentity,
}

#[cfg(test)]
impl ExecutionTarget {
    pub(crate) fn for_materializer_test(
        provider: CacheProvider,
        model: CacheModel,
        downstream_protocol: DownstreamProtocol,
        channel_api: ChannelApiPlan,
    ) -> Self {
        let frozen_channel_api =
            FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
                provider_id: provider.id,
                provider_version_id: provider.version_id,
                model_id: model.id,
                model_version_id: model.version_id,
                api: channel_api.identity(),
                request_contract: channel_api.request_contract(),
                rules_version: channel_api.rules_version(),
            })
            .expect("materializer test Channel API identity must be valid");
        let credential_form =
            if provider.channel_type == cyder_domain::channel::ChannelType::VertexAi {
                cyder_domain::channel::ChannelCredentialForm::VertexServiceAccount
            } else {
                cyder_domain::channel::ChannelCredentialForm::ApiKey
            };
        Self {
            selected_credential: SelectedProviderCredential::for_test(provider.id, credential_form),
            provider: Arc::new(provider),
            model: Arc::new(model),
            downstream_protocol,
            channel_api,
            frozen_channel_api,
            requested_patch_suffix: None,
            hosted_image_tool: None,
            requires_image_resources: false,
        }
    }
}

impl fmt::Debug for ExecutionTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecutionTarget")
            .field("provider_id", &self.provider.id)
            .field("provider_version_id", &self.provider.version_id)
            .field("model_id", &self.model.id)
            .field("model_version_id", &self.model.version_id)
            .field("downstream_protocol", &self.downstream_protocol)
            .field("channel_api", &self.channel_api)
            .field("frozen_channel_api", &self.frozen_channel_api)
            .field("selected_credential", &self.selected_credential)
            .field("requested_patch_suffix", &self.requested_patch_suffix)
            .field("hosted_image_tool", &self.hosted_image_tool)
            .field("requires_image_resources", &self.requires_image_resources)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogicalExecutionIdentity {
    pub id: i64,
    pub version_id: i64,
    pub name: String,
    pub revision: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestedModelNamespace {
    Direct,
    Logical,
}

impl RequestedModelNamespace {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Logical => "logical",
        }
    }
}

#[derive(Debug)]
pub(crate) struct ExecutionPlan {
    pub operation: RequestOperation,
    pub requested_name: String,
    pub base_requested_name: String,
    pub resolved_patch_suffix: Option<String>,
    pub resolution_namespace: RequestedModelNamespace,
    pub logical_model: Option<LogicalExecutionIdentity>,
    pub public_model_identity: Option<String>,
    pub target: ExecutionTarget,
}

pub(crate) struct DiagnosticExecutionTargetInput {
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) credential_id: i64,
    pub(crate) api: cyder_domain::channel::ChannelApiIdentity,
    pub(crate) is_stream: bool,
    pub(crate) requested_patch_suffix: Option<String>,
}

pub(crate) struct ResolvedDiagnosticExecutionTarget {
    catalog: Arc<CacheModelsCatalog>,
    provider: Arc<CacheProvider>,
    model: Arc<CacheModel>,
    diagnostic: DiagnosticChannelTarget,
    selected_credential: SelectedProviderCredential,
    requested_patch_suffix: Option<String>,
}

impl ResolvedDiagnosticExecutionTarget {
    pub(crate) fn proof(&self) -> &cyder_domain::request_evidence::DiagnosticApiSelectionProof {
        self.diagnostic.proof()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExecutionPlanBuildError {
    InvalidModelFormat(String),
    InvalidRequest(String),
    InvalidPatch(String),
    PatchConfiguration(String),
    TargetNotFound(String),
    AccessDenied(String),
    CapabilityMismatch(String),
    UnsupportedCapability(String),
    TargetInvariant(String),
    ProviderConfiguration(String),
    CatalogUnavailable(String),
}

impl ExecutionPlanBuildError {
    fn message(&self) -> &str {
        match self {
            Self::InvalidModelFormat(message)
            | Self::InvalidRequest(message)
            | Self::InvalidPatch(message)
            | Self::PatchConfiguration(message)
            | Self::TargetNotFound(message)
            | Self::AccessDenied(message)
            | Self::CapabilityMismatch(message)
            | Self::UnsupportedCapability(message)
            | Self::TargetInvariant(message)
            | Self::ProviderConfiguration(message)
            | Self::CatalogUnavailable(message) => message,
        }
    }
}

impl fmt::Display for ExecutionPlanBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for ExecutionPlanBuildError {}

#[derive(Debug, Clone)]
struct ResolvedCatalogModel {
    provider: CacheProvider,
    model: CacheModel,
    requested_name: String,
    base_requested_name: String,
    requested_patch_suffix: Option<String>,
    logical_model: Option<LogicalExecutionIdentity>,
}

fn classify_requested_model_namespace(
    requested_name: &str,
) -> Result<RequestedModelNamespace, ExecutionPlanBuildError> {
    if requested_name.contains('/') {
        return Ok(RequestedModelNamespace::Direct);
    }
    cyder_domain::logical_model::validate_logical_public_name(requested_name).map_err(|error| {
        ExecutionPlanBuildError::InvalidModelFormat(format!(
            "Invalid logical public name '{requested_name}': {error}."
        ))
    })?;
    Ok(RequestedModelNamespace::Logical)
}

fn parse_provider_model(value: &str) -> (&str, &str) {
    let mut parts = value.splitn(2, '/');
    (parts.next().unwrap_or(""), parts.next().unwrap_or(""))
}

fn resolve_direct_catalog_model(
    catalog: &CacheModelsCatalog,
    requested_name: &str,
) -> Result<ResolvedCatalogModel, ExecutionPlanBuildError> {
    let (provider_key, model_name) = parse_provider_model(requested_name);
    if provider_key.is_empty() || model_name.is_empty() {
        return Err(ExecutionPlanBuildError::InvalidModelFormat(format!(
            "Invalid model format: '{}'. Expected 'provider/model'.",
            requested_name
        )));
    }
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.provider_key == provider_key && provider.is_enabled)
        .cloned()
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetNotFound(format!(
                "Enabled provider '{}' was not found.",
                provider_key
            ))
        })?;
    let model = catalog
        .models
        .iter()
        .find(|model| {
            model.provider_id == provider.id
                && model.model_name == model_name
                && model.is_enabled
                && model.is_direct_access_enabled
        })
        .cloned()
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetNotFound(format!(
                "Enabled model '{}' was not found.",
                requested_name
            ))
        })?;
    Ok(ResolvedCatalogModel {
        provider,
        model,
        requested_name: requested_name.to_string(),
        base_requested_name: requested_name.to_string(),
        requested_patch_suffix: None,
        logical_model: None,
    })
}

fn resolve_catalog_model(
    catalog: &CacheModelsCatalog,
    requested_name: &str,
    allow_patch_suffix: bool,
) -> Result<ResolvedCatalogModel, ExecutionPlanBuildError> {
    match resolve_direct_catalog_model(catalog, requested_name) {
        Ok(resolved) => Ok(resolved),
        Err(exact_error) if allow_patch_suffix => {
            let suffixes = enabled_patch_suffixes(catalog);
            let Some(suffix_name) = parse_patch_suffix(requested_name, &suffixes) else {
                return Err(exact_error);
            };
            let Ok(mut resolved) =
                resolve_direct_catalog_model(catalog, &suffix_name.base_requested_name)
            else {
                return Err(exact_error);
            };
            resolved.requested_name = suffix_name.original_requested_name;
            resolved.base_requested_name = suffix_name.base_requested_name;
            resolved.requested_patch_suffix = suffix_name.requested_suffix;
            Ok(resolved)
        }
        Err(error) => Err(error),
    }
}

fn logical_unavailable(name: &str) -> ExecutionPlanBuildError {
    ExecutionPlanBuildError::TargetNotFound(format!(
        "Logical model '{name}' is not currently available."
    ))
}

fn resolve_logical_public_name<'a>(
    catalog: &'a CacheModelsCatalog,
    requested_name: &str,
) -> Result<(&'a LogicalPublicNameEntry, &'a CacheLogicalModel), ExecutionPlanBuildError> {
    let entry_index = catalog
        .logical_public_names
        .binary_search_by(|entry| entry.public_name.as_str().cmp(requested_name))
        .map_err(|_| logical_unavailable(requested_name))?;
    let entry = &catalog.logical_public_names[entry_index];
    let logical_model = catalog
        .logical_models
        .iter()
        .find(|logical_model| logical_model.id == entry.logical_model_id)
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetInvariant(format!(
                "Logical public-name Registry entry '{}' references a missing Logical Model.",
                requested_name
            ))
        })?;
    Ok((entry, logical_model))
}

fn resolved_logical_catalog_model(
    evaluation: &ModelAvailabilityEvaluation,
) -> Result<ResolvedCatalogModel, ExecutionPlanBuildError> {
    let target = evaluation.target.as_ref().ok_or_else(|| {
        ExecutionPlanBuildError::TargetInvariant(
            "Executable Logical availability result is missing its physical target.".to_string(),
        )
    })?;
    Ok(ResolvedCatalogModel {
        provider: target.provider.clone(),
        model: target.model.clone(),
        requested_name: evaluation.public_name.public_name.clone(),
        base_requested_name: evaluation.public_name.base_name.clone(),
        requested_patch_suffix: evaluation.public_name.suffix.clone(),
        logical_model: Some(LogicalExecutionIdentity {
            id: evaluation.logical_model.id,
            version_id: evaluation.logical_model.version_id,
            name: evaluation.logical_model.name.clone(),
            revision: evaluation.logical_model.revision,
        }),
    })
}

fn ensure_model_capability(
    resolved: &ResolvedCatalogModel,
    operation: RequestOperation,
) -> Result<(), ExecutionPlanBuildError> {
    if resolved.model.supports_operation(operation) {
        Ok(())
    } else {
        Err(ExecutionPlanBuildError::CapabilityMismatch(format!(
            "Model '{}' does not expose the {:?} capability.",
            resolved.model.model_name, operation
        )))
    }
}

fn availability_invariant_error(
    logical_model: &CacheLogicalModel,
    error: ModelAvailabilityInvariantError,
) -> ExecutionPlanBuildError {
    crate::error_event!(
        "proxy.logical_model_availability_invariant_failed",
        logical_model_id = logical_model.id,
        logical_model_version_no = logical_model.revision,
        invariant = error.to_string(),
    );
    ExecutionPlanBuildError::TargetInvariant(
        "Logical model availability snapshot is internally inconsistent.".to_string(),
    )
}

fn logical_availability_error(
    evaluation: &ModelAvailabilityEvaluation,
    operation: RequestOperation,
) -> ExecutionPlanBuildError {
    if evaluation.static_channel_error == Some(ChannelPlanningFailure::InvalidPatch) {
        return if evaluation
            .request_patch_failure
            .as_ref()
            .is_some_and(|patch| patch.has_conflicts)
        {
            ExecutionPlanBuildError::PatchConfiguration(
                "Request Patch configuration contains conflicting rules.".to_string(),
            )
        } else {
            ExecutionPlanBuildError::InvalidPatch(
                "The requested Patch suffix is not executable for this Channel API.".to_string(),
            )
        };
    }
    let blocker = evaluation.cell.primary_blocker;
    match blocker.map(|decision| (decision.stage, decision.reason_code)) {
        Some((AvailabilityStage::ApiKeyState | AvailabilityStage::GroupAccess, _)) => {
            ExecutionPlanBuildError::AccessDenied(
                "Access denied because the API key or its User group is not permitted.".to_string(),
            )
        }
        Some((AvailabilityStage::OperationCapability, _)) => {
            ExecutionPlanBuildError::CapabilityMismatch(format!(
                "Logical model '{}' does not expose the {:?} capability.",
                evaluation.logical_model.name, operation
            ))
        }
        Some((AvailabilityStage::LogicalModelState | AvailabilityStage::TargetResolution, _)) => {
            logical_unavailable(&evaluation.logical_model.name)
        }
        Some((
            AvailabilityStage::ChannelApiAvailability,
            AvailabilityReasonCode::ChannelApiUnavailable,
        )) => ExecutionPlanBuildError::UnsupportedCapability(
            "No static Channel API supports the requested operation and suffix.".to_string(),
        ),
        Some((AvailabilityStage::ChannelApiAvailability, reason)) => {
            ExecutionPlanBuildError::ProviderConfiguration(format!(
                "No static Channel API candidate is available ({reason:?})."
            ))
        }
        Some((AvailabilityStage::RequestPatch, AvailabilityReasonCode::PatchSuffixUnavailable)) => {
            ExecutionPlanBuildError::InvalidPatch(
                "The requested Patch suffix is not executable for this Channel API.".to_string(),
            )
        }
        Some((AvailabilityStage::RequestPatch, reason)) => {
            ExecutionPlanBuildError::ProviderConfiguration(format!(
                "Request Patch configuration is not executable ({reason:?})."
            ))
        }
        None if evaluation.cell.conclusion == AvailabilityCellConclusion::NotApplicable => {
            ExecutionPlanBuildError::UnsupportedCapability(
                "The requested Logical Model variant does not support this operation.".to_string(),
            )
        }
        None => ExecutionPlanBuildError::TargetInvariant(
            "Logical model availability is not executable without a blocker.".to_string(),
        ),
    }
}

fn record_resolved_target(evidence: &RequestEvidenceHandle, resolved: &ResolvedCatalogModel) {
    evidence.record_requested_model(
        &resolved.requested_name,
        &resolved.base_requested_name,
        resolved.requested_patch_suffix.as_deref(),
    );
    let real_model_name = resolved
        .model
        .real_model_name
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or(&resolved.model.model_name);
    if !evidence.record_target_identity(
        ProviderSnapshot {
            id: resolved.provider.id,
            version_id: resolved.provider.version_id,
            provider_key: resolved.provider.provider_key.clone(),
            name: resolved.provider.name.clone(),
        },
        ModelSnapshot {
            id: resolved.model.id,
            version_id: resolved.model.version_id,
            name: resolved.model.model_name.clone(),
            real_model_name: real_model_name.to_string(),
        },
    ) {
        crate::warn_event!(
            "persistence.request_record_fact_not_recorded",
            field_kind = "target_identity",
            reason = "already_recorded_or_terminal",
        );
    }
}

fn record_request_patch_failure(
    evaluation: &cyder_domain::request_patch::RequestPatchEvaluation,
    evidence: &RequestEvidenceHandle,
) {
    let trace =
        crate::proxy::runtime::request_patch::runtime_request_patch_trace_from_plan(evaluation);
    if let Err(validation_error) =
        crate::proxy::runtime::request_patch::record_runtime_request_patch_diagnostics(
            &trace, evidence,
        )
    {
        crate::error_event!(
            "persistence.request_patch_diagnostic_invalid",
            field = validation_error.field,
            reason = validation_error.reason,
        );
    }
}

fn planning_error(error: ChannelPlanningError) -> ExecutionPlanBuildError {
    let mut message = format!("Channel API planning failed: {}.", error.failure.as_key());
    if let Some((_, failure)) = &error.transform_failure {
        message.push_str(&format!(
            " {} / {}: {}.",
            failure.phase.as_str(),
            failure.semantic_unit.as_str(),
            failure.reason_code.as_str(),
        ));
        if let Some(validation) = &failure.request_validation {
            message.push_str(&format!(" {validation}"));
        }
    }
    let invalid_patch_has_conflicts = error
        .request_patch_failure
        .as_ref()
        .is_some_and(|patch| patch.has_conflicts);
    match error.failure {
        crate::service::channel_planner::ChannelPlanningFailure::UnsupportedOperation
        | crate::service::channel_planner::ChannelPlanningFailure::NoLegalApi => {
            ExecutionPlanBuildError::UnsupportedCapability(message)
        }
        crate::service::channel_planner::ChannelPlanningFailure::InvalidPatch
            if invalid_patch_has_conflicts =>
        {
            ExecutionPlanBuildError::PatchConfiguration(message)
        }
        crate::service::channel_planner::ChannelPlanningFailure::InvalidPatch => {
            ExecutionPlanBuildError::InvalidPatch(message)
        }
        crate::service::channel_planner::ChannelPlanningFailure::UnsupportedRequestContract
        | crate::service::channel_planner::ChannelPlanningFailure::UnsupportedControlField
        | crate::service::channel_planner::ChannelPlanningFailure::CriticalSemanticMismatch => {
            ExecutionPlanBuildError::InvalidRequest(message)
        }
        _ => ExecutionPlanBuildError::ProviderConfiguration(message),
    }
}

fn provider_key_strategy(
    strategy: crate::service::runtime::GroupItemSelectionStrategy,
) -> ProviderKeySelectionStrategyV1 {
    match strategy {
        crate::service::runtime::GroupItemSelectionStrategy::Queue => {
            ProviderKeySelectionStrategyV1::Queue
        }
        crate::service::runtime::GroupItemSelectionStrategy::Random => {
            ProviderKeySelectionStrategyV1::Random
        }
    }
}

fn provider_key_failure(
    failure: crate::service::runtime::ProviderKeySelectionFailure,
) -> ProviderKeySelectionFailureV1 {
    match failure {
        crate::service::runtime::ProviderKeySelectionFailure::NoEnabledKey => {
            ProviderKeySelectionFailureV1::NoEnabledKey
        }
        crate::service::runtime::ProviderKeySelectionFailure::RuntimeStateUnavailable => {
            ProviderKeySelectionFailureV1::RuntimeStateUnavailable
        }
    }
}

fn resolve_image_execution_requirements(
    catalog: &CacheModelsCatalog,
    tool_allowed: impl Fn(&CacheProvider, &CacheModel) -> bool,
    resolved: &ResolvedCatalogModel,
    channel_api: cyder_domain::channel::ChannelApiIdentity,
    operation: RequestOperation,
    request_body: Option<&Value>,
    downstream_protocol: DownstreamProtocol,
    is_stream: bool,
) -> Result<(Option<HostedImageToolTarget>, bool), ExecutionPlanBuildError> {
    use cyder_transform::gemini_images::{GeminiOutputIntent, classify_gemini_output_intent};

    let mut requires_image_resources = matches!(
        operation,
        RequestOperation::ImageGeneration | RequestOperation::ImageEdit
    );
    if operation != RequestOperation::Conversation {
        return Ok((None, requires_image_resources));
    }

    // OpenRouter and New API Chat return native image output only when the request asks for
    // it. The gateway accepts that request only when the model exposes the
    // capability and the selected downstream can carry the image without turning
    // it into text or a fabricated tool call; the other entry points are refused
    // before dispatch instead of acting as a lossy fallback.
    if matches!(
        channel_api.channel_type,
        cyder_domain::channel::ChannelType::Openrouter | cyder_domain::channel::ChannelType::NewApi
    ) && channel_api.api_id == ChannelApiId::ChatCompletions
    {
        let body = request_body.ok_or_else(|| {
            ExecutionPlanBuildError::InvalidRequest(
                "Chat capability planning requires the request body.".into(),
            )
        })?;
        let intent = cyder_transform::openrouter_images::classify_chat_output_intent(body)
            .map_err(|_| {
                ExecutionPlanBuildError::InvalidRequest(
                    "Chat response modalities may only list text and image.".into(),
                )
            })?;
        if intent == cyder_transform::openrouter_images::ChatOutputIntent::IncludesImage {
            if !resolved
                .model
                .supports_capability("CONVERSATION_IMAGE_OUTPUT")
            {
                return Err(ExecutionPlanBuildError::UnsupportedCapability(
                    "The selected model does not expose conversation image output.".into(),
                ));
            }
            if is_stream {
                return Err(ExecutionPlanBuildError::InvalidRequest(
                    "Streaming conversation image output has no lossless downstream projection."
                        .into(),
                ));
            }
            if downstream_protocol != DownstreamProtocol::Openai {
                return Err(ExecutionPlanBuildError::InvalidRequest(
                    "The selected downstream protocol cannot carry native chat image output."
                        .into(),
                ));
            }
            requires_image_resources = true;
        }
        return Ok((None, requires_image_resources));
    }

    if channel_api.api_id == ChannelApiId::GenerateContent {
        let body = request_body.ok_or_else(|| {
            ExecutionPlanBuildError::InvalidRequest(
                "GenerateContent capability planning requires the request body.".into(),
            )
        })?;
        let intent = classify_gemini_output_intent(
            body,
            resolved
                .model
                .supports_capability("CONVERSATION_IMAGE_OUTPUT"),
        )
        .map_err(|error| {
            ExecutionPlanBuildError::InvalidRequest(format!(
                "Invalid Gemini response modalities: {error}."
            ))
        })?;
        if intent == GeminiOutputIntent::IncludesImage {
            if !resolved
                .model
                .supports_capability("CONVERSATION_IMAGE_OUTPUT")
            {
                return Err(ExecutionPlanBuildError::UnsupportedCapability(
                    "The selected model does not expose conversation image output.".into(),
                ));
            }
            requires_image_resources = true;
        }
    }

    if channel_api.api_id != ChannelApiId::Responses {
        return Ok((None, requires_image_resources));
    }
    let Some(tools) = request_body
        .and_then(|body| body.get("tools"))
        .and_then(Value::as_array)
    else {
        return Ok((None, requires_image_resources));
    };
    let image_tools = tools
        .iter()
        .filter(|tool| tool.get("type").and_then(Value::as_str) == Some("image_generation"))
        .collect::<Vec<_>>();
    if image_tools.is_empty() {
        return Ok((None, requires_image_resources));
    }
    if image_tools.len() != 1 {
        return Err(ExecutionPlanBuildError::InvalidRequest(
            "A Responses request may contain exactly one image_generation tool.".into(),
        ));
    }
    if !resolved
        .model
        .supports_capability("CONVERSATION_IMAGE_OUTPUT")
    {
        return Err(ExecutionPlanBuildError::UnsupportedCapability(
            "The selected model does not expose conversation image output.".into(),
        ));
    }
    let configured = image_tools[0].get("model");
    if channel_api.channel_type == cyder_domain::channel::ChannelType::Xai && configured.is_some() {
        return Err(ExecutionPlanBuildError::InvalidRequest(
            "xAI image_generation does not accept a tool model.".into(),
        ));
    }
    let tool = match configured {
        None | Some(Value::Null) => resolved
            .model
            .default_image_tool_model_id
            .and_then(|id| catalog.models.iter().find(|model| model.id == id)),
        Some(Value::String(name))
            if !name.is_empty()
                && name.trim() == name
                && !name.contains('/')
                && !name.contains('@') =>
        {
            catalog.models.iter().find(|model| {
                model.provider_id == resolved.provider.id && model.model_name == *name
            })
        }
        Some(Value::String(_)) => {
            return Err(ExecutionPlanBuildError::InvalidRequest(
                "Hosted image tool model must be an exact physical name.".into(),
            ));
        }
        Some(_) => {
            return Err(ExecutionPlanBuildError::InvalidRequest(
                "Hosted image tool model must be a string or null.".into(),
            ));
        }
    }
    .filter(|model| {
        model.provider_id == resolved.provider.id
            && model.is_enabled
            && model.supports_capability("HOSTED_IMAGE_TOOL")
    })
    .ok_or_else(|| {
        ExecutionPlanBuildError::UnsupportedCapability(
            "The configured hosted image tool is unavailable.".into(),
        )
    })?;
    if !tool_allowed(&resolved.provider, tool) {
        return Err(ExecutionPlanBuildError::AccessDenied(
            "The User group does not permit the hosted image tool model.".into(),
        ));
    }
    let upstream_model_name = tool
        .real_model_name
        .clone()
        .unwrap_or_else(|| tool.model_name.clone());
    requires_image_resources = true;
    Ok((
        Some(HostedImageToolTarget {
            model: Arc::new(tool.clone()),
            identity: cyder_transform::responses_image_tool::FrozenHostedImageToolIdentity {
                provider_id: tool.provider_id,
                model_id: tool.id,
                model_version_id: tool.version_id,
                public_name: tool.model_name.clone(),
                upstream_model_name,
            },
        }),
        requires_image_resources,
    ))
}

fn diagnostic_target_error(error: DiagnosticTargetError) -> ExecutionPlanBuildError {
    match error {
        DiagnosticTargetError::CapabilityUnavailable
        | DiagnosticTargetError::OperationUnsupported
        | DiagnosticTargetError::StreamingUnsupported => {
            ExecutionPlanBuildError::CapabilityMismatch(error.to_string())
        }
        DiagnosticTargetError::InvalidPatch => {
            ExecutionPlanBuildError::InvalidPatch(error.to_string())
        }
        DiagnosticTargetError::CredentialMismatch => {
            ExecutionPlanBuildError::ProviderConfiguration(error.to_string())
        }
        DiagnosticTargetError::StaleOrForeignTarget
        | DiagnosticTargetError::DisabledStateNotAllowed
        | DiagnosticTargetError::UnknownApi
        | DiagnosticTargetError::InvalidProof => {
            ExecutionPlanBuildError::TargetInvariant(error.to_string())
        }
    }
}

pub(crate) async fn resolve_diagnostic_execution_target(
    app_state: &Arc<AppState>,
    input: DiagnosticExecutionTargetInput,
) -> Result<ResolvedDiagnosticExecutionTarget, ExecutionPlanBuildError> {
    let catalog = app_state
        .catalog()
        .get_models_catalog()
        .await
        .map_err(|_| {
            ExecutionPlanBuildError::CatalogUnavailable(
                "Diagnostic target catalog is unavailable.".to_string(),
            )
        })?;
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == input.provider_id)
        .cloned()
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetNotFound(
                "Diagnostic Provider no longer exists.".to_string(),
            )
        })?;
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == input.model_id)
        .cloned()
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetNotFound(
                "Diagnostic Model no longer exists.".to_string(),
            )
        })?;
    let credential = cyder_database::provider::ProviderApiKeyRepository::get_summary_by_id(
        &app_state.database(),
        provider.id,
        input.credential_id,
    )
    .await
    .map_err(|_| {
        ExecutionPlanBuildError::ProviderConfiguration(
            "The diagnostic Provider credential is unavailable.".to_string(),
        )
    })?;
    let diagnostic = resolve_diagnostic_channel_target(DiagnosticChannelTargetInput {
        entry_kind: input.entry_kind,
        case_id: input.case_id,
        provider: &provider,
        expected_provider_id: input.provider_id,
        expected_provider_version_id: input.provider_version_id,
        model: &model,
        expected_model_id: input.model_id,
        expected_model_version_id: input.model_version_id,
        credential: &credential,
        api: input.api,
        is_stream: input.is_stream,
        request_patch_variants: &catalog.request_patch_variants,
        requested_patch_suffix: input.requested_patch_suffix.as_deref(),
    })
    .map_err(diagnostic_target_error)?;
    let selected_credential = SelectedProviderCredential::for_diagnostic(
        diagnostic.proof().clone(),
        credential,
        provider.channel_config.use_proxy(),
    )
    .map_err(|error| ExecutionPlanBuildError::ProviderConfiguration(error.to_string()))?;
    Ok(ResolvedDiagnosticExecutionTarget {
        catalog,
        provider: Arc::new(provider),
        model: Arc::new(model),
        diagnostic,
        selected_credential,
        requested_patch_suffix: input.requested_patch_suffix,
    })
}

pub(crate) fn build_diagnostic_execution_plan(
    app_state: &Arc<AppState>,
    access: &UserModelAccessLease,
    user_id: i64,
    evidence: &RequestEvidenceHandle,
    resolved: ResolvedDiagnosticExecutionTarget,
    downstream_protocol: DownstreamProtocol,
    request_body: Option<&Value>,
) -> Result<ExecutionPlan, ExecutionPlanBuildError> {
    let physical = PhysicalModelIdentity::try_new(resolved.provider.id, resolved.model.id)
        .map_err(|error| ExecutionPlanBuildError::TargetInvariant(error.to_string()))?;
    if !access
        .evaluate(user_id, ModelAccessTarget::Direct(physical))
        .is_allowed()
    {
        return Err(ExecutionPlanBuildError::AccessDenied(
            "The diagnostic consumer User group does not permit the physical Provider/Model."
                .to_string(),
        ));
    }
    let requested_name = format!(
        "{}/{}{}",
        resolved.provider.provider_key,
        resolved.model.model_name,
        resolved
            .requested_patch_suffix
            .as_deref()
            .map(|suffix| format!("-{suffix}"))
            .unwrap_or_default()
    );
    if !evidence.record_requested_model(
        &requested_name,
        &format!(
            "{}/{}",
            resolved.provider.provider_key, resolved.model.model_name
        ),
        resolved.requested_patch_suffix.as_deref(),
    ) || !evidence.record_target_identity(
        ProviderSnapshot {
            id: resolved.provider.id,
            version_id: resolved.provider.version_id,
            provider_key: resolved.provider.provider_key.clone(),
            name: resolved.provider.name.clone(),
        },
        ModelSnapshot {
            id: resolved.model.id,
            version_id: resolved.model.version_id,
            name: resolved.model.model_name.clone(),
            real_model_name: resolved
                .model
                .real_model_name
                .clone()
                .unwrap_or_else(|| resolved.model.model_name.clone()),
        },
    ) {
        return Err(ExecutionPlanBuildError::TargetInvariant(
            "Diagnostic target evidence could not be frozen.".to_string(),
        ));
    }
    let upstream_model = resolved
        .model
        .real_model_name
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetInvariant(
                "Diagnostic upstream model identity is unavailable.".to_string(),
            )
        })?;
    let transform_context = TransformContext::new(Arc::clone(app_state.id_generator()));
    let channel_api = plan_diagnostic_channel_api(DiagnosticChannelPlanningInput {
        provider: &resolved.provider,
        model: &resolved.model,
        identity: resolved.diagnostic.identity().api(),
        request_contract: resolved.diagnostic.request_contract(),
        rules_version: resolved.diagnostic.identity().rules_version(),
        request_patch: resolved.diagnostic.request_patch(),
        original_policy: resolved.diagnostic.proof().original_policy(),
        downstream_protocol,
        operation: resolved.diagnostic.proof().operation(),
        request_body,
        upstream_model,
        is_stream: resolved.diagnostic.proof().is_stream(),
        transform_context: &transform_context,
    })
    .map_err(planning_error)?;
    if let Some(summary) = channel_api.generation_summary() {
        match evidence.record_transform_diagnostics(
            TransformSegmentV3::Request,
            protocols_share_wire_format(
                downstream_protocol,
                channel_api.request_contract().wire_protocol(),
            ),
            summary,
            None,
        ) {
            Ok(true) => {}
            Ok(false) => {
                return Err(ExecutionPlanBuildError::TargetInvariant(
                    "Diagnostic request transform evidence was already frozen.".to_string(),
                ));
            }
            Err(_) => {
                return Err(ExecutionPlanBuildError::TargetInvariant(
                    "Diagnostic request transform evidence is invalid.".to_string(),
                ));
            }
        }
    }
    let selected_snapshot = resolved
        .diagnostic
        .freeze_selected_api()
        .map_err(diagnostic_target_error)?;
    if !evidence.record_channel_api(selected_snapshot) {
        return Err(ExecutionPlanBuildError::TargetInvariant(
            "Diagnostic Channel API evidence could not be frozen.".to_string(),
        ));
    }
    let (hosted_image_tool, requires_image_resources) = resolve_image_execution_requirements(
        &resolved.catalog,
        |provider, model| {
            access
                .evaluate(
                    user_id,
                    ModelAccessTarget::Direct(PhysicalModelIdentity {
                        provider_id: provider.id,
                        model_id: model.id,
                    }),
                )
                .is_allowed()
        },
        &ResolvedCatalogModel {
            provider: (*resolved.provider).clone(),
            model: (*resolved.model).clone(),
            requested_name: requested_name.clone(),
            base_requested_name: format!(
                "{}/{}",
                resolved.provider.provider_key, resolved.model.model_name
            ),
            requested_patch_suffix: resolved.requested_patch_suffix.clone(),
            logical_model: None,
        },
        channel_api.identity(),
        resolved.diagnostic.proof().operation(),
        request_body,
        downstream_protocol,
        resolved.diagnostic.proof().is_stream(),
    )?;
    Ok(ExecutionPlan {
        operation: resolved.diagnostic.proof().operation(),
        requested_name,
        base_requested_name: format!(
            "{}/{}",
            resolved.provider.provider_key, resolved.model.model_name
        ),
        resolved_patch_suffix: resolved.requested_patch_suffix.clone(),
        resolution_namespace: RequestedModelNamespace::Direct,
        logical_model: None,
        public_model_identity: None,
        target: ExecutionTarget {
            provider: resolved.provider,
            model: resolved.model,
            downstream_protocol,
            channel_api,
            frozen_channel_api: resolved.diagnostic.identity(),
            selected_credential: resolved.selected_credential,
            requested_patch_suffix: resolved.requested_patch_suffix,
            hosted_image_tool,
            requires_image_resources,
        },
    })
}

pub(crate) async fn build_execution_plan(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    evidence: &RequestEvidenceHandle,
    requested_name: &str,
    downstream_protocol: DownstreamProtocol,
    request_operation: RequestOperation,
    request_body: Option<&Value>,
    is_stream: bool,
) -> Result<ExecutionPlan, ExecutionPlanBuildError> {
    let (access, user_id) = app_state
        .user_model_access()
        .trusted_key_lease(api_key)
        .await
        .map_err(|error| {
            ExecutionPlanBuildError::CatalogUnavailable(format!(
                "User model access is unavailable: {error}"
            ))
        })?;
    let allow_patch_suffix = matches!(
        request_operation,
        RequestOperation::Conversation
            | RequestOperation::ImageGeneration
            | RequestOperation::ImageEdit
    );
    let namespace = classify_requested_model_namespace(requested_name)?;
    let catalog_error = |err| {
        error!(
            "Error loading models catalog while resolving '{}': {:?}",
            requested_name, err
        );
        ExecutionPlanBuildError::CatalogUnavailable(format!(
            "Internal server error while loading model catalog for '{}'.",
            requested_name
        ))
    };
    let catalog = app_state
        .catalog()
        .get_models_catalog()
        .await
        .map_err(catalog_error)?;

    let resolved = if namespace == RequestedModelNamespace::Direct {
        let resolved = resolve_catalog_model(catalog.as_ref(), requested_name, allow_patch_suffix)?;
        let physical = PhysicalModelIdentity::try_new(resolved.provider.id, resolved.model.id)
            .map_err(|error| ExecutionPlanBuildError::TargetInvariant(error.to_string()))?;
        if !access
            .evaluate(user_id, ModelAccessTarget::Direct(physical))
            .is_allowed()
        {
            return Err(ExecutionPlanBuildError::AccessDenied(format!(
                "Access denied by User group model access for '{}'.",
                requested_name
            )));
        }
        ensure_model_capability(&resolved, request_operation)?;
        resolved
    } else {
        let (public_name, logical_model) =
            resolve_logical_public_name(catalog.as_ref(), requested_name)?;
        let (base_requested_name, resolved_patch_suffix) = if allow_patch_suffix {
            (&public_name.base_name, public_name.suffix.as_deref())
        } else {
            (&public_name.public_name, None)
        };
        if !evidence.record_requested_model(
            &public_name.public_name,
            base_requested_name,
            resolved_patch_suffix,
        ) {
            return Err(ExecutionPlanBuildError::TargetInvariant(
                "Logical requested-model identity could not be frozen for this request."
                    .to_string(),
            ));
        }
        let logical_snapshot = LogicalModelSnapshot::try_new(
            logical_model.id,
            logical_model.version_id,
            logical_model.name.clone(),
            logical_model.revision,
        )
        .map_err(|error| {
            ExecutionPlanBuildError::TargetInvariant(format!(
                "Logical model snapshot is invalid: {error}"
            ))
        })?;
        if !evidence.record_logical_model(logical_snapshot) {
            return Err(ExecutionPlanBuildError::TargetInvariant(
                "Logical model snapshot could not be frozen for this request.".to_string(),
            ));
        }
        let cell =
            AvailabilityCellKey::try_new(downstream_protocol, request_operation).map_err(|_| {
                ExecutionPlanBuildError::CapabilityMismatch(format!(
                    "The requested protocol does not define the {:?} operation.",
                    request_operation
                ))
            })?;
        let evaluation = evaluate_model_availability(ModelAvailabilityInput {
            catalog: catalog.as_ref(),
            public_name,
            cell,
            api_key: Some(api_key),
            group_access: Some(ModelAvailabilityGroupAccess {
                user_id,
                snapshot: access.snapshot(),
            }),
            now_ms: Utc::now().timestamp_millis(),
        })
        .map_err(|error| availability_invariant_error(logical_model, error))?;
        if !evaluation.cell.request_usable.unwrap_or(false) {
            if let Some(patch_failure) = evaluation.request_patch_failure.as_ref() {
                record_request_patch_failure(patch_failure, evidence);
            }
            if matches!(
                evaluation
                    .cell
                    .primary_blocker
                    .map(|decision| decision.stage),
                Some(AvailabilityStage::ChannelApiAvailability | AvailabilityStage::RequestPatch)
            ) {
                let resolved = resolved_logical_catalog_model(&evaluation)?;
                record_resolved_target(evidence, &resolved);
                if let Some(failure) = evaluation.static_channel_error {
                    let context = TransformContext::new(Arc::clone(app_state.id_generator()));
                    let frozen_failure = plan_channel_api(ChannelPlanningInput {
                        provider: &resolved.provider,
                        model: &resolved.model,
                        credentials: &[],
                        request_patch_variants: &catalog.request_patch_variants,
                        requested_patch_suffix: resolved.requested_patch_suffix.as_deref(),
                        downstream_protocol,
                        operation: request_operation,
                        request_body,
                        upstream_model: resolved
                            .model
                            .real_model_name
                            .as_deref()
                            .filter(|value| !value.is_empty())
                            .unwrap_or(&resolved.model.model_name),
                        is_stream,
                        transform_context: &context,
                    })
                    .err()
                    .and_then(|error| error.generation_planning_failure);
                    let _ = evidence.record_diagnostic(
                        cyder_domain::enums::ExecutionStage::Capability,
                        DiagnosticDetailV5::ChannelApiPlanningFailed(
                            ChannelApiPlanningFailedDetailV3 {
                                generation_planning_failure: frozen_failure.clone(),
                                provider_id: resolved.provider.id,
                                channel_type: resolved.provider.channel_type,
                                operation: request_operation,
                                downstream_protocol,
                                failure: if frozen_failure.is_some() {
                                    cyder_domain::request_evidence::ChannelApiPlanningFailureV2::NoLegalApi
                                } else { failure.evidence_kind() },
                                total_count: u32::try_from(frozen_failure.as_ref().map_or(
                                    resolved.provider.channel_type.definition().apis.len(),
                                    |proof| proof.candidates().len(),
                                )).expect("bounded channel API registry"),
                                eligible_count: 0,
                                protocol_match_count: 0,
                            },
                        ),
                    );
                }
            }
            return Err(logical_availability_error(&evaluation, request_operation));
        }
        resolved_logical_catalog_model(&evaluation)?
    };
    record_resolved_target(evidence, &resolved);

    let credential_snapshot = app_state
        .catalog()
        .get_provider_api_keys(resolved.provider.id)
        .await
        .map_err(|_| {
            ExecutionPlanBuildError::ProviderConfiguration(
                "Provider credential snapshot is unavailable.".to_string(),
            )
        })?;
    let upstream_model = resolved
        .model
        .real_model_name
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or(&resolved.model.model_name);
    let transform_context = TransformContext::new(Arc::clone(app_state.id_generator()));
    let channel_api = match plan_channel_api(ChannelPlanningInput {
        provider: &resolved.provider,
        model: &resolved.model,
        credentials: credential_snapshot.as_ref(),
        request_patch_variants: &catalog.request_patch_variants,
        requested_patch_suffix: resolved.requested_patch_suffix.as_deref(),
        downstream_protocol,
        operation: request_operation,
        request_body,
        upstream_model,
        is_stream,
        transform_context: &transform_context,
    }) {
        Ok(plan) => plan,
        Err(error) => {
            if let Some(evaluation) = error.request_patch_failure.as_ref() {
                record_request_patch_failure(evaluation, evidence);
            }
            if let Some((api, failure)) = error.transform_failure.as_ref() {
                let request_contract = api
                    .definition()
                    .expect("planner failure API identity must remain defined")
                    .request_contract;
                match evidence.record_transform_diagnostics(
                    TransformSegmentV3::Request,
                    protocols_share_wire_format(
                        downstream_protocol,
                        request_contract.wire_protocol(),
                    ),
                    &failure.summary,
                    Some(failure),
                ) {
                    Ok(true) => {}
                    Ok(false) => crate::warn_event!(
                        "persistence.request_transform_diagnostic_not_recorded",
                        segment = "REQUEST",
                        reason = "duplicate_or_terminal",
                    ),
                    Err(error) => {
                        crate::error_event!(
                            "persistence.request_transform_diagnostic_invalid",
                            segment = "REQUEST",
                            field = error.field,
                            reason = error.reason,
                        );
                    }
                }
            }
            let counts = error.counts;
            let _ = evidence.record_diagnostic(
                cyder_domain::enums::ExecutionStage::Capability,
                DiagnosticDetailV5::ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3 {
                    generation_planning_failure: error.generation_planning_failure.clone(),
                    provider_id: resolved.provider.id,
                    channel_type: resolved.provider.channel_type,
                    operation: request_operation,
                    downstream_protocol,
                    failure: if error.generation_planning_failure.is_some() {
                        cyder_domain::request_evidence::ChannelApiPlanningFailureV2::NoLegalApi
                    } else {
                        error.failure.evidence_kind()
                    },
                    total_count: error.generation_planning_failure.as_ref().map_or(
                        counts.total_count,
                        |proof| {
                            u32::try_from(proof.candidates().len())
                                .expect("bounded generation registry")
                        },
                    ),
                    eligible_count: counts.eligible_count,
                    protocol_match_count: counts.protocol_match_count,
                }),
            );
            return Err(planning_error(error));
        }
    };
    if request_operation == RequestOperation::Conversation {
        let summary = channel_api
            .generation_summary()
            .expect("generation plan must freeze one Transform summary");
        match evidence.record_transform_diagnostics(
            TransformSegmentV3::Request,
            protocols_share_wire_format(
                downstream_protocol,
                channel_api.request_contract().wire_protocol(),
            ),
            summary,
            None,
        ) {
            Ok(true) => {}
            Ok(false) => crate::warn_event!(
                "persistence.request_transform_diagnostic_not_recorded",
                segment = "REQUEST",
                reason = "duplicate_or_terminal",
            ),
            Err(_error) => crate::error_event!(
                "persistence.request_transform_diagnostic_invalid",
                segment = "REQUEST",
            ),
        }
    }
    let (hosted_image_tool, requires_image_resources) = resolve_image_execution_requirements(
        catalog.as_ref(),
        |provider, model| {
            access
                .evaluate(
                    user_id,
                    ModelAccessTarget::Direct(PhysicalModelIdentity {
                        provider_id: provider.id,
                        model_id: model.id,
                    }),
                )
                .is_allowed()
        },
        &resolved,
        channel_api.identity(),
        request_operation,
        request_body,
        downstream_protocol,
        is_stream,
    )?;
    let frozen_channel_api = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: resolved.provider.id,
        provider_version_id: resolved.provider.version_id,
        model_id: resolved.model.id,
        model_version_id: resolved.model.version_id,
        api: channel_api.identity(),
        request_contract: channel_api.request_contract(),
        rules_version: channel_api.rules_version(),
    })
    .map_err(|error| {
        ExecutionPlanBuildError::TargetInvariant(format!(
            "Selected Channel API identity could not be frozen: {error}."
        ))
    })?;
    let selected_credential = match select_provider_credential(
        resolved.provider.id,
        frozen_channel_api
            .api()
            .channel_type
            .definition()
            .credential_form,
        resolved.provider.provider_api_key_mode.clone(),
        resolved.provider.channel_config.use_proxy(),
        app_state,
    )
    .await
    .map_err(|error| {
        ExecutionPlanBuildError::ProviderConfiguration(format!(
            "Provider credential selection failed: {error}."
        ))
    })? {
        ProviderCredentialSelectionOutcome::Selected(selected) => selected,
        ProviderCredentialSelectionOutcome::Failed {
            strategy,
            eligible_count,
            failure,
        } => {
            let _ = evidence.record_diagnostic(
                cyder_domain::enums::ExecutionStage::Materialize,
                DiagnosticDetailV5::ProviderKeySelectionFailed(
                    ProviderKeySelectionFailedDetailV1 {
                        strategy: provider_key_strategy(strategy),
                        eligible_count,
                        failure: provider_key_failure(failure),
                    },
                ),
            );
            return Err(ExecutionPlanBuildError::ProviderConfiguration(format!(
                "Provider credential selection failed: {failure:?}."
            )));
        }
    };
    let frozen_patch = channel_api
        .request_patch()
        .map(|evaluation| FrozenRequestPatchSnapshot::capture(frozen_channel_api, evaluation))
        .transpose()
        .map_err(|error| {
            ExecutionPlanBuildError::TargetInvariant(format!(
                "Selected Request Patch identity could not be frozen: {error}."
            ))
        })?;
    let selected_snapshot = SelectedChannelApiSnapshot::try_new_current_for_operation(
        frozen_channel_api,
        request_operation,
        channel_api.selection_reason(),
        Some(&selected_credential.evidence_summary()),
        frozen_patch,
        channel_api.generation_api_policy().clone(),
        channel_api.generation_selection().cloned(),
    )
    .map_err(|error| {
        ExecutionPlanBuildError::TargetInvariant(format!(
            "Selected Channel API snapshot could not be frozen: {error}."
        ))
    })?;
    if !evidence.record_channel_api(selected_snapshot) {
        return Err(ExecutionPlanBuildError::TargetInvariant(
            "Selected Channel API snapshot could not be attached to this request.".to_string(),
        ));
    }
    let counts = channel_api.counts();
    let _ = evidence.record_diagnostic(
        cyder_domain::enums::ExecutionStage::Capability,
        DiagnosticDetailV5::ChannelApiSelected(ChannelApiSelectedDetailV3 {
            generation_selection: channel_api.generation_selection().cloned(),
            identity: frozen_channel_api,
            downstream_protocol,
            reason: channel_api.selection_reason(),
            total_count: counts.total_count,
            eligible_count: counts.eligible_count,
            protocol_match_count: counts.protocol_match_count,
        }),
    );
    let _ = evidence.record_diagnostic(
        cyder_domain::enums::ExecutionStage::Materialize,
        DiagnosticDetailV5::ProviderKeySelected(ProviderKeySelectedDetailV1 {
            strategy: provider_key_strategy(selected_credential.selection_strategy()),
            eligible_count: selected_credential.eligible_count(),
            provider_key_id: selected_credential.key_id(),
        }),
    );

    let public_model_identity = resolved
        .logical_model
        .as_ref()
        .map(|_| resolved.requested_name.clone());
    Ok(ExecutionPlan {
        operation: request_operation,
        requested_name: resolved.requested_name,
        base_requested_name: resolved.base_requested_name,
        resolved_patch_suffix: resolved.requested_patch_suffix.clone(),
        resolution_namespace: namespace,
        logical_model: resolved.logical_model,
        public_model_identity,
        target: ExecutionTarget {
            provider: Arc::new(resolved.provider),
            model: Arc::new(resolved.model),
            downstream_protocol,
            channel_api,
            frozen_channel_api,
            selected_credential,
            requested_patch_suffix: resolved.requested_patch_suffix,
            hosted_image_tool,
            requires_image_resources,
        },
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
