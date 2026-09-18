use super::*;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType,
        KnownApiRootConfig,
    },
    enums::{BillingMode, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
};

fn catalog() -> CacheModelsCatalog {
    CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "openai".to_string(),
            name: "OpenAI".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://example.test/v1".to_string()),
                use_proxy: false,
            }),
            is_enabled: true,
        }],
        models: vec![CacheModel {
            id: 3,
            version_id: 30,
            provider_id: 1,
            model_name: "gpt-4o".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: BillingMode::Metered,
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        }],
        logical_models: vec![],
        logical_public_names: vec![],
        request_patch_variants: vec![],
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

fn suffix_variant(
    id: i64,
    model_id: Option<i64>,
    suffix: &str,
    enabled: bool,
) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id,
        version_id: id + 1_000,
        provider_id: 1,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id,
        suffix: Some(suffix.to_string()),
        enabled,
        expose_in_models: true,
        rules: vec![CatalogRequestPatchRule {
            variant_id: id,
            version_id: id + 1_000,
            ordinal: 1,
            placement: RequestPatchPlacement::Body,
            target: "/options/temperature".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some("0.2".to_string()),
            description: None,
            created_at: id,
            updated_at: id,
        }],
    }
}

fn logical_evaluation(
    catalog: &CacheModelsCatalog,
    public_name: &LogicalPublicNameEntry,
) -> ModelAvailabilityEvaluation {
    evaluate_model_availability(ModelAvailabilityInput {
        catalog,
        public_name,
        cell: AvailabilityCellKey::OPENAI_GENERATION,
        api_key: None,
        now_ms: 1_000,
    })
    .unwrap()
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
    for invalid in [" qwen3 ", "模型"] {
        assert!(matches!(
            classify_requested_model_namespace(invalid),
            Err(ExecutionPlanBuildError::InvalidModelFormat(_))
        ));
    }
    let maximum = format!("a{}z", "b".repeat(191));
    assert_eq!(maximum.len(), 193);
    assert!(classify_requested_model_namespace(&maximum).is_ok());
    assert!(classify_requested_model_namespace(&format!("{maximum}x")).is_err());
}

#[test]
fn exact_direct_name_wins_before_longest_enabled_patch_suffix() {
    let mut catalog = catalog();
    catalog.request_patch_variants = vec![
        suffix_variant(10, None, "fast", true),
        suffix_variant(11, None, "fast-long", true),
    ];
    catalog.models.push(CacheModel {
        id: 4,
        version_id: 40,
        provider_id: 1,
        model_name: "gpt-4o-fast".to_string(),
        real_model_name: None,
        model_kind: ModelKind::Chat,
        billing_mode: BillingMode::Metered,
        rate_card_binding: None,
        is_enabled: true,
        is_direct_access_enabled: true,
    });

    let exact = resolve_catalog_model(&catalog, "openai/gpt-4o-fast", true).unwrap();
    assert_eq!(exact.model.id, 4);
    assert!(exact.requested_patch_suffix.is_none());

    let suffixed = resolve_catalog_model(&catalog, "openai/gpt-4o-fast-long", true).unwrap();
    assert_eq!(suffixed.model.id, 3);
    assert_eq!(suffixed.base_requested_name, "openai/gpt-4o");
    assert_eq!(
        suffixed.requested_patch_suffix.as_deref(),
        Some("fast-long")
    );
}

#[test]
fn disabled_unknown_and_non_chat_suffixes_are_not_resolved() {
    let mut catalog = catalog();
    catalog.request_patch_variants = vec![suffix_variant(20, None, "fast", false)];
    assert!(resolve_catalog_model(&catalog, "openai/gpt-4o-fast", true).is_err());

    catalog.request_patch_variants = vec![suffix_variant(21, None, "fast", true)];
    catalog.models[0].model_kind = ModelKind::Embedding;
    assert!(resolve_catalog_model(&catalog, "openai/gpt-4o-fast", true).is_err());
    assert!(resolve_catalog_model(&catalog, "openai/gpt-4o-unknown", true).is_err());
}

#[test]
fn direct_provider_keys_with_hyphens_remain_exactly_addressable() {
    let mut catalog = catalog();
    catalog.providers[0].provider_key = "provider-with-hyphen".to_string();
    let resolved = resolve_catalog_model(&catalog, "provider-with-hyphen/gpt-4o", true).unwrap();
    assert_eq!(resolved.provider.provider_key, "provider-with-hyphen");
    assert!(resolved.requested_patch_suffix.is_none());
}

#[test]
fn direct_access_and_model_kind_are_enforced_before_channel_planning() {
    let mut catalog = catalog();
    let resolved = resolve_catalog_model(&catalog, "openai/gpt-4o", false).unwrap();
    assert!(ensure_model_kind(&resolved, ModelKind::Chat).is_ok());
    assert!(matches!(
        ensure_model_kind(&resolved, ModelKind::Embedding),
        Err(ExecutionPlanBuildError::ModelKindMismatch(_))
    ));

    catalog.models[0].is_direct_access_enabled = false;
    assert!(matches!(
        resolve_catalog_model(&catalog, "openai/gpt-4o", false),
        Err(ExecutionPlanBuildError::TargetNotFound(_))
    ));
}

#[test]
fn logical_registry_lookup_is_exact_and_freezes_one_channel_backed_target() {
    let mut catalog = catalog();
    catalog.logical_models = vec![logical_model(
        41,
        "public-chat",
        3,
        ModelKind::Chat,
        true,
        7,
    )];
    catalog.logical_public_names = vec![
        logical_public_name(41, "public-chat", None),
        logical_public_name(41, "public-chat", Some("fast")),
    ];
    catalog.request_patch_variants = vec![suffix_variant(9, None, "fast", true)];

    let (entry, owner) = resolve_logical_public_name(&catalog, "public-chat-fast").unwrap();
    assert_eq!(owner.id, 41);
    let evaluation = logical_evaluation(&catalog, entry);
    assert!(evaluation.cell.plan_executable);
    let target = evaluation.target.as_ref().unwrap();
    assert_eq!(target.provider.channel_type, ChannelType::Openai);
    assert!(!target.candidate_apis.is_empty());

    let resolved = resolved_logical_catalog_model(&evaluation).unwrap();
    assert_eq!(resolved.requested_name, "public-chat-fast");
    assert_eq!(resolved.base_requested_name, "public-chat");
    assert_eq!(resolved.requested_patch_suffix.as_deref(), Some("fast"));
    assert_eq!(resolved.logical_model.unwrap().version_id, 410);

    for missing in ["Public-chat", "public-chat-unknown"] {
        assert!(matches!(
            resolve_logical_public_name(&catalog, missing),
            Err(ExecutionPlanBuildError::TargetNotFound(_))
        ));
    }
}

#[test]
fn logical_availability_distinguishes_missing_disabled_and_kind_corrupt_targets() {
    use cyder_domain::logical_model::AvailabilityReasonCode;

    let mut missing = catalog();
    missing.logical_models = vec![logical_model(42, "missing", 999, ModelKind::Chat, true, 0)];
    missing.logical_public_names = vec![logical_public_name(42, "missing", None)];
    assert_eq!(
        logical_evaluation(&missing, &missing.logical_public_names[0])
            .cell
            .primary_blocker
            .unwrap()
            .reason_code,
        AvailabilityReasonCode::TargetModelMissing
    );

    let mut disabled = catalog();
    disabled.models[0].is_enabled = false;
    disabled.logical_models = vec![logical_model(43, "disabled", 3, ModelKind::Chat, true, 0)];
    disabled.logical_public_names = vec![logical_public_name(43, "disabled", None)];
    assert_eq!(
        logical_evaluation(&disabled, &disabled.logical_public_names[0])
            .cell
            .primary_blocker
            .unwrap()
            .reason_code,
        AvailabilityReasonCode::TargetModelDisabled
    );

    let mut corrupt = catalog();
    corrupt.models[0].model_kind = ModelKind::Embedding;
    corrupt.logical_models = vec![logical_model(44, "corrupt", 3, ModelKind::Chat, true, 0)];
    corrupt.logical_public_names = vec![logical_public_name(44, "corrupt", None)];
    assert_eq!(
        logical_evaluation(&corrupt, &corrupt.logical_public_names[0])
            .cell
            .primary_blocker
            .unwrap()
            .reason_code,
        AvailabilityReasonCode::TargetKindInvariant
    );
}
