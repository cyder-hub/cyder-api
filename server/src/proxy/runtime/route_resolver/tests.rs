use super::*;
use cyder_domain::{
    channel::{
        CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelApiId, ChannelApiIdentity, ChannelConfig,
        ChannelType, KnownApiRootConfig,
    },
    enums::{Action, ProviderApiKeyMode, RequestOperation},
    logical_model::LogicalPublicNameEntry,
};

fn catalog() -> CacheModelsCatalog {
    CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "openai".into(),
            name: "OpenAI".into(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            is_enabled: true,
        }],
        models: vec![CacheModel {
            id: 3,
            version_id: 30,
            provider_id: 1,
            model_name: "gpt-image".into(),
            real_model_name: Some("gpt-image-native".into()),
            capabilities: vec!["CONVERSATION".into(), "IMAGE_GENERATION".into()],
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
            is_enabled: true,
            is_direct_access_enabled: true,
        }],
        logical_models: Vec::new(),
        logical_public_names: Vec::new(),
        request_patch_variants: Vec::new(),
    }
}

fn api_key() -> CacheApiKey {
    CacheApiKey {
        id: 1,
        version_id: 1,
        credential_id: 1,
        revision: 0,
        api_key_hash: "hash".into(),
        key_prefix: "prefix".into(),
        key_last4: "last4".into(),
        name: "key".into(),
        description: None,
        default_action: Action::Allow,
        is_enabled: true,
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: Vec::new(),
    }
}

#[test]
fn namespace_classifier_is_strict() {
    assert_eq!(
        classify_requested_model_namespace("openai/gpt-image").unwrap(),
        RequestedModelNamespace::Direct
    );
    assert_eq!(
        classify_requested_model_namespace("public-image").unwrap(),
        RequestedModelNamespace::Logical
    );
    assert!(classify_requested_model_namespace(" public-image ").is_err());
}

#[test]
fn direct_resolution_freezes_capability_model_and_honors_direct_access() {
    let mut snapshot = catalog();
    let resolved = resolve_catalog_model(&snapshot, "openai/gpt-image", false).unwrap();
    assert!(ensure_model_capability(&resolved, RequestOperation::Conversation).is_ok());
    assert!(ensure_model_capability(&resolved, RequestOperation::ImageGeneration).is_ok());
    assert!(matches!(
        ensure_model_capability(&resolved, RequestOperation::Embedding),
        Err(ExecutionPlanBuildError::CapabilityMismatch(_))
    ));

    snapshot.models[0].is_direct_access_enabled = false;
    assert!(matches!(
        resolve_catalog_model(&snapshot, "openai/gpt-image", false),
        Err(ExecutionPlanBuildError::TargetNotFound(_))
    ));
}

#[test]
fn logical_resolution_uses_capability_policy_and_single_target() {
    let mut snapshot = catalog();
    snapshot.logical_models.push(CacheLogicalModel {
        id: 41,
        version_id: 410,
        name: "public-image".into(),
        target_model_id: 3,
        capability_policy: "ALLOW_ONLY".into(),
        declared_capabilities: vec!["CONVERSATION".into()],
        is_enabled: true,
        revision: 7,
    });
    snapshot.logical_public_names.push(LogicalPublicNameEntry {
        public_name: "public-image".into(),
        logical_model_id: 41,
        base_name: "public-image".into(),
        suffix: None,
        provenance: Vec::new(),
    });

    let (entry, logical) = resolve_logical_public_name(&snapshot, "public-image").unwrap();
    assert_eq!(logical.target_model_id, 3);
    let evaluation = evaluate_model_availability(ModelAvailabilityInput {
        catalog: &snapshot,
        public_name: entry,
        cell: AvailabilityCellKey::OPENAI_CONVERSATION,
        api_key: None,
        now_ms: 1_000,
    })
    .unwrap();
    assert!(evaluation.cell.plan_executable);
    assert_eq!(
        resolved_logical_catalog_model(&evaluation)
            .unwrap()
            .model
            .id,
        3
    );
}

#[test]
fn omitted_gemini_modalities_reserve_image_resources_for_image_capable_models() {
    let mut snapshot = catalog();
    snapshot.models[0]
        .capabilities
        .push("CONVERSATION_IMAGE_OUTPUT".into());
    let resolved = resolve_catalog_model(&snapshot, "openai/gpt-image", false).unwrap();
    let channel_api = ChannelApiIdentity {
        channel_type: ChannelType::Gemini,
        api_id: ChannelApiId::GenerateContent,
    };
    let (_, omitted_requires_images) = resolve_image_execution_requirements(
        &snapshot,
        &api_key(),
        &resolved,
        channel_api,
        RequestOperation::Conversation,
        Some(&serde_json::json!({})),
    )
    .unwrap();
    assert!(omitted_requires_images);

    let (_, explicit_text_requires_images) = resolve_image_execution_requirements(
        &snapshot,
        &api_key(),
        &resolved,
        channel_api,
        RequestOperation::Conversation,
        Some(&serde_json::json!({
            "generationConfig": {"responseModalities": ["TEXT"]}
        })),
    )
    .unwrap();
    assert!(!explicit_text_requires_images);
}
