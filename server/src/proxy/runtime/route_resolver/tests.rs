use super::*;
use cyder_domain::enums::{ProviderApiKeyMode, UpstreamProfileType};
use cyder_domain::request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant};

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
        let detail =
            diagnostic_acl_detail(&decision).expect("direct ACL must remain Diagnostic V3");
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

    assert!(
        diagnostic_acl_detail(&AclDecision {
            effect: Action::Allow,
            origin: AclDecisionOrigin::Rule {
                rule_id: 99,
                scope: RuleScope::LogicalModel,
            },
        })
        .is_none()
    );
}

fn catalog() -> CacheModelsCatalog {
    CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "openai".to_string(),
            name: "OpenAI".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            is_enabled: true,
            upstream_sources: vec![CacheUpstreamSource {
                id: 2,
                version_id: 20,
                profile_type: UpstreamProfileType::Openai,
                reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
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
            version_id: 30,
            provider_id: 1,
            model_name: "gpt-4o".to_string(),
            real_model_name: None,
            model_kind: cyder_domain::enums::ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: vec![],
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        }],
        logical_models: vec![],
        logical_public_names: vec![],
        request_patch_variants: Vec::new(),
    }
}

fn logical_model(
    id: i64,
    name: &str,
    target_model_id: i64,
    model_kind: ModelKind,
    is_enabled: bool,
    revision: i64,
) -> CacheLogicalModel {
    CacheLogicalModel {
        id,
        version_id: id.saturating_mul(10),
        name: name.to_string(),
        model_kind,
        target_model_id,
        is_enabled,
        revision,
    }
}

fn logical_public_name(
    logical_model_id: i64,
    base_name: &str,
    suffix: Option<&str>,
) -> LogicalPublicNameEntry {
    LogicalPublicNameEntry {
        public_name: suffix.map_or_else(
            || base_name.to_string(),
            |suffix| format!("{base_name}-{suffix}"),
        ),
        logical_model_id,
        base_name: base_name.to_string(),
        suffix: suffix.map(str::to_string),
        provenance: Vec::new(),
    }
}

fn api_key(default_action: Action, is_enabled: bool) -> CacheApiKey {
    CacheApiKey {
        id: 90,
        version_id: 900,
        credential_id: 901,
        revision: 0,
        api_key_hash: "not-read".to_string(),
        key_prefix: "prefix".to_string(),
        key_last4: "last4".to_string(),
        name: "operator-key".to_string(),
        description: None,
        default_action,
        is_enabled,
        expires_at: None,
        rate_limit_rpm: Some(1),
        max_concurrent_requests: Some(1),
        quota_daily_requests: Some(1),
        quota_daily_tokens: Some(1),
        quota_monthly_tokens: Some(1),
        acl_rules: Vec::new(),
    }
}

fn shared_logical_evaluation(
    catalog: &CacheModelsCatalog,
    public_name: &LogicalPublicNameEntry,
) -> crate::service::model_availability::ModelAvailabilityEvaluation {
    crate::service::model_availability::evaluate_model_availability(
        crate::service::model_availability::ModelAvailabilityInput {
            catalog,
            public_name,
            cell: cyder_domain::logical_model::AvailabilityCellKey::OPENAI_GENERATION,
            api_key: None,
            now_ms: 1_000,
        },
    )
    .unwrap()
}

fn shared_logical_plan(
    catalog: &CacheModelsCatalog,
    public_name: &LogicalPublicNameEntry,
) -> ExecutionPlan {
    let evaluation = shared_logical_evaluation(catalog, public_name);
    let resolved = resolved_logical_catalog_model(&evaluation).unwrap();
    let selection = evaluation
        .target
        .as_ref()
        .and_then(|target| target.source_selection.clone())
        .unwrap();
    execution_plan_from_selection(
        catalog,
        resolved,
        DownstreamProtocol::Openai,
        true,
        selection,
        evaluation.request_patch,
    )
}

#[test]
fn namespace_classifier_is_slash_strict_and_logical_names_are_canonical() {
    assert_eq!(
        classify_requested_model_namespace("openai/gpt-4o").unwrap(),
        RequestedModelNamespace::Direct
    );
    assert_eq!(
        classify_requested_model_namespace("Qwen3").unwrap(),
        RequestedModelNamespace::Logical
    );
    assert!(matches!(
        classify_requested_model_namespace(" qwen3 "),
        Err(ExecutionPlanBuildError::InvalidModelFormat(_))
    ));
    assert!(matches!(
        classify_requested_model_namespace("模型"),
        Err(ExecutionPlanBuildError::InvalidModelFormat(_))
    ));
    assert_eq!(
        classify_requested_model_namespace("Qwen3").unwrap(),
        classify_requested_model_namespace("qwen3").unwrap()
    );
    assert_ne!("Qwen3", "qwen3");

    let maximum = format!("a{}z", "b".repeat(191));
    assert_eq!(maximum.len(), 193);
    assert_eq!(
        classify_requested_model_namespace(&maximum).unwrap(),
        RequestedModelNamespace::Logical
    );
    assert!(matches!(
        classify_requested_model_namespace(&format!("{maximum}x")),
        Err(ExecutionPlanBuildError::InvalidModelFormat(_))
    ));
}

#[test]
fn r53_logical_suffix_registry_lookup_is_binary_exact_case_sensitive_and_never_falls_back() {
    let mut catalog = catalog();
    catalog.logical_models.push(logical_model(
        41,
        "public-chat",
        3,
        ModelKind::Chat,
        true,
        7,
    ));
    catalog.logical_public_names = vec![
        logical_public_name(41, "public-chat", None),
        logical_public_name(41, "public-chat", Some("fast")),
    ];

    let (base, base_owner) = resolve_logical_public_name(&catalog, "public-chat").unwrap();
    assert_eq!(base.suffix, None);
    assert_eq!(base_owner.id, 41);
    let (derived, derived_owner) =
        resolve_logical_public_name(&catalog, "public-chat-fast").unwrap();
    assert_eq!(derived.suffix.as_deref(), Some("fast"));
    assert_eq!(derived_owner.id, 41);

    for miss in [
        "Public-chat",
        "public-chat-unknown",
        "public-chat-fast-extra",
    ] {
        assert!(matches!(
            resolve_logical_public_name(&catalog, miss),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));
    }
    assert_eq!(
        classify_requested_model_namespace("public-chat/fast").unwrap(),
        RequestedModelNamespace::Direct,
        "slash names remain wholly owned by the direct namespace"
    );
}

#[test]
fn r53_logical_suffix_execution_plan_freezes_full_and_base_identity_selected_source_and_trace() {
    let mut catalog = catalog();
    let logical = logical_model(41, "public-chat", 3, ModelKind::Chat, true, 7);
    let public_name = logical_public_name(41, "public-chat", Some("fast"));
    catalog.logical_models.push(logical.clone());
    catalog.logical_public_names = vec![
        logical_public_name(41, "public-chat", None),
        public_name.clone(),
    ];
    catalog.request_patch_variants = vec![suffix_variant(9, None, "fast", true)];

    let plan = shared_logical_plan(&catalog, &public_name);
    assert_eq!(plan.requested_name, "public-chat-fast");
    assert_eq!(plan.base_requested_name, "public-chat");
    assert_eq!(plan.resolved_patch_suffix.as_deref(), Some("fast"));
    assert_eq!(
        plan.public_model_identity.as_deref(),
        Some("public-chat-fast")
    );
    assert_eq!(plan.logical_model.as_ref().map(|item| item.id), Some(41));
    assert_eq!(
        plan.logical_model.as_ref().map(|item| item.name.as_str()),
        Some("public-chat")
    );
    assert_eq!(plan.target.provider.id, 1);
    assert_eq!(plan.target.model.id, 3);
    assert_eq!(plan.target.upstream_source.id, 2);
    assert_eq!(plan.target.requested_patch_suffix.as_deref(), Some("fast"));
    let trace = plan
        .request_patch_trace
        .as_ref()
        .expect("generation plan must freeze the selected Source evaluator result");
    assert_eq!(trace.source_id, 2);
    assert_eq!(trace.model_id, Some(3));
    assert_eq!(trace.suffix.as_deref(), Some("fast"));
    assert!(trace.executable);
    assert_eq!(trace.applied_rules.len(), 1);

    catalog.logical_models[0].name = "renamed-after-plan".to_string();
    catalog.providers[0].upstream_sources.clear();
    catalog.request_patch_variants.clear();
    assert_eq!(plan.requested_name, "public-chat-fast");
    assert_eq!(plan.base_requested_name, "public-chat");
    assert_eq!(plan.target.upstream_source.id, 2);
    assert_eq!(
        plan.request_patch_trace
            .as_ref()
            .map(|trace| trace.applied_rules.len()),
        Some(1)
    );
}

#[test]
fn r54_logical_plan_is_built_from_one_shared_availability_evaluation() {
    let mut catalog = catalog();
    let logical = logical_model(41, "public-chat", 3, ModelKind::Chat, true, 7);
    let public_name = logical_public_name(41, "public-chat", Some("fast"));
    catalog.logical_models.push(logical.clone());
    catalog.logical_public_names = vec![
        logical_public_name(41, "public-chat", None),
        public_name.clone(),
    ];
    catalog.request_patch_variants = vec![suffix_variant(9, None, "fast", true)];

    let plan = shared_logical_plan(&catalog, &public_name);
    let shared = crate::service::model_availability::evaluate_model_availability(
        crate::service::model_availability::ModelAvailabilityInput {
            catalog: &catalog,
            public_name: &public_name,
            cell: cyder_domain::logical_model::AvailabilityCellKey::OPENAI_GENERATION,
            api_key: None,
            now_ms: 1_000,
        },
    )
    .unwrap();

    assert_eq!(
        shared.logical_model.id,
        plan.logical_model.as_ref().unwrap().id
    );
    assert_eq!(shared.public_name.public_name, plan.requested_name);
    assert_eq!(
        shared.target.as_ref().map(|target| target.provider.id),
        Some(plan.target.provider.id)
    );
    assert_eq!(
        shared.target.as_ref().map(|target| target.model.id),
        Some(plan.target.model.id)
    );
    assert_eq!(
        shared
            .target
            .as_ref()
            .and_then(|target| target.source_selection.as_ref())
            .map(|selection| selection.source.id),
        Some(plan.target.upstream_source.id)
    );
    assert_eq!(
        shared.cell.plan_executable,
        plan.request_patch_trace.as_ref().unwrap().executable
    );
    assert_eq!(
        shared
            .request_patch
            .as_ref()
            .map(|plan| plan.effective_rules.len()),
        plan.request_patch_trace
            .as_ref()
            .map(|trace| trace.applied_rules.len())
    );
}

#[test]
fn suffix_utility_rejection_preserves_logical_state_and_authorization_precedence() {
    let mut catalog = catalog();
    catalog.logical_models.push(logical_model(
        41,
        "public-chat",
        3,
        ModelKind::Chat,
        false,
        7,
    ));
    let public_name = logical_public_name(41, "public-chat", Some("fast"));
    catalog.logical_public_names.push(public_name.clone());

    let evaluate = |catalog: &CacheModelsCatalog, api_key: &CacheApiKey| {
        crate::service::model_availability::evaluate_model_availability(
            crate::service::model_availability::ModelAvailabilityInput {
                catalog,
                public_name: &public_name,
                cell: cyder_domain::logical_model::AvailabilityCellKey::GEMINI_COUNT_TOKENS,
                api_key: Some(api_key),
                now_ms: 1_000,
            },
        )
        .unwrap()
    };

    let allowed_key = api_key(Action::Allow, true);
    assert!(matches!(
        ensure_logical_operation_available(
            &evaluate(&catalog, &allowed_key),
            "public-chat-fast",
            ModelKind::Chat,
        ),
        Err(ExecutionPlanBuildError::TargetNotFound(_))
    ));

    catalog.logical_models[0].is_enabled = true;
    let disabled_key = api_key(Action::Allow, false);
    let disabled_error = ensure_logical_operation_available(
        &evaluate(&catalog, &disabled_key),
        "public-chat-fast",
        ModelKind::Chat,
    )
    .unwrap_err();
    assert!(matches!(
        disabled_error,
        ExecutionPlanBuildError::AccessDenied(_)
    ));
    assert!(disabled_error.to_string().contains("not active"));

    let denied_key = api_key(Action::Deny, true);
    let denied_error = ensure_logical_operation_available(
        &evaluate(&catalog, &denied_key),
        "public-chat-fast",
        ModelKind::Chat,
    )
    .unwrap_err();
    assert!(matches!(
        denied_error,
        ExecutionPlanBuildError::AccessDenied(_)
    ));
    assert!(denied_error.to_string().contains("access control"));

    assert!(matches!(
        ensure_logical_operation_available(
            &evaluate(&catalog, &allowed_key),
            "public-chat-fast",
            ModelKind::Chat,
        ),
        Err(ExecutionPlanBuildError::ModelKindMismatch(_))
    ));
}

#[test]
fn r53_logical_suffix_selected_source_evaluator_failures_are_frozen_without_fallback() {
    let build = |variants: Vec<CatalogRequestPatchVariant>| {
        let mut catalog = catalog();
        let logical = logical_model(41, "public-chat", 3, ModelKind::Chat, true, 7);
        let public_name = logical_public_name(41, "public-chat", Some("fast"));
        catalog.logical_models.push(logical.clone());
        catalog.logical_public_names = vec![public_name.clone()];
        catalog.request_patch_variants = variants;
        shared_logical_plan(&catalog, &public_name)
    };

    let mut other_source = suffix_variant(30, None, "fast", true);
    other_source.source_id = 99;
    let missing = build(vec![other_source]);
    let missing_trace = missing.request_patch_trace.as_ref().unwrap();
    assert_eq!(missing_trace.source_id, 2);
    assert!(!missing_trace.executable);
    assert!(!missing_trace.has_conflicts);
    assert!(
        missing_trace
            .failure_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no effective"))
    );
    assert!(missing_trace.execution_error("openai", "gpt-4o").is_some());

    let masked = build(vec![
        suffix_variant(31, None, "fast", true),
        suffix_variant(32, Some(3), "fast", false),
    ]);
    let masked_trace = masked.request_patch_trace.as_ref().unwrap();
    assert!(!masked_trace.executable);
    assert!(!masked_trace.has_conflicts);
    assert!(
        masked_trace
            .failure_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("masks"))
    );
    assert!(masked_trace.execution_error("openai", "gpt-4o").is_some());

    let mut source = suffix_variant(33, None, "fast", true);
    source.rules[0].target = "/options".to_string();
    let mut model = suffix_variant(34, Some(3), "fast", true);
    model.rules[0].target = "/options/temperature".to_string();
    let conflicted = build(vec![source, model]);
    let conflicted_trace = conflicted.request_patch_trace.as_ref().unwrap();
    assert!(!conflicted_trace.executable);
    assert!(conflicted_trace.has_conflicts);
    assert_eq!(conflicted_trace.conflicts.len(), 1);
    assert!(
        conflicted_trace
            .execution_error("openai", "gpt-4o")
            .is_some()
    );
}

#[test]
fn logical_resolution_freezes_public_identity_and_one_physical_target() {
    let mut catalog = catalog();
    let logical = logical_model(41, "public-chat", 3, ModelKind::Chat, true, 7);
    catalog.logical_models.push(logical.clone());
    let public_name = logical_public_name(41, "public-chat", None);
    catalog.logical_public_names.push(public_name.clone());

    let plan = shared_logical_plan(&catalog, &public_name);

    assert_eq!(plan.resolution_namespace, RequestedModelNamespace::Logical);
    assert_eq!(plan.requested_name, "public-chat");
    assert_eq!(plan.base_requested_name, "public-chat");
    assert!(plan.resolved_patch_suffix.is_none());
    assert_eq!(plan.public_model_identity.as_deref(), Some("public-chat"));
    assert_eq!(
        plan.logical_model,
        Some(LogicalExecutionIdentity {
            id: 41,
            version_id: 410,
            name: "public-chat".to_string(),
            revision: 7,
        })
    );
    assert_eq!(plan.target.model.id, 3);
    assert_eq!(plan.target.provider.id, 1);

    let mut newly_published = logical;
    newly_published.name = "renamed-chat".to_string();
    newly_published.is_enabled = false;
    newly_published.revision = 8;
    assert_eq!(plan.requested_name, "public-chat");
    assert_eq!(plan.public_model_identity.as_deref(), Some("public-chat"));
    assert_eq!(plan.target.model.id, 3);
    assert!(!newly_published.is_enabled);
}

#[test]
fn direct_access_flag_blocks_base_and_suffix_but_not_logical_target_resolution() {
    let mut catalog = catalog();
    catalog.models[0].is_direct_access_enabled = false;
    catalog.request_patch_variants = vec![suffix_variant(9, None, "fast", true)];
    let logical = logical_model(41, "public-chat", 3, ModelKind::Chat, true, 7);
    catalog.logical_models.push(logical.clone());
    let public_name = logical_public_name(41, "public-chat", None);
    catalog.logical_public_names.push(public_name.clone());

    for requested_name in ["openai/gpt-4o", "openai/gpt-4o-fast"] {
        assert!(matches!(
            resolve_catalog_model(&catalog, requested_name, true),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));
    }

    let plan = shared_logical_plan(&catalog, &public_name);
    assert_eq!(plan.resolution_namespace, RequestedModelNamespace::Logical);
    assert_eq!(plan.requested_name, "public-chat");
    assert_eq!(plan.target.model.id, 3);
    assert!(!plan.target.model.is_direct_access_enabled);
}

#[test]
fn logical_kind_availability_and_target_invariants_fail_in_distinct_steps() {
    use cyder_domain::logical_model::AvailabilityReasonCode;

    let mut wrong_kind = catalog();
    wrong_kind.models[0].model_kind = ModelKind::Embedding;
    wrong_kind.logical_models = vec![logical_model(41, "embed", 3, ModelKind::Embedding, true, 0)];
    wrong_kind.logical_public_names = vec![logical_public_name(41, "embed", None)];
    let evaluation = shared_logical_evaluation(&wrong_kind, &wrong_kind.logical_public_names[0]);
    assert_eq!(
        evaluation.cell.primary_blocker.unwrap().reason_code,
        AvailabilityReasonCode::OperationModelKindMismatch
    );

    let mut missing_target = catalog();
    let missing = logical_model(42, "missing", 999, ModelKind::Chat, true, 0);
    missing_target.logical_models = vec![missing];
    missing_target.logical_public_names = vec![logical_public_name(42, "missing", None)];
    let evaluation =
        shared_logical_evaluation(&missing_target, &missing_target.logical_public_names[0]);
    assert_eq!(
        evaluation.cell.primary_blocker.unwrap().reason_code,
        AvailabilityReasonCode::TargetModelMissing
    );

    let mut kind_corrupt = catalog();
    kind_corrupt.models[0].model_kind = ModelKind::Embedding;
    let logical = logical_model(43, "corrupt", 3, ModelKind::Chat, true, 0);
    kind_corrupt.logical_models = vec![logical];
    kind_corrupt.logical_public_names = vec![logical_public_name(43, "corrupt", None)];
    let evaluation =
        shared_logical_evaluation(&kind_corrupt, &kind_corrupt.logical_public_names[0]);
    assert_eq!(
        evaluation.cell.primary_blocker.unwrap().reason_code,
        AvailabilityReasonCode::TargetKindInvariant
    );

    let mut disabled = catalog();
    disabled.models[0].is_enabled = false;
    let logical = logical_model(44, "disabled-target", 3, ModelKind::Chat, true, 0);
    disabled.logical_models = vec![logical];
    disabled.logical_public_names = vec![logical_public_name(44, "disabled-target", None)];
    let evaluation = shared_logical_evaluation(&disabled, &disabled.logical_public_names[0]);
    assert_eq!(
        evaluation.cell.primary_blocker.unwrap().reason_code,
        AvailabilityReasonCode::TargetModelDisabled
    );
}

fn suffix_variant(
    id: i64,
    model_id: Option<i64>,
    suffix: &str,
    enabled: bool,
) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id,
        version_id: id + 1_000,
        source_id: 2,
        model_id,
        suffix: Some(suffix.to_string()),
        enabled,
        expose_in_models: true,
        rules: vec![CatalogRequestPatchRule {
            variant_id: id,
            version_id: id + 1_000,
            ordinal: 1,
            placement: cyder_domain::enums::RequestPatchPlacement::Body,
            target: "/options/temperature".to_string(),
            operation: cyder_domain::enums::RequestPatchOperation::Set,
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
        version_id: 40,
        provider_id: 1,
        model_name: "gpt-4o-fast".to_string(),
        real_model_name: None,
        model_kind: cyder_domain::enums::ModelKind::Chat,
        billing_mode: cyder_domain::enums::BillingMode::Metered,
        source_selection_mode: "INHERIT_ALL".to_string(),
        source_bindings: vec![],
        rate_card_binding: None,
        is_enabled: true,
        is_direct_access_enabled: true,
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
fn utility_execution_plan_drops_request_patch_trace() {
    let mut catalog = catalog();
    catalog.models[0].model_kind = ModelKind::Embedding;
    catalog.request_patch_variants = vec![suffix_variant(30, None, "fast", true)];

    let resolved = resolve_catalog_model(&catalog, "openai/gpt-4o", false)
        .expect("exact utility model should resolve");
    let plan = finalize_execution_plan(&catalog, resolved, DownstreamProtocol::Openai, false)
        .expect("utility execution plan should resolve");

    assert!(plan.request_patch_trace.is_none());
    assert!(plan.resolved_patch_suffix.is_none());
    assert_eq!(plan.resolution_namespace, RequestedModelNamespace::Direct);
    assert!(plan.logical_model.is_none());
    assert!(plan.public_model_identity.is_none());
}
