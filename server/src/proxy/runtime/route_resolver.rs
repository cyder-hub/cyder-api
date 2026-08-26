use std::{fmt, sync::Arc};

use crate::{
    proxy::auth::evaluate_access_control,
    schema::enum_def::{Action, DownstreamProtocol, ModelKind, RuleScope, UpstreamProtocol},
    service::{
        app_state::AppState,
        cache::types::{
            CacheApiKey, CacheModel, CacheModelsCatalog, CacheProvider, CacheRequestPatchVariant,
            CacheUpstreamSource,
        },
        provider_http::normalize_provider_base_url,
        request_evidence::{
            AclDecisionDetailV1, AclEffectV1, AclRuleScopeV1, DiagnosticDetailV3, ModelSnapshot,
            ProviderSnapshot, RequestEvidenceHandle, SourceSelectedDetailV1,
            SourceSelectionFailedDetailV1, SourceSelectionFailureV1, SourceSelectionModeV1,
            SourceSelectionReasonV1, SourceSnapshot, normalize_url,
        },
        source_selector::{
            SourceSelection, SourceSelectionFailure, SourceSelectionMode,
            select_source as select_model_source,
        },
    },
    utils::acl::{AclDecision, AclDecisionOrigin},
};
use cyder_tools::log::error;

pub use crate::service::source_selector::SourceSelectionReason;

use super::super::{
    requested_model::{enabled_patch_suffixes, parse_patch_suffix},
    util::determine_upstream_protocol,
};

#[derive(Debug, Clone)]
pub struct ExecutionTarget {
    pub provider: Arc<CacheProvider>,
    pub model: Arc<CacheModel>,
    pub upstream_source: Arc<CacheUpstreamSource>,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: UpstreamProtocol,
    pub selection_reason: SourceSelectionReason,
    pub requested_patch_suffix: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExecutionPlan {
    pub requested_name: String,
    pub base_requested_name: String,
    pub resolved_patch_suffix: Option<String>,
    pub target: ExecutionTarget,
    pub(crate) request_patch_variants: Arc<Vec<CacheRequestPatchVariant>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExecutionPlanBuildError {
    InvalidModelFormat(String),
    TargetNotFound(String),
    AccessDenied(String),
    ModelKindMismatch(String),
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
    stage: crate::schema::enum_def::ExecutionStage,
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

fn diagnostic_acl_detail(decision: &AclDecision) -> DiagnosticDetailV3 {
    let effect = match decision.effect {
        Action::Allow => AclEffectV1::Allow,
        Action::Deny => AclEffectV1::Deny,
    };
    let detail = match &decision.origin {
        AclDecisionOrigin::Rule { rule_id, scope } => AclDecisionDetailV1::rule(
            *rule_id,
            match scope {
                RuleScope::Provider => AclRuleScopeV1::Provider,
                RuleScope::Model => AclRuleScopeV1::Model,
            },
            effect,
        ),
        AclDecisionOrigin::Default => AclDecisionDetailV1::default(effect),
    };
    if decision.is_allowed() {
        DiagnosticDetailV3::AclAllowed(detail)
    } else {
        DiagnosticDetailV3::AclDenied(detail)
    }
}

fn record_acl_decision(evidence: &RequestEvidenceHandle, decision: &AclDecision) {
    record_diagnostic(
        evidence,
        crate::schema::enum_def::ExecutionStage::Governance,
        diagnostic_acl_detail(decision),
    );
}

fn record_source_selected(
    evidence: &RequestEvidenceHandle,
    downstream_protocol: DownstreamProtocol,
    selection: &SourceSelection,
) {
    let counts = selection.counts;
    record_diagnostic(
        evidence,
        crate::schema::enum_def::ExecutionStage::Capability,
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
        crate::schema::enum_def::ExecutionStage::Capability,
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
    let catalog = app_state
        .catalog
        .get_models_catalog()
        .await
        .map_err(|err| {
            error!(
                "Error loading models catalog while resolving '{}': {:?}",
                requested_name, err
            );
            ExecutionPlanBuildError::CatalogUnavailable(format!(
                "Internal server error while loading model catalog for '{}'.",
                requested_name
            ))
        })?;
    let resolved = resolve_catalog_model(catalog.as_ref(), requested_name, allow_patch_suffix)?;
    record_resolved_target(evidence, &resolved);

    let acl_decision = evaluate_access_control(api_key, &resolved.provider, &resolved.model);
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
mod tests {
    use super::*;
    use crate::schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType};
    use crate::service::cache::types::{CacheRequestPatchRule, CacheRequestPatchVariant};

    #[test]
    fn acl_diagnostic_mapping_covers_rule_default_allow_deny_and_both_scopes() {
        let cases = [
            (
                AclDecision {
                    effect: Action::Allow,
                    origin: AclDecisionOrigin::Rule {
                        rule_id: 11,
                        scope: RuleScope::Model,
                    },
                },
                "ACL_ALLOWED",
                "RULE",
                Some(11),
                Some("MODEL"),
            ),
            (
                AclDecision {
                    effect: Action::Deny,
                    origin: AclDecisionOrigin::Rule {
                        rule_id: 12,
                        scope: RuleScope::Provider,
                    },
                },
                "ACL_DENIED",
                "RULE",
                Some(12),
                Some("PROVIDER"),
            ),
            (
                AclDecision {
                    effect: Action::Allow,
                    origin: AclDecisionOrigin::Default,
                },
                "ACL_ALLOWED",
                "DEFAULT",
                None,
                None,
            ),
            (
                AclDecision {
                    effect: Action::Deny,
                    origin: AclDecisionOrigin::Default,
                },
                "ACL_DENIED",
                "DEFAULT",
                None,
                None,
            ),
        ];

        for (decision, expected_kind, expected_origin, expected_rule_id, expected_scope) in cases {
            let detail = diagnostic_acl_detail(&decision);
            assert_eq!(detail.kind().as_str(), expected_kind);
            let detail = match detail {
                DiagnosticDetailV3::AclAllowed(detail) | DiagnosticDetailV3::AclDenied(detail) => {
                    detail
                }
                _ => unreachable!("ACL decision must map to an ACL detail"),
            };
            assert_eq!(detail.origin.as_str(), expected_origin);
            assert_eq!(detail.rule_id, expected_rule_id);
            assert_eq!(
                detail.rule_scope.map(AclRuleScopeV1::as_str),
                expected_scope
            );
        }
    }

    fn catalog() -> CacheModelsCatalog {
        CacheModelsCatalog {
            providers: vec![CacheProvider {
                id: 1,
                provider_key: "openai".to_string(),
                name: "OpenAI".to_string(),
                provider_api_key_mode: ProviderApiKeyMode::Queue,
                is_enabled: true,
                upstream_sources: vec![CacheUpstreamSource {
                    id: 2,
                    profile_type: UpstreamProfileType::Openai,
                    reported_cost_profile: crate::schema::enum_def::ReportedCostProfile::None,
                    base_url: "https://example.test".to_string(),
                    use_proxy: false,
                    chat_completions_enabled: Some(true),
                    chat_completions_path_override: None,
                    embeddings_enabled: Some(true),
                    embeddings_path_override: None,
                    rerank_enabled: Some(false),
                    rerank_path_override: None,
                    is_enabled: true,
                    is_default: true,
                }],
            }],
            models: vec![CacheModel {
                id: 3,
                provider_id: 1,
                model_name: "gpt-4o".to_string(),
                real_model_name: None,
                model_kind: crate::schema::enum_def::ModelKind::Chat,
                billing_mode: crate::schema::enum_def::BillingMode::Metered,
                source_selection_mode: "INHERIT_ALL".to_string(),
                source_bindings: vec![],
                rate_card_binding: None,
                is_enabled: true,
            }],
            request_patch_variants: Vec::new(),
        }
    }

    fn suffix_variant(
        id: i64,
        model_id: Option<i64>,
        suffix: &str,
        enabled: bool,
    ) -> CacheRequestPatchVariant {
        CacheRequestPatchVariant {
            id,
            source_id: 2,
            model_id,
            suffix: Some(suffix.to_string()),
            enabled,
            expose_in_models: true,
            rules: vec![CacheRequestPatchRule {
                id: id + 100,
                variant_id: id,
                placement: crate::schema::enum_def::RequestPatchPlacement::Body,
                target: "/options/temperature".to_string(),
                operation: crate::schema::enum_def::RequestPatchOperation::Set,
                value_json: Some("0.2".to_string()),
                description: None,
                created_at: id,
                updated_at: id,
            }],
        }
    }

    #[test]
    fn exact_model_name_wins_before_suffix_fallback() {
        let mut catalog = catalog();
        catalog.models.push(CacheModel {
            id: 4,
            provider_id: 1,
            model_name: "gpt-4o-fast".to_string(),
            real_model_name: None,
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            billing_mode: crate::schema::enum_def::BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: vec![],
            rate_card_binding: None,
            is_enabled: true,
        });
        assert_eq!(
            build_execution_plan_from_catalog(
                &catalog,
                "openai/gpt-4o-fast",
                DownstreamProtocol::Openai,
            )
            .unwrap()
            .target
            .model
            .id,
            4
        );
    }

    #[test]
    fn suffix_resolution_uses_longest_enabled_token_after_exact_lookup() {
        let mut catalog = catalog();
        catalog.request_patch_variants = vec![
            suffix_variant(10, None, "fast", true),
            suffix_variant(11, None, "fast-long", true),
        ];
        let plan = build_execution_plan_from_catalog(
            &catalog,
            "openai/gpt-4o-fast-long",
            DownstreamProtocol::Openai,
        )
        .expect("known longest suffix should resolve");
        assert_eq!(plan.target.model.id, 3);
        assert_eq!(plan.resolved_patch_suffix.as_deref(), Some("fast-long"));
    }

    #[test]
    fn disabled_and_unknown_suffixes_fail_while_masked_suffix_is_deferred_to_execution() {
        let mut disabled = catalog();
        disabled.request_patch_variants = vec![suffix_variant(20, None, "disabled", false)];
        assert!(matches!(
            build_execution_plan_from_catalog(
                &disabled,
                "openai/gpt-4o-disabled",
                DownstreamProtocol::Openai,
            ),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));
        assert!(matches!(
            build_execution_plan_from_catalog(
                &catalog(),
                "openai/gpt-4o-unknown",
                DownstreamProtocol::Openai,
            ),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));

        let mut masked = catalog();
        masked.request_patch_variants = vec![
            suffix_variant(21, None, "fast", true),
            suffix_variant(22, Some(3), "fast", false),
        ];
        let masked_plan = build_execution_plan_from_catalog(
            &masked,
            "openai/gpt-4o-fast",
            DownstreamProtocol::Openai,
        )
        .expect("masked suffix validation must be deferred until after API key ACL");
        assert_eq!(masked_plan.resolved_patch_suffix.as_deref(), Some("fast"));
    }

    #[test]
    fn direct_provider_keys_with_hyphens_remain_exactly_addressable() {
        let mut catalog = catalog();
        catalog.providers[0].provider_key = "provider-with-hyphen".to_string();
        let plan = build_execution_plan_from_catalog(
            &catalog,
            "provider-with-hyphen/gpt-4o",
            DownstreamProtocol::Openai,
        )
        .expect("hyphenated provider key should resolve");
        assert_eq!(plan.target.provider.provider_key, "provider-with-hyphen");
        assert!(plan.resolved_patch_suffix.is_none());
    }

    #[test]
    fn model_kind_is_checked_before_source_selection_and_suffixes_are_chat_only() {
        let mut catalog = catalog();
        catalog.models[0].model_kind = ModelKind::Embedding;
        catalog.request_patch_variants = vec![suffix_variant(30, None, "fast", true)];
        catalog.providers[0].upstream_sources[0].is_enabled = false;

        let exact = resolve_catalog_model(&catalog, "openai/gpt-4o", false)
            .expect("the exact embedding model should resolve without a suffix");
        assert!(ensure_model_kind(&exact, ModelKind::Embedding).is_ok());
        assert!(matches!(
            ensure_model_kind(&exact, ModelKind::Chat),
            Err(ExecutionPlanBuildError::ModelKindMismatch(_))
        ));
        assert!(matches!(
            resolve_catalog_model(&catalog, "openai/gpt-4o-fast", false),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));
        assert!(matches!(
            resolve_catalog_model(&catalog, "openai/gpt-4o-fast", true),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));
        assert!(matches!(
            finalize_execution_plan(&catalog, exact, DownstreamProtocol::Openai, false),
            Err(ExecutionPlanBuildError::ProviderConfiguration(_))
        ));
    }

    #[test]
    fn utility_execution_plan_drops_request_patch_variants() {
        let mut catalog = catalog();
        catalog.models[0].model_kind = ModelKind::Embedding;
        catalog.request_patch_variants = vec![suffix_variant(30, None, "fast", true)];

        let resolved = resolve_catalog_model(&catalog, "openai/gpt-4o", false)
            .expect("exact utility model should resolve");
        let plan = finalize_execution_plan(&catalog, resolved, DownstreamProtocol::Openai, false)
            .expect("utility execution plan should resolve");

        assert!(plan.request_patch_variants.is_empty());
        assert!(plan.resolved_patch_suffix.is_none());
    }
}
