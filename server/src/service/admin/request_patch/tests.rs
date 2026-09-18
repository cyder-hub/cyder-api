use std::sync::Arc;

use super::*;
use crate::service::{admin::mutation::AdminMutationRunner, catalog::CatalogService};
use cyder_database::{
    TestDatabase,
    provider::{NewProvider, ProviderRepository, ProviderVersionedRepository},
};
use cyder_domain::{
    channel::{
        ApiRequestContractId, ChannelConfig, ChannelType, KnownApiRootConfig, VertexChannelConfig,
    },
    enums::{
        BillingMode, ModelKind, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
    },
    provider::ProviderVersionDraft,
    request_patch::{RequestPatchApplicability, RequestPatchRuleInput},
};

async fn fixture(name: &str) -> (TestDatabase, RequestPatchAdminService, i64, i64) {
    let database = TestDatabase::new_sqlite_default(name).await;
    let provider_id = 9_201;
    ProviderRepository::create(
        &database,
        &NewProvider {
            id: provider_id,
            provider_key: "patch-provider".to_string(),
            name: "Patch Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
    let model = cyder_database::model::ModelRepository::create(
        &database,
        provider_id,
        "patch-model",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let service = RequestPatchAdminService::new(Arc::new(AdminMutationRunner::new(catalog)));
    (database, service, provider_id, model.id)
}

fn input(provider_id: i64, model_id: Option<i64>) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id,
        request_contract: ApiRequestContractId::Responses,
        model_id,
        suffix: Some("careful".to_string()),
        enabled: true,
        expose_in_models: true,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(0.125))),
            description: Some("keep exactly".to_string()),
        }],
    }
}

#[tokio::test]
async fn manager_patch_view_preserves_rules_and_reports_current_applicability() {
    let (database, service, provider_id, model_id) =
        fixture("request-patch-admin-applicability.sqlite").await;
    let created = service
        .create_variant(
            provider_id,
            Some(model_id),
            input(provider_id, Some(model_id)),
        )
        .await
        .unwrap();
    assert!(created.variant.is_enabled);
    assert_eq!(
        created.variant.applicability,
        RequestPatchApplicability::Applicable
    );
    assert_eq!(created.rules[0].value_json.as_deref(), Some("0.125"));

    ProviderVersionedRepository::update_provider(
        &database,
        provider_id,
        0,
        database.id_generator().generate_id(),
        2,
        ProviderVersionDraft {
            name: "Patch Provider".to_string(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::VertexAi,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::VertexAi(VertexChannelConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::VertexAi,
                ),
                project: "project-a".to_string(),
                location: "global".to_string(),
                use_proxy: false,
            }),
        },
        None,
    )
    .await
    .unwrap();
    let listed = service
        .list_model_variants(provider_id, model_id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].variant.is_enabled);
    assert_eq!(
        listed[0].variant.applicability,
        RequestPatchApplicability::UnsupportedRequestContract
    );
    assert_eq!(listed[0].rules, created.rules);
}

#[tokio::test]
async fn manager_patch_route_ownership_and_generation_contract_are_fail_closed() {
    let (_database, service, provider_id, model_id) =
        fixture("request-patch-admin-owner.sqlite").await;
    let wrong_owner = service
        .create_variant(provider_id, None, input(provider_id, Some(model_id)))
        .await
        .unwrap_err();
    assert!(matches!(
        wrong_owner,
        RequestPatchAdminError::InvalidInput(_)
    ));

    let mut utility = input(provider_id, None);
    utility.request_contract = ApiRequestContractId::OpenaiEmbeddings;
    let error = service
        .create_variant(provider_id, None, utility)
        .await
        .unwrap_err();
    assert!(matches!(error, RequestPatchAdminError::InvalidInput(_)));
}

#[tokio::test]
async fn public_name_preview_apply_uses_provider_model_identity_without_source() {
    let (_database, service, provider_id, model_id) =
        fixture("request-patch-admin-public-name.sqlite").await;
    let input = input(provider_id, Some(model_id));
    let preview = service
        .preview_create_public_names(provider_id, Some(model_id), input.clone())
        .await
        .unwrap();
    let variant_id = preview.impact.root().id;
    let created = service
        .apply_create(
            provider_id,
            Some(model_id),
            variant_id,
            input,
            preview.impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(created.variant.id, variant_id);
    assert_eq!(created.variant.provider_id, provider_id);
    assert_eq!(created.variant.model_id, Some(model_id));
}
