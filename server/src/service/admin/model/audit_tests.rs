use super::*;
use crate::service::{
    admin::provider::ProviderUpsertInput,
    app_state::{AppState, create_test_app_state},
};
use cyder_database::{
    TestDatabase, startup::StartupDatabaseConnection, user_auth::AuthRequestContext,
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelType, GenerationApiPolicy, KnownApiRootConfig},
    user::{UserOperation, UserRole, Username},
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::json;

pub(crate) fn actor(permission: UserOperation) -> VerifiedOperationActor {
    VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,

            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        permission,
    )
    .unwrap()
}

pub(crate) async fn current_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    database
}

pub(crate) async fn fixture(name: &str) -> (Arc<AppState>, String, i64) {
    let database = current_database(name).await;
    let url = database.database_url().to_owned();
    let state = create_test_app_state(database).await;
    let provider = state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            key: "model-audit-owner".into(),
            name: "private-name".into(),
            is_enabled: true,
            credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
                base_url_override: None,
                use_proxy: false,
            }),
        })
        .await
        .unwrap();
    (state, url, provider.id)
}

fn install_log_fault(url: &str) {
    cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap().batch_execute("CREATE TRIGGER model_detached_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").unwrap();
}
fn assert_no_logs(url: &str) {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = Text)]
        value: String,
    }
    let rows = cyder_database::test_support::SqliteFixtureConnection::connect(url)
        .unwrap()
        .load::<Count>("SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit")
        .unwrap();
    assert_eq!(rows[0].value, "0");
}

#[tokio::test]
async fn model_grants_atomic_versions_and_billing_publish_independently_of_logging() {
    let (state, url, provider) = fixture("model-detached.sqlite").await;
    install_log_fault(&url);
    let service = state.admin().model.clone();
    let permitted = actor(UserOperation::ModelManagement);
    let wrong = actor(UserOperation::ProviderManagement);
    let input = CreateModelInput {
        provider_id: provider,
        public_name: "SavedModel".into(),
        upstream_model_name: "synthetic-upstream".into(),
        is_enabled: true,
        direct_access_enabled: true,
        capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        default_image_tool_model_id: None,
        billing_profiles: vec![],
    };
    let draft = CapabilityModelDraft {
        public_name: "SavedModel".into(),
        upstream_model_name: "synthetic-upstream".into(),
        is_enabled: false,
        direct_access_enabled: true,
        capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        default_image_tool_model_id: None,
    };
    assert!(matches!(
        service.create_model_audited(&wrong, input.clone()).await,
        Err(ModelAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .update_model_audited(
                &wrong,
                -1,
                UpdateModelInput {
                    expected_revision: -1,
                    draft: draft.clone()
                }
            )
            .await,
        Err(ModelAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .update_billing_profile_audited(
                &wrong,
                -1,
                BillingScene::Conversation,
                UpdateBillingProfileInput {
                    expected_revision: -1,
                    draft: ModelAccountingProfileDraft::default()
                }
            )
            .await,
        Err(ModelAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service.delete_model_audited(&wrong, -1, -1).await,
        Err(ModelAdminError::PermissionDenied)
    ));
    let batch: batch::BatchRequest = serde_json::from_value(json!({"kind":"MODEL_STATE","targets":[{"model_id":-1,"expected_revision":-1}],"patch":{"is_enabled":false}})).unwrap();
    assert!(matches!(
        service.apply_batch_audited(&wrong, batch).await,
        Err(ModelCommandError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .import_models_audited(
                &permitted,
                -1,
                import_models::ImportModelsRequest {
                    expected_provider_revision: -1,
                    upstream_ids: vec![]
                }
            )
            .await,
        Err(ModelCommandError::PermissionDenied)
    ));
    assert!(service.list_models().await.unwrap().is_empty());
    let created = service
        .create_model_audited(&permitted, input)
        .await
        .unwrap();
    assert_eq!(created.billing_profiles.len(), 1);
    assert_eq!(
        created.billing_profiles[0].accounting_mode,
        AccountingMode::CostOnly
    );
    let failure = "CREATE TRIGGER single_model_version_fault BEFORE INSERT ON model_version BEGIN SELECT RAISE(ABORT, 'synthetic version failure'); END;";
    cyder_database::test_support::SqliteFixtureConnection::connect(&url)
        .unwrap()
        .batch_execute(failure)
        .unwrap();
    let update = UpdateModelInput {
        expected_revision: 0,
        draft,
    };
    assert!(matches!(
        service
            .update_model_audited(&permitted, created.id, update.clone())
            .await,
        Err(ModelAdminError::Persistence(_))
    ));
    let original = service.get_model_detail(created.id).await.unwrap().model;
    assert_eq!(original.version_id, created.version_id);
    assert_eq!(original.revision, 0);
    assert!(original.is_enabled);
    assert!(
        state
            .catalog()
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .iter()
            .find(|m| m.id == created.id)
            .unwrap()
            .is_enabled
    );
    cyder_database::test_support::SqliteFixtureConnection::connect(&url)
        .unwrap()
        .batch_execute("DROP TRIGGER single_model_version_fault;")
        .unwrap();
    let changed = service
        .update_model_audited(&permitted, created.id, update.clone())
        .await
        .unwrap();
    assert_eq!(changed.revision, 1);
    assert!(!changed.is_enabled);
    assert_ne!(changed.version_id, created.version_id);
    assert!(matches!(
        service
            .update_model_audited(&permitted, created.id, update)
            .await,
        Err(ModelAdminError::Contract(
            CapabilityContractError::RevisionConflict
        ))
    ));
    let billing = UpdateBillingProfileInput {
        expected_revision: 0,
        draft: ModelAccountingProfileDraft {
            accounting_mode: AccountingMode::ValuationOnly,
            rate_card_id: None,
        },
    };
    let saved = service
        .update_billing_profile_audited(&permitted, created.id, BillingScene::Conversation, billing)
        .await
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.accounting_mode, AccountingMode::ValuationOnly);
    let noop = service
        .update_billing_profile_audited(
            &permitted,
            created.id,
            BillingScene::Conversation,
            UpdateBillingProfileInput {
                expected_revision: 1,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::ValuationOnly,
                    rate_card_id: None,
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(noop.revision, saved.revision);
    assert_eq!(noop.version_id, saved.version_id);
    service
        .delete_model_audited(&permitted, created.id, 1)
        .await
        .unwrap();
    assert!(
        state
            .catalog()
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .is_empty()
    );
    let deleted = CatalogV2Repository::get_model(state.database(), created.id)
        .await
        .unwrap();
    assert_eq!(deleted.root.revision, 2);
    assert!(deleted.root.deleted_at.is_some());
    assert_eq!(deleted.current.id, changed.version_id);
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(created.id))
            .await
            .unwrap()[0]
            .current
            .id,
        saved.version_id
    );
    assert_no_logs(&url);
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_import_finishes_owned_item_without_logging_or_starting_the_next() {
    let (state, url, provider) = fixture("import-audit-cancel.sqlite").await;
    install_log_fault(&url);
    let service = state.admin().model.clone();
    let gate = service
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let caller = tokio::spawn(async move {
        service
            .import_models_audited(
                &actor(UserOperation::ProviderManagement),
                provider,
                import_models::ImportModelsRequest {
                    expected_provider_revision: 0,
                    upstream_ids: vec!["first".into(), "must-not-start".into()],
                },
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Ok(catalog) = state.catalog().get_models_catalog().await {
                if catalog.models.len() == 1 {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_no_logs(&url);
    let names = CatalogV2Repository::current_model_directory_names(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].public_name, "first");
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_batch_keeps_the_real_child_commit_and_leaves_unstarted_model_unchanged() {
    let (state, url, provider) = fixture("batch-audit-cancel.sqlite").await;
    let imported = state
        .admin()
        .model
        .import_models(
            provider,
            import_models::ImportModelsRequest {
                expected_provider_revision: 0,
                upstream_ids: vec!["first".into(), "second".into()],
            },
        )
        .await
        .unwrap();
    let ids: Vec<_> = imported
        .results
        .iter()
        .map(|result| result.model_id.unwrap())
        .collect();
    install_log_fault(&url);
    let request = serde_json::from_value(json!({"kind":"MODEL_STATE","targets":[{"model_id":ids[0],"expected_revision":0},{"model_id":ids[1],"expected_revision":0}],"patch":{"is_enabled":false}})).unwrap();
    let service = state.admin().model.clone();
    let gate = service
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let caller = tokio::spawn(async move {
        service
            .apply_batch_audited(&actor(UserOperation::ModelManagement), request)
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Ok(catalog) = state.catalog().get_models_catalog().await {
                if catalog
                    .models
                    .iter()
                    .any(|m| m.id == ids[0] && !m.is_enabled)
                {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_no_logs(&url);
    let first = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    assert_eq!(first.root.revision, 1);
    assert!(!first.current.is_enabled);
    let second = CatalogV2Repository::get_model(state.database(), ids[1])
        .await
        .unwrap();
    assert_eq!(second.root.revision, 0);
    assert!(second.current.is_enabled);
    assert!(
        state
            .catalog()
            .get_model_by_id(ids[0])
            .await
            .unwrap()
            .is_some()
    );
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_patch_response_finishes_owned_publication_despite_log_failure() {
    let (state, url, provider) = fixture("patch-audit-cancel.sqlite").await;
    install_log_fault(&url);
    let service = state.admin().request_patch.clone();
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_before_effects_for_test();
    let input = serde_json::from_value(json!({"provider_id":provider,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.5,"description":null}]})).unwrap();
    let caller = tokio::spawn(async move {
        service
            .create_variant_audited(
                &actor(UserOperation::RequestPatchManagement),
                provider,
                None,
                input,
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    let committed = RequestPatchVariantRepository::list_by_provider(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(committed.len(), 1);
    assert_eq!(committed[0].variant.revision, 0);
    assert_no_logs(&url);
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_completed(),
    )
    .await
    .unwrap();
    let catalog = state.catalog().get_models_catalog().await.unwrap();
    let published = catalog
        .request_patch_variants
        .iter()
        .filter(|p| p.provider_id == provider)
        .collect::<Vec<_>>();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].id, committed[0].variant.id);
    assert_eq!(published[0].rules.len(), 1);
    assert_no_logs(&url);
    let patches = RequestPatchVariantRepository::list_by_provider(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].rules.len(), 1);
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn patch_permissions_versions_preview_and_publication_ignore_log_failure() {
    use crate::service::admin::request_patch::RequestPatchAdminError;
    let (state, url, provider) = fixture("patch-business-detached.sqlite").await;
    let service = state.admin().request_patch.clone();
    install_log_fault(&url);
    let input: cyder_domain::request_patch::RequestPatchVariantInput = serde_json::from_value(json!({"provider_id":provider,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.5,"description":null}]})).unwrap();
    let permitted = actor(UserOperation::RequestPatchManagement);
    let wrong = actor(UserOperation::ModelManagement);
    let preview = service
        .preview_create_public_names(provider, None, input.clone())
        .await
        .unwrap();
    let id = preview.impact.root().id;
    let version = preview.impact.contract_version();
    let fingerprint = preview.state_fingerprint;
    assert!(matches!(
        service
            .create_variant_audited(&wrong, -1, None, input.clone())
            .await,
        Err(RequestPatchAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .replace_variant_audited(&wrong, -1, None, -1, input.clone())
            .await,
        Err(RequestPatchAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .apply_create_audited(&wrong, -1, None, -1, input.clone(), version, fingerprint)
            .await,
        Err(RequestPatchAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .apply_replace_audited(&wrong, -1, None, -1, input.clone(), version, fingerprint)
            .await,
        Err(RequestPatchAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .apply_delete_audited(&wrong, -1, None, -1, version, fingerprint)
            .await,
        Err(RequestPatchAdminError::PermissionDenied)
    ));
    assert!(
        service
            .list_provider_variants(provider)
            .await
            .unwrap()
            .is_empty()
    );
    let saved = service
        .apply_create_audited(
            &permitted,
            provider,
            None,
            id,
            input.clone(),
            version,
            fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(saved.variant.id, id);
    let noop = service
        .replace_variant_audited(&permitted, provider, None, id, input.clone())
        .await
        .unwrap();
    assert_eq!(noop.variant.revision, 0);
    assert_eq!(
        noop.variant.current_version_id,
        saved.variant.current_version_id
    );
    let original = RequestPatchVariantRepository::get(state.database(), id)
        .await
        .unwrap();
    let mut changed = input.clone();
    changed.rules[0].value_json = Some(Some(json!(0.75)));
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER patch_version_failure BEFORE INSERT ON request_patch_variant_version BEGIN SELECT RAISE(ABORT, 'synthetic patch version failure'); END;").unwrap();
    assert!(
        service
            .replace_variant_audited(&permitted, provider, None, id, changed.clone())
            .await
            .is_err()
    );
    assert_eq!(
        RequestPatchVariantRepository::get(state.database(), id)
            .await
            .unwrap(),
        original
    );
    let recovered = state.catalog().get_models_catalog().await.unwrap();
    assert_eq!(
        recovered
            .request_patch_variants
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .version_id,
        saved.variant.current_version_id
    );

    cyder_database::test_support::SqliteFixtureConnection::connect(&url)
        .unwrap()
        .batch_execute("DROP TRIGGER patch_version_failure;")
        .unwrap();
    let stale = service
        .preview_replace_public_names(provider, None, id, changed.clone())
        .await
        .unwrap();
    let replaced = service
        .replace_variant_audited(&permitted, provider, None, id, changed.clone())
        .await
        .unwrap();
    assert_eq!(replaced.variant.revision, 1);
    assert_ne!(
        replaced.variant.current_version_id,
        saved.variant.current_version_id
    );
    assert!(
        service
            .apply_replace_audited(
                &permitted,
                provider,
                None,
                id,
                changed.clone(),
                stale.impact.contract_version(),
                stale.state_fingerprint
            )
            .await
            .is_err()
    );
    let mut wrong_owner = changed;
    wrong_owner.provider_id = -1;
    assert!(matches!(
        service
            .replace_variant_audited(&permitted, provider, None, id, wrong_owner)
            .await,
        Err(RequestPatchAdminError::InvalidInput(_))
    ));
    let delete = service
        .preview_delete_public_names(provider, None, id)
        .await
        .unwrap();
    let deleted = service
        .apply_delete_audited(
            &permitted,
            provider,
            None,
            id,
            delete.impact.contract_version(),
            delete.state_fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(deleted.variant.revision, 2);
    assert!(deleted.variant.deleted_at.is_some());
    assert_eq!(
        deleted.variant.current_version_id,
        replaced.variant.current_version_id
    );
    assert!(
        service
            .list_provider_variants(provider)
            .await
            .unwrap()
            .is_empty()
    );
    let catalog = state.catalog().get_models_catalog().await.unwrap();
    assert!(
        !catalog
            .request_patch_variants
            .iter()
            .any(|p| p.provider_id == provider)
    );
    assert_no_logs(&url);
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}
