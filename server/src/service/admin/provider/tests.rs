use std::sync::Arc;

use super::*;
use crate::{
    config::SecretEncryptionConfig,
    service::{
        admin::mutation::AdminMutationRunner, catalog::CatalogService,
        secret_encryption::SecretEncryptionService,
    },
};
use cyder_database::{TestDatabase, request_patch::RequestPatchVariantRepository};
use cyder_domain::{
    channel::{
        ApiRequestContractId, ChannelConfig, ChannelType, CompatibleApiRootConfig,
        KnownApiRootConfig, VertexChannelConfig,
    },
    enums::{BillingMode, ModelKind, RequestPatchOperation, RequestPatchPlacement},
    request_patch::{RequestPatchApplicability, RequestPatchRuleInput, RequestPatchVariantInput},
};

async fn service(name: &str) -> (TestDatabase, ProviderAdminService) {
    let database = TestDatabase::new_sqlite_default(name).await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let secret_config: SecretEncryptionConfig = serde_yaml::from_str(
        "downstream_mode: one_time\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    )
    .expect("test Secret encryption config should parse");
    let service = ProviderAdminService::new(
        Arc::new(AdminMutationRunner::new(catalog)),
        Arc::new(SecretEncryptionService::from_config(&secret_config)),
    );
    (database, service)
}

fn openai_config() -> ChannelConfig {
    ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
            cyder_domain::channel::ChannelType::Openai,
        ),
        base_url_override: Some("https://provider.example/v1".to_string()),
        use_proxy: false,
    })
}

fn provider_input() -> ProviderUpsertInput {
    ProviderUpsertInput {
        name: "Provider".to_string(),
        key: "provider".to_string(),
        is_enabled: true,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        channel_config: openai_config(),
    }
}

#[test]
fn provider_secret_masks_always_hide_at_least_one_character() {
    for secret in ["a", "ab", "abc", "abcdef", "密钥甲乙丙"] {
        let (prefix, suffix) = secret_mask_parts(secret);
        assert!(prefix.chars().count() + suffix.chars().count() < secret.chars().count());
    }
}

#[tokio::test]
async fn create_rejects_mismatched_required_channel_configuration() {
    let (_database, service) = service("provider-admin-create-contract.sqlite").await;
    let mut input = provider_input();
    input.channel_type = ChannelType::Anthropic;
    let error = service.create_provider(input).await.unwrap_err();
    assert!(matches!(error, ProviderAdminError::InvalidInput(_)));

    let created = service.create_provider(provider_input()).await.unwrap();
    assert_eq!(created.channel_type, ChannelType::Openai);
    assert_eq!(created.revision, 0);
}

#[tokio::test]
async fn every_channel_create_and_update_persists_the_instance_policy() {
    use cyder_domain::channel::{ChannelApiId, GenerationApiPolicy};
    let (database, service) = service("provider-all-channel-policy.sqlite").await;
    for (index, channel) in ChannelType::ALL.iter().copied().enumerate() {
        let known = || KnownApiRootConfig::for_channel(channel);
        let compatible = || CompatibleApiRootConfig {
            base_url: "https://provider.example/v1".into(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(channel),
        };
        let config = match channel {
            ChannelType::Openai => ChannelConfig::Openai(known()),
            ChannelType::Anthropic => ChannelConfig::Anthropic(known()),
            ChannelType::Gemini => ChannelConfig::Gemini(known()),
            ChannelType::Deepseek => ChannelConfig::Deepseek(known()),
            ChannelType::Clinepass => ChannelConfig::Clinepass(known()),
            ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(compatible()),
            ChannelType::ResponsesCompatible => ChannelConfig::ResponsesCompatible(compatible()),
            ChannelType::AnthropicCompatible => ChannelConfig::AnthropicCompatible(compatible()),
            ChannelType::GeminiCompatible => ChannelConfig::GeminiCompatible(compatible()),
            ChannelType::VertexAi => ChannelConfig::VertexAi(VertexChannelConfig {
                project: "project".into(),
                location: "global".into(),
                use_proxy: false,
                generation_api_policy: GenerationApiPolicy::initial(channel),
            }),
        };
        let created = service
            .create_provider(ProviderUpsertInput {
                key: format!("policy-{index}"),
                name: channel.as_str().into(),
                channel_type: channel,
                channel_config: config.clone(),
                ..provider_input()
            })
            .await
            .unwrap();
        let mut updated_config = config;
        if matches!(channel, ChannelType::Openai | ChannelType::Deepseek) {
            updated_config
                .set_generation_api_policy(
                    GenerationApiPolicy::try_new(
                        channel,
                        ChannelApiId::Responses,
                        [ChannelApiId::ChatCompletions],
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        let updated = service
            .update_provider(
                created.id,
                ProviderUpdateInput {
                    expected_revision: created.revision,
                    name: format!("{} updated", created.name),
                    is_enabled: true,
                    credential_selection_mode: created.credential_selection_mode.clone(),
                    channel_type: channel,
                    channel_config: updated_config.clone(),
                    balance_query_config: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.channel_config, updated_config);
        let stored =
            cyder_database::provider::ProviderVersionedRepository::get(&database, created.id)
                .await
                .unwrap();
        assert_eq!(stored.current.channel_config, updated_config);
        assert_ne!(stored.current.id, created.current_version_id);
    }
}

#[tokio::test]
async fn channel_switch_preview_and_commit_preserve_model_credential_and_patch_bytes() {
    let (database, service) = service("provider-admin-channel-switch.sqlite").await;
    let provider = service.create_provider(provider_input()).await.unwrap();
    let credential = service
        .create_provider_credential(
            provider.id,
            CreateProviderCredentialInput {
                api_key: "secret-value".to_string(),
                description: Some("kept".to_string()),
            },
        )
        .await
        .unwrap();
    let model = cyder_database::model::ModelRepository::create(
        &database,
        provider.id,
        "chat-model",
        Some("upstream-chat"),
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let patch = RequestPatchVariantRepository::create(
        &database,
        &RequestPatchVariantInput {
            provider_id: provider.id,
            request_contract: ApiRequestContractId::Responses,
            model_id: Some(model.id),
            suffix: Some("careful".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(serde_json::json!(0.25))),
                description: Some("original bytes stay owned by this contract".to_string()),
            }],
        },
    )
    .await
    .unwrap();

    let preview = service
        .preview_channel_switch(
            provider.id,
            ChannelConfig::VertexAi(VertexChannelConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::VertexAi,
                ),
                project: "project-a".to_string(),
                location: "global".to_string(),
                use_proxy: true,
            }),
        )
        .await
        .unwrap();
    assert_eq!(preview.incompatible_credential_ids, vec![credential.id]);
    assert!(preview.models.iter().any(|item| item.model_id == model.id));
    assert_eq!(
        preview.patches[0].applicability,
        RequestPatchApplicability::UnsupportedRequestContract
    );

    let updated = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::VertexAi,
                channel_config: preview.proposed_config,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.channel_type, ChannelType::VertexAi);
    assert_eq!(updated.revision, 1);
    assert!(
        cyder_database::model::ModelRepository::get_by_id(&database, model.id)
            .await
            .is_ok()
    );
    assert_eq!(
        service
            .get_provider_credential(provider.id, credential.id)
            .await
            .unwrap()
            .credential_form,
        credential.credential_form
    );
    let stored_patch = RequestPatchVariantRepository::get(&database, patch.variant.id)
        .await
        .unwrap();
    assert_eq!(
        stored_patch.variant.current_version_id,
        patch.variant.current_version_id
    );
    assert_eq!(stored_patch.variant.is_enabled, patch.variant.is_enabled);
    assert_eq!(stored_patch.rules, patch.rules);
}

#[tokio::test]
async fn provider_update_has_revision_fence_and_compatible_root_is_required() {
    let (_database, service) = service("provider-admin-cas.sqlite").await;
    let provider = service.create_provider(provider_input()).await.unwrap();
    let invalid = ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
        generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
            cyder_domain::channel::ChannelType::OpenaiCompatible,
        ),
        base_url: "".to_string(),
        use_proxy: false,
    });
    let error = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::OpenaiCompatible,
                channel_config: invalid,
                balance_query_config: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderAdminError::InvalidInput(_)));

    let updated = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: "Provider 2".to_string(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Random,
                channel_type: ChannelType::Openai,
                channel_config: openai_config(),
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.revision, 1);

    let stale = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: "stale".to_string(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                channel_config: openai_config(),
                balance_query_config: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(stale, ProviderAdminError::RevisionConflict { .. }));
}

#[tokio::test]
async fn policy_preview_preserves_disabled_patch_and_exposes_conflicts_before_save() {
    use cyder_domain::channel::{ChannelApiId, GenerationApiPolicy};
    let (database, service) = service("provider-policy-preview.sqlite").await;
    let provider = service.create_provider(provider_input()).await.unwrap();
    let model = cyder_database::model::ModelRepository::create(
        &database,
        provider.id,
        "chat",
        Some("upstream"),
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let patch = RequestPatchVariantRepository::create(
        &database,
        &RequestPatchVariantInput {
            provider_id: provider.id,
            request_contract: ApiRequestContractId::Responses,
            model_id: Some(model.id),
            suffix: Some("kept".into()),
            enabled: true,
            expose_in_models: true,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Header,
                target: "x-kept".into(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(serde_json::json!("original"))),
                description: None,
            }],
        },
    )
    .await
    .unwrap();
    let original = serde_json::to_value(&patch).unwrap();
    let mut disabled = openai_config();
    disabled
        .set_generation_api_policy(
            GenerationApiPolicy::try_new(
                ChannelType::Openai,
                ChannelApiId::ChatCompletions,
                [ChannelApiId::Responses],
            )
            .unwrap(),
        )
        .unwrap();
    let preview = service
        .preview_channel_switch(provider.id, disabled.clone())
        .await
        .unwrap();
    assert!(!preview.patches[0].api_enabled);
    assert!(preview.patches[0].current_api_enabled);
    assert!(preview.patches[0].directory_visibility_may_change);
    assert!(preview.models[0].executable);
    let disabled_provider = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: provider.revision,
                name: provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: provider.credential_selection_mode.clone(),
                channel_type: ChannelType::Openai,
                channel_config: disabled,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    let conflict = service
        .preview_channel_switch(
            provider.id,
            ChannelConfig::ResponsesCompatible(CompatibleApiRootConfig {
                base_url: "https://provider.example/v1".into(),
                use_proxy: false,
                generation_api_policy: GenerationApiPolicy::initial(
                    ChannelType::ResponsesCompatible,
                ),
            }),
        )
        .await
        .unwrap();
    assert!(!conflict.generation_policy_switch.issues.is_empty());
    assert!(!conflict.models[0].executable);
    let rejected = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: disabled_provider.revision,
                name: provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: provider.credential_selection_mode.clone(),
                channel_type: ChannelType::ResponsesCompatible,
                channel_config: conflict.proposed_config,
                balance_query_config: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(rejected, ProviderAdminError::InvalidInput(_)));
    let restored = service
        .preview_channel_switch(provider.id, openai_config())
        .await
        .unwrap();
    assert!(restored.patches[0].api_enabled);
    let restored_provider = service
        .update_provider(
            provider.id,
            ProviderUpdateInput {
                expected_revision: disabled_provider.revision,
                name: provider.name.clone(),
                is_enabled: true,
                credential_selection_mode: provider.credential_selection_mode.clone(),
                channel_type: ChannelType::Openai,
                channel_config: restored.proposed_config,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    assert!(
        restored_provider
            .channel_config
            .generation_api_policy()
            .is_enabled(ChannelType::Openai, ChannelApiId::Responses,)
    );
    assert_eq!(
        serde_json::to_value(
            RequestPatchVariantRepository::list_by_provider(&database, provider.id)
                .await
                .unwrap()[0]
                .clone()
        )
        .unwrap(),
        original
    );
}

#[test]
fn policy_errors_identify_default_or_disabled_fields() {
    for (default, disabled, field) in [
        ("embeddings", vec![], "default_api"),
        ("responses", vec!["responses"], "default_api"),
        ("responses", vec!["embeddings"], "disabled_apis"),
    ] {
        let config: ChannelConfig = serde_json::from_value(serde_json::json!({"channel_type":"OPENAI","config":{
            "base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":default,"disabled_apis":disabled}
        }})).unwrap();
        let error = validate_provider_input(ChannelType::Openai, &config).unwrap_err();
        assert!(
            matches!(error,ProviderAdminError::InvalidInput(Some(message)) if message.contains(&format!("generation_api_policy.{field}")))
        );
    }
}
