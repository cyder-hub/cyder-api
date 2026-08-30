use std::{fmt, sync::Arc};

use cyder_tools::log::error;
use {
    crate::proxy::auth::{evaluate_access_control, evaluate_logical_access_control},
    crate::service::{
        app_state::AppState,
        cache::types::{
            CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider,
            CacheUpstreamSource,
        },
        provider_http::normalize_provider_base_url,
        request_evidence::RequestEvidenceHandle,
        source_selector::{
            SourceSelection, SourceSelectionFailure, SourceSelectionMode,
            select_source as select_model_source,
        },
    },
    crate::utils::acl::{AclDecision, AclDecisionOrigin},
    cyder_domain::enums::{Action, DownstreamProtocol, ModelKind, RuleScope, UpstreamProtocol},
    cyder_domain::{
        request_evidence::{
            AclDecisionDetailV1, AclEffectV1, AclRuleScopeV1, DiagnosticDetailV3,
            LogicalModelSnapshot, ModelSnapshot, ProviderSnapshot, SourceSelectedDetailV1,
            SourceSelectionFailedDetailV1, SourceSelectionFailureV1, SourceSelectionModeV1,
            SourceSelectionReason, SourceSelectionReasonV1, SourceSnapshot, normalize_url,
        },
        request_patch::CatalogRequestPatchVariant,
    },
};

use super::super::{
    requested_model::{enabled_patch_suffixes, parse_patch_suffix},
    util::determine_upstream_protocol,
};

#[derive(Debug, Clone)]
pub(crate) struct ExecutionTarget {
    pub provider: Arc<CacheProvider>,
    pub model: Arc<CacheModel>,
    pub upstream_source: Arc<CacheUpstreamSource>,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: UpstreamProtocol,
    pub selection_reason: SourceSelectionReason,
    pub requested_patch_suffix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogicalExecutionIdentity {
    pub id: i64,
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

#[derive(Debug, Clone)]
pub(crate) struct ExecutionPlan {
    pub requested_name: String,
    pub base_requested_name: String,
    pub resolved_patch_suffix: Option<String>,
    pub resolution_namespace: RequestedModelNamespace,
    pub logical_model: Option<LogicalExecutionIdentity>,
    pub public_model_identity: Option<String>,
    pub target: ExecutionTarget,
    pub(crate) request_patch_variants: Arc<Vec<CatalogRequestPatchVariant>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExecutionPlanBuildError {
    InvalidModelFormat(String),
    TargetNotFound(String),
    AccessDenied(String),
    ModelKindMismatch(String),
    TargetInvariant(String),
    ProviderConfiguration(String),
    CatalogUnavailable(String),
}

impl ExecutionPlanBuildError {
    fn message(&self) -> &str {
        match self {
            Self::InvalidModelFormat(message)
            | Self::TargetNotFound(message)
            | Self::AccessDenied(message)
            | Self::ModelKindMismatch(message)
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
    cyder_domain::logical_model::validate_logical_model_name(requested_name).map_err(|error| {
        ExecutionPlanBuildError::InvalidModelFormat(format!(
            "Invalid logical model name '{requested_name}': {error}."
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
            model.provider_id == provider.id && model.model_name == model_name && model.is_enabled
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

fn logical_unavailable(name: &str) -> ExecutionPlanBuildError {
    ExecutionPlanBuildError::TargetNotFound(format!(
        "Logical model '{name}' is not currently available."
    ))
}

fn ensure_logical_model_enabled(
    logical_model: &CacheLogicalModel,
) -> Result<(), ExecutionPlanBuildError> {
    if logical_model.is_enabled {
        return Ok(());
    }
    Err(logical_unavailable(&logical_model.name))
}

fn ensure_logical_model_kind(
    logical_model: &CacheLogicalModel,
    required_model_kind: ModelKind,
) -> Result<(), ExecutionPlanBuildError> {
    if logical_model.model_kind == required_model_kind {
        return Ok(());
    }
    Err(ExecutionPlanBuildError::ModelKindMismatch(format!(
        "Logical model kind {:?} cannot execute an operation that requires {:?}.",
        logical_model.model_kind, required_model_kind
    )))
}

fn resolve_logical_catalog_model(
    catalog: &CacheModelsCatalog,
    logical_model: &CacheLogicalModel,
) -> Result<ResolvedCatalogModel, ExecutionPlanBuildError> {
    let (provider, model) = resolve_logical_physical_target(catalog, logical_model)?;

    Ok(ResolvedCatalogModel {
        provider: provider.clone(),
        model: model.clone(),
        requested_name: logical_model.name.clone(),
        base_requested_name: logical_model.name.clone(),
        requested_patch_suffix: None,
        logical_model: Some(LogicalExecutionIdentity {
            id: logical_model.id,
            name: logical_model.name.clone(),
            revision: logical_model.revision,
        }),
    })
}

pub(crate) fn resolve_logical_physical_target<'a>(
    catalog: &'a CacheModelsCatalog,
    logical_model: &CacheLogicalModel,
) -> Result<(&'a CacheProvider, &'a CacheModel), ExecutionPlanBuildError> {
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == logical_model.target_model_id)
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetInvariant(format!(
                "Logical model {} references a missing physical target.",
                logical_model.id
            ))
        })?;
    if model.model_kind != logical_model.model_kind {
        return Err(ExecutionPlanBuildError::TargetInvariant(format!(
            "Logical model {} kind does not match its physical target.",
            logical_model.id
        )));
    }
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == model.provider_id)
        .ok_or_else(|| {
            ExecutionPlanBuildError::TargetInvariant(format!(
                "Logical model {} references a physical target whose provider is missing.",
                logical_model.id
            ))
        })?;
    if !provider.is_enabled || !model.is_enabled {
        return Err(logical_unavailable(&logical_model.name));
    }
    Ok((provider, model))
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
            if resolved.model.model_kind != ModelKind::Chat {
                return Err(exact_error);
            }
            resolved.requested_name = suffix_name.original_requested_name;
            resolved.base_requested_name = suffix_name.base_requested_name;
            resolved.requested_patch_suffix = suffix_name.requested_suffix;
            Ok(resolved)
        }
        Err(error) => Err(error),
    }
}

fn ensure_model_kind(
    resolved: &ResolvedCatalogModel,
    required_model_kind: ModelKind,
) -> Result<(), ExecutionPlanBuildError> {
    if resolved.model.model_kind == required_model_kind {
        return Ok(());
    }
    Err(ExecutionPlanBuildError::ModelKindMismatch(format!(
        "Model kind {:?} cannot execute an operation that requires {:?}.",
        resolved.model.model_kind, required_model_kind
    )))
}

#[cfg(test)]
fn finalize_execution_plan(
    catalog: &CacheModelsCatalog,
    resolved: ResolvedCatalogModel,
    downstream_protocol: DownstreamProtocol,
    include_request_patches: bool,
) -> Result<ExecutionPlan, ExecutionPlanBuildError> {
    let selection = select_model_source(&resolved.provider, &resolved.model, downstream_protocol)
        .map_err(|error| {
        ExecutionPlanBuildError::ProviderConfiguration(format!(
            "source selection failed: {}",
            error.failure.as_key()
        ))
    })?;
    Ok(execution_plan_from_selection(
        catalog,
        resolved,
        downstream_protocol,
        include_request_patches,
        selection,
    ))
}

fn execution_plan_from_selection(
    catalog: &CacheModelsCatalog,
    resolved: ResolvedCatalogModel,
    downstream_protocol: DownstreamProtocol,
    include_request_patches: bool,
    selection: SourceSelection,
) -> ExecutionPlan {
    let upstream_source = Arc::new(selection.source);
    ExecutionPlan {
        requested_name: resolved.requested_name,
        base_requested_name: resolved.base_requested_name,
        resolved_patch_suffix: resolved.requested_patch_suffix.clone(),
        resolution_namespace: if resolved.logical_model.is_some() {
            RequestedModelNamespace::Logical
        } else {
            RequestedModelNamespace::Direct
        },
        public_model_identity: resolved
            .logical_model
            .as_ref()
            .map(|identity| identity.name.clone()),
        logical_model: resolved.logical_model,
        target: ExecutionTarget {
            provider: Arc::new(resolved.provider),
            model: Arc::new(resolved.model),
            upstream_protocol: determine_upstream_protocol(&upstream_source),
            upstream_source,
            downstream_protocol,
            selection_reason: selection.reason,
            requested_patch_suffix: resolved.requested_patch_suffix,
        },
        request_patch_variants: Arc::new(if include_request_patches {
            catalog.request_patch_variants.clone()
        } else {
            Vec::new()
        }),
    }
}

fn diagnostic_mode(mode: SourceSelectionMode) -> SourceSelectionModeV1 {
    match mode {
        SourceSelectionMode::InheritAll => SourceSelectionModeV1::InheritAll,
        SourceSelectionMode::Explicit => SourceSelectionModeV1::Explicit,
    }
}

fn diagnostic_reason(reason: SourceSelectionReason) -> SourceSelectionReasonV1 {
    match reason {
        SourceSelectionReason::ProtocolMatch => SourceSelectionReasonV1::ProtocolMatch,
        SourceSelectionReason::ProviderDefaultTransform => {
            SourceSelectionReasonV1::ProviderDefaultTransform
        }
        SourceSelectionReason::ModelDefaultTransform => {
            SourceSelectionReasonV1::ModelDefaultTransform
        }
    }
}

fn diagnostic_failure(failure: SourceSelectionFailure) -> SourceSelectionFailureV1 {
    match failure {
        SourceSelectionFailure::InvalidModeBindingState => {
            SourceSelectionFailureV1::InvalidModeBindingState
        }
        SourceSelectionFailure::BindingProviderMismatch => {
            SourceSelectionFailureV1::BindingProviderMismatch
        }
        SourceSelectionFailure::BindingSourceMissing => {
            SourceSelectionFailureV1::BindingSourceMissing
        }
        SourceSelectionFailure::DuplicateSource => SourceSelectionFailureV1::DuplicateSource,
        SourceSelectionFailure::DuplicateDefault => SourceSelectionFailureV1::DuplicateDefault,
        SourceSelectionFailure::ExplicitEmpty => SourceSelectionFailureV1::ExplicitEmpty,
        SourceSelectionFailure::NoEnabledSource => SourceSelectionFailureV1::NoEnabledSource,
        SourceSelectionFailure::NoProtocolMatch => SourceSelectionFailureV1::NoProtocolMatch,
        SourceSelectionFailure::ProviderDefaultMissing => {
            SourceSelectionFailureV1::ProviderDefaultMissing
        }
        SourceSelectionFailure::ProviderDefaultUnavailable => {
            SourceSelectionFailureV1::ProviderDefaultUnavailable
        }
        SourceSelectionFailure::ModelDefaultMissing => {
            SourceSelectionFailureV1::ModelDefaultMissing
        }
        SourceSelectionFailure::ModelDefaultUnavailable => {
            SourceSelectionFailureV1::ModelDefaultUnavailable
        }
    }
}

fn record_diagnostic(
    evidence: &RequestEvidenceHandle,
    stage: cyder_domain::enums::ExecutionStage,
    detail: DiagnosticDetailV3,
) {
    let kind = detail.kind().as_str();
    match evidence.record_diagnostic(stage, detail) {
        Ok(true) => {}
        Ok(false) => crate::warn_event!(
            "persistence.request_diagnostic_not_recorded",
            event_kind = kind,
            reason = "collector_rejected_or_full",
        ),
        Err(error) => crate::error_event!(
            "persistence.request_diagnostic_invalid",
            event_kind = kind,
            error = error.to_string(),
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
            provider_key: resolved.provider.provider_key.clone(),
            name: resolved.provider.name.clone(),
        },
        ModelSnapshot {
            id: resolved.model.id,
            name: resolved.model.model_name.clone(),
            real_model_name: real_model_name.to_string(),
            model_kind: resolved.model.model_kind,
        },
    ) {
        crate::warn_event!(
            "persistence.request_record_fact_not_recorded",
            field_kind = "target_identity",
            reason = "already_recorded_or_terminal",
        );
    }
}

fn diagnostic_acl_detail(decision: &AclDecision) -> Option<DiagnosticDetailV3> {
    let effect = match decision.effect {
        Action::Allow => AclEffectV1::Allow,
        Action::Deny => AclEffectV1::Deny,
    };
    let detail = match &decision.origin {
        AclDecisionOrigin::Rule {
            scope: RuleScope::LogicalModel,
            ..
        } => return None,
        AclDecisionOrigin::Rule { rule_id, scope } => {
            let scope = match scope {
                RuleScope::Provider => AclRuleScopeV1::Provider,
                RuleScope::Model => AclRuleScopeV1::Model,
                RuleScope::LogicalModel => unreachable!("handled above"),
            };
            AclDecisionDetailV1::rule(*rule_id, scope, effect)
        }
        AclDecisionOrigin::Default => AclDecisionDetailV1::default(effect),
    };
    if decision.is_allowed() {
        Some(DiagnosticDetailV3::AclAllowed(detail))
    } else {
        Some(DiagnosticDetailV3::AclDenied(detail))
    }
}

fn record_acl_decision(evidence: &RequestEvidenceHandle, decision: &AclDecision) {
    if let Some(detail) = diagnostic_acl_detail(decision) {
        record_diagnostic(
            evidence,
            cyder_domain::enums::ExecutionStage::Governance,
            detail,
        );
    }
}

fn record_source_selected(
    evidence: &RequestEvidenceHandle,
    downstream_protocol: DownstreamProtocol,
    selection: &SourceSelection,
) {
    let counts = selection.counts;
    record_diagnostic(
        evidence,
        cyder_domain::enums::ExecutionStage::Capability,
        DiagnosticDetailV3::SourceSelected(SourceSelectedDetailV1 {
            mode: diagnostic_mode(selection.mode),
            downstream_protocol,
            reason: diagnostic_reason(selection.reason),
            source_id: selection.source.id,
            total_count: counts.total_count,
            eligible_count: counts.eligible_count,
            protocol_match_count: counts.protocol_match_count,
        }),
    );

    let source_base_url = normalize_provider_base_url(&selection.source.base_url)
        .ok()
        .and_then(|base_url| normalize_url(&base_url));
    if source_base_url.is_none() {
        crate::warn_event!(
            "persistence.request_record_normalization_rejected",
            field_kind = "source_base",
            reason = "invalid_or_unsafe",
        );
    }
    if !evidence.record_source(SourceSnapshot {
        id: selection.source.id,
        profile_type: selection.source.profile_type,
        base_url: source_base_url,
        upstream_protocol: determine_upstream_protocol(&selection.source),
        selection_reason: selection.reason,
        provider_key: None,
    }) {
        crate::warn_event!(
            "persistence.request_record_fact_not_recorded",
            field_kind = "source",
            reason = "already_recorded_or_terminal",
        );
    }
}

fn record_source_failed(
    evidence: &RequestEvidenceHandle,
    downstream_protocol: DownstreamProtocol,
    error: &crate::service::source_selector::SourceSelectionError,
) {
    let Some(mode) = error.mode else {
        crate::warn_event!(
            "persistence.request_diagnostic_not_recorded",
            event_kind = "SOURCE_SELECTION_FAILED",
            reason = "invalid_source_selection_mode",
        );
        return;
    };
    let counts = error.counts;
    record_diagnostic(
        evidence,
        cyder_domain::enums::ExecutionStage::Capability,
        DiagnosticDetailV3::SourceSelectionFailed(SourceSelectionFailedDetailV1 {
            mode: diagnostic_mode(mode),
            downstream_protocol,
            failure: diagnostic_failure(error.failure),
            total_count: counts.total_count,
            eligible_count: counts.eligible_count,
            protocol_match_count: counts.protocol_match_count,
        }),
    );
}

#[cfg(test)]
fn build_execution_plan_from_catalog(
    catalog: &CacheModelsCatalog,
    requested_name: &str,
    downstream_protocol: DownstreamProtocol,
) -> Result<ExecutionPlan, ExecutionPlanBuildError> {
    let resolved = resolve_catalog_model(catalog, requested_name, true)?;
    ensure_model_kind(&resolved, ModelKind::Chat)?;
    finalize_execution_plan(catalog, resolved, downstream_protocol, true)
}

pub(crate) async fn build_execution_plan(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    evidence: &RequestEvidenceHandle,
    requested_name: &str,
    downstream_protocol: DownstreamProtocol,
    required_model_kind: ModelKind,
    allow_patch_suffix: bool,
) -> Result<ExecutionPlan, ExecutionPlanBuildError> {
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

    let (catalog, resolved) = match namespace {
        RequestedModelNamespace::Direct => {
            let catalog = app_state
                .catalog()
                .get_models_catalog()
                .await
                .map_err(catalog_error)?;
            let resolved =
                resolve_catalog_model(catalog.as_ref(), requested_name, allow_patch_suffix)?;
            record_resolved_target(evidence, &resolved);

            let acl_decision =
                evaluate_access_control(api_key, &resolved.provider, &resolved.model);
            record_acl_decision(evidence, &acl_decision);
            if !acl_decision.is_allowed() {
                let reason = acl_decision
                    .denial_reason(&api_key.name)
                    .expect("denied ACL decision must have a reason");
                return Err(ExecutionPlanBuildError::AccessDenied(format!(
                    "Access denied by api key access control: {reason}"
                )));
            }
            ensure_model_kind(&resolved, required_model_kind)?;
            (catalog, resolved)
        }
        RequestedModelNamespace::Logical => {
            let logical_model = app_state
                .catalog()
                .get_logical_model_by_name(requested_name)
                .await
                .map_err(catalog_error)?
                .ok_or_else(|| logical_unavailable(requested_name))?;
            let logical_snapshot = LogicalModelSnapshot::try_new(
                logical_model.id,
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
            ensure_logical_model_enabled(&logical_model)?;

            let acl_decision = evaluate_logical_access_control(api_key, logical_model.id);
            if !acl_decision.is_allowed() {
                let reason = acl_decision
                    .denial_reason(&api_key.name)
                    .expect("denied ACL decision must have a reason");
                return Err(ExecutionPlanBuildError::AccessDenied(format!(
                    "Access denied by api key access control: {reason}"
                )));
            }
            ensure_logical_model_kind(&logical_model, required_model_kind)?;

            let catalog = app_state
                .catalog()
                .get_models_catalog()
                .await
                .map_err(catalog_error)?;
            let resolved = resolve_logical_catalog_model(catalog.as_ref(), &logical_model)
                .inspect_err(|error| {
                    if matches!(error, ExecutionPlanBuildError::TargetInvariant(_)) {
                        crate::error_event!(
                            "proxy.logical_model_target_invariant_failed",
                            logical_model_id = logical_model.id,
                            logical_model_revision = logical_model.revision,
                            error = error.to_string(),
                        );
                    }
                })?;
            record_resolved_target(evidence, &resolved);
            (catalog, resolved)
        }
    };

    let selection = select_model_source(&resolved.provider, &resolved.model, downstream_protocol)
        .map_err(|error| {
        record_source_failed(evidence, downstream_protocol, &error);
        ExecutionPlanBuildError::ProviderConfiguration(format!(
            "source selection failed: {}",
            error.failure.as_key()
        ))
    })?;
    record_source_selected(evidence, downstream_protocol, &selection);
    Ok(execution_plan_from_selection(
        catalog.as_ref(),
        resolved,
        downstream_protocol,
        allow_patch_suffix,
        selection,
    ))
}

#[cfg(test)]
mod tests;
