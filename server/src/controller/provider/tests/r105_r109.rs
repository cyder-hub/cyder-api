use super::*;
use crate::service::{
    admin::{
        model::{CreateBillingProfileInput, CreateModelInput},
        provider::{BootstrapProviderCommand, ProviderAdminError, ProviderUpdateInput},
    },
    app_state::create_test_app_state,
};
use cyder_database::TestDatabase;
use cyder_domain::cost::accounting::AccountingMode;
use cyder_domain::{
    channel::{
        ApiRequestContractId, DeploymentRootConfig, GenerationApiPolicy, KnownApiRootConfig,
    },
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    model::{BillingScene, ModelCapability, ModelCapabilitySet},
    request_patch::{RequestPatchApplicability, RequestPatchRuleInput, RequestPatchVariantInput},
};

fn xai_config() -> ChannelConfig {
    ChannelConfig::Xai(KnownApiRootConfig {
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Xai),
        base_url_override: None,
        use_proxy: false,
    })
}

fn newapi_config(root: &str) -> ChannelConfig {
    ChannelConfig::NewApi(DeploymentRootConfig {
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::NewApi),
        base_url: root.to_owned(),
        use_proxy: false,
    })
}

#[tokio::test]
async fn r105_r109_manager_channel_definitions_and_invalid_roots_are_code_owned() {
    let response = list_channel_definitions().await.unwrap();
    let definitions = serde_json::to_value(response.data).unwrap();
    let items = definitions.as_array().unwrap();
    assert_eq!(items.len(), 16);
    let xai = items
        .iter()
        .find(|item| item["channel_type"] == "XAI")
        .unwrap();
    assert_eq!(xai["config_shape"], "KNOWN_API_ROOT");
    assert_eq!(xai["credential_form"], "API_KEY");
    assert!(
        xai["apis"]
            .as_array()
            .unwrap()
            .iter()
            .any(|api| api["request_contract"] == "XAI_IMAGES_GENERATIONS")
    );
    let newapi = items
        .iter()
        .find(|item| item["channel_type"] == "NEW_API")
        .unwrap();
    assert_eq!(newapi["config_shape"], "DEPLOYMENT_ROOT");
    assert_eq!(newapi["credential_form"], "API_KEY");
    assert!(
        newapi["apis"]
            .as_array()
            .unwrap()
            .iter()
            .any(|api| api["id"] == "generate_content")
    );
    let app_state = create_test_app_state(
        TestDatabase::new_sqlite_default("r10509-manager-invalid-root.sqlite").await,
    )
    .await;
    for root in [
        "",
        "https://example.invalid/v1",
        "https://example.invalid/v1beta",
    ] {
        let result = app_state
            .admin()
            .provider
            .create_provider(ProviderUpsertInput {
                name: "Invalid New API".into(),
                key: "invalid-newapi".into(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::NewApi,
                channel_config: newapi_config(root),
            })
            .await;
        assert!(
            matches!(result, Err(ProviderAdminError::InvalidInput(_))),
            "root={root}: {result:?}"
        );
    }
}

#[tokio::test]
async fn r105_r109_manager_switch_preserves_models_credentials_patches_and_stale_conflict() {
    let app_state = create_test_app_state(
        TestDatabase::new_sqlite_default("r10509-manager-switch.sqlite").await,
    )
    .await;
    let provider_id = app_state.database().id_generator().generate_id();
    let created = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: format!("r10509-manager-{provider_id}"),
            name: "xAI switch".into(),
            channel_type: ChannelType::Xai,
            channel_config: xai_config(),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "test-secret".into(),
            credential_description: None,
        })
        .await
        .unwrap();
    let model = app_state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id,
            public_name: "conversation-model".into(),
            upstream_model_name: "grok-synthetic".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![CreateBillingProfileInput {
                scene: BillingScene::Conversation,
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: None,
            }],
        })
        .await
        .unwrap();
    let patch = app_state
        .admin()
        .request_patch
        .create_variant(
            provider_id,
            None,
            RequestPatchVariantInput {
                provider_id,
                request_contract: ApiRequestContractId::ChatCompletions,
                model_id: None,
                suffix: None,
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "x-r10509-manager".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!("applied"))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    let preview = app_state
        .admin()
        .provider
        .preview_channel_switch(
            provider_id,
            newapi_config("https://newapi.example/deployment"),
        )
        .await
        .unwrap();
    assert_eq!(preview.current_channel_type, ChannelType::Xai);
    assert_eq!(preview.target_channel_type, ChannelType::NewApi);
    assert!(preview.models.iter().any(|item| item.model_id == model.id));
    assert!(
        preview
            .patches
            .iter()
            .any(|item| item.variant_id == patch.variant.id)
    );
    assert_eq!(
        preview.proposed_config.explicit_base_url(),
        Some("https://newapi.example/deployment")
    );
    let updated = app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: created.provider.revision,
                name: created.provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::NewApi,
                channel_config: preview.proposed_config,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    let stale = app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: created.provider.revision,
                name: "stale".into(),
                is_enabled: false,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Xai,
                channel_config: xai_config(),
                balance_query_config: None,
            },
        )
        .await;
    assert!(matches!(
        stale,
        Err(ProviderAdminError::RevisionConflict { .. })
    ));
    let detail = app_state
        .admin()
        .provider
        .get_provider_detail(
            provider_id,
            &app_state.admin().model,
            &app_state.admin().fx_rate,
        )
        .await
        .unwrap();
    assert_eq!(detail.provider.channel_type, ChannelType::NewApi);
    assert!(
        detail
            .models
            .iter()
            .any(|entry| entry.detail.model.id == model.id)
    );
    assert!(
        detail
            .provider_credentials
            .iter()
            .any(|entry| entry.id == created.created_credential.id)
    );
    assert!(
        detail
            .request_patch_variants
            .iter()
            .any(|entry| entry.variant.id == patch.variant.id)
    );
    let newapi_only_patch = app_state
        .admin()
        .request_patch
        .create_variant(
            provider_id,
            None,
            RequestPatchVariantInput {
                provider_id,
                request_contract: ApiRequestContractId::GeminiGenerateContent,
                model_id: None,
                suffix: None,
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "x-r10509-newapi-only".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!("applied"))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    let back = app_state
        .admin()
        .provider
        .preview_channel_switch(provider_id, xai_config())
        .await
        .unwrap();
    assert_eq!(back.target_channel_type, ChannelType::Xai);
    assert!(back.patches.iter().any(|item| {
        item.variant_id == newapi_only_patch.variant.id
            && item.current_applicability == RequestPatchApplicability::Applicable
            && item.applicability == RequestPatchApplicability::UnsupportedRequestContract
    }));
    app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: updated.revision,
                name: updated.name.clone(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Xai,
                channel_config: back.proposed_config,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    let final_detail = app_state
        .admin()
        .provider
        .get_provider(provider_id)
        .await
        .unwrap();
    assert_eq!(final_detail.provider.channel_type, ChannelType::Xai);
    let final_detail = app_state
        .admin()
        .provider
        .get_provider_detail(
            provider_id,
            &app_state.admin().model,
            &app_state.admin().fx_rate,
        )
        .await
        .unwrap();
    assert!(
        final_detail
            .request_patch_variants
            .iter()
            .any(|entry| entry.variant.id == newapi_only_patch.variant.id)
    );
}
