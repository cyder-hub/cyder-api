use super::*;
use crate::domain::request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant};
use crate::schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType};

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
) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id,
        source_id: 2,
        model_id,
        suffix: Some(suffix.to_string()),
        enabled,
        expose_in_models: true,
        rules: vec![CatalogRequestPatchRule {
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
