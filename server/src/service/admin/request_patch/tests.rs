use super::*;

#[test]
fn request_patch_event_names_keep_provider_and_model_scopes_distinct() {
    assert_ne!(
        request_patch_event_name(RequestPatchAdminOwner::provider(1), "create"),
        request_patch_event_name(RequestPatchAdminOwner::model(1, 2), "create")
    );
}

#[tokio::test]
async fn direct_patch_commands_create_noop_replace_reject_empty_base_and_keep_version_on_delete() {
    use cyder_database::{
        TestDatabase,
        provider::{NewProvider, ProviderRepository},
    };
    use cyder_domain::{
        channel::{ApiRequestContractId, ChannelConfig, KnownApiRootConfig},
        enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
        request_patch::RequestPatchRuleInput,
    };
    let db = TestDatabase::new_sqlite_default("native-direct-patch-commands.sqlite").await;
    ProviderRepository::create(
        &db.runtime(),
        &NewProvider {
            id: 1,
            provider_key: "patch-native".into(),
            name: "Patch native".into(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::for_channel(
                ChannelType::Openai,
            )),
        },
    )
    .await
    .unwrap();
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let service = RequestPatchAdminService::new(Arc::new(AdminMutationRunner::new(catalog)));
    let input = RequestPatchVariantInput {
        provider_id: 1,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(0.5))),
            description: None,
        }],
    };
    let created = service
        .create_variant(1, None, input.clone())
        .await
        .unwrap();
    let id = created.variant.id;
    let version = created.variant.current_version_id;
    assert!(id > 0 && version > 0);
    assert_eq!(created.rules[0].ordinal, 1);
    let noop = service
        .replace_variant(1, None, id, input.clone())
        .await
        .unwrap();
    assert_eq!(noop.variant.current_version_id, version);
    assert_eq!(noop.variant.revision, created.variant.revision);
    for enabled in [true, false] {
        let mut empty = input.clone();
        empty.enabled = enabled;
        empty.rules.clear();
        assert!(service.replace_variant(1, None, id, empty).await.is_err());
    }
    let unchanged = RequestPatchVariantRepository::get(&db.runtime(), id)
        .await
        .unwrap();
    assert_eq!(unchanged.variant.current_version_id, version);
    let mut replacement = input;
    replacement.rules[0].value_json = Some(Some(serde_json::json!(0.6)));
    let replaced = service
        .replace_variant(1, None, id, replacement)
        .await
        .unwrap();
    assert_ne!(replaced.variant.current_version_id, version);
    assert_eq!(replaced.variant.revision, created.variant.revision + 1);
    let deleted = service.delete_variant(1, None, id).await.unwrap();
    assert!(deleted.variant.deleted_at.is_some());
    assert_eq!(
        deleted.variant.current_version_id,
        replaced.variant.current_version_id
    );
    db.runtime().close_and_drain().await;
}

#[test]
fn projected_registry_mismatch_records_failed_execution_without_a_preview_conflict() {
    let error=RequestPatchAdminError::Mutation(RequestPatchMutationError::PublicName(
        cyder_database::logical_public_name::LogicalPublicNameRepositoryError::ProjectedStateMismatch));
    assert!(matches!(
        record::failure(&error),
        ResultFailure::Failed(FailureReason::ExecutionFailed)
    ));
}
