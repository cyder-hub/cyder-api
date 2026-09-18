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
