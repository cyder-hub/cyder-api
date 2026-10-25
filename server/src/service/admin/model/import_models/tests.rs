use super::*;
use crate::service::admin::provider::{ProviderUpdateInput, ProviderUpsertInput};
use crate::service::app_state::AppState;
use cyder_database::TestDatabase;
use cyder_domain::channel::{ChannelConfig, ChannelType, KnownApiRootConfig};

pub(crate) async fn fixture(name: &str) -> (TestDatabase, Arc<AppState>, i64) {
    let (db, state, provider, key) = crate::service::model_discovery::service::tests::fixture(
        name,
        ChannelType::Openai,
        "http://127.0.0.1:1/v1",
    )
    .await;
    state
        .admin()
        .provider
        .delete_provider_credential(provider, key, 1)
        .await
        .unwrap();
    db.execute_batch("CREATE TRIGGER model_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    (db, state, provider)
}

fn request(ids: &[&str]) -> ImportModelsRequest {
    ImportModelsRequest {
        expected_provider_revision: 0,
        upstream_ids: ids.iter().map(|id| (*id).to_string()).collect(),
    }
}

fn model(provider: i64, public: &str, upstream: &str, enabled: bool) -> CreateModelInput {
    CreateModelInput {
        provider_id: provider,
        public_name: public.into(),
        upstream_model_name: upstream.into(),
        is_enabled: enabled,
        direct_access_enabled: true,
        capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        default_image_tool_model_id: None,
        billing_profiles: vec![],
    }
}

#[tokio::test]
async fn direct_import_deduplicates_inputs_preserves_defaults_and_retries_without_credentials_or_network()
 {
    let (db, state, provider) = fixture("model-import-defaults.sqlite").await;
    let response = state
        .admin()
        .model
        .import_models(
            provider,
            request(&["Org/Model-V1", "Org/Model-V1", " bad ", "Second"]),
        )
        .await
        .unwrap();
    assert_eq!(response.results.len(), 3);
    assert_eq!(
        response
            .results
            .iter()
            .map(|item| item.status)
            .collect::<Vec<_>>(),
        [
            ImportModelStatus::Created,
            ImportModelStatus::Failed,
            ImportModelStatus::Created
        ]
    );
    assert_eq!(
        response.results[1].reason,
        Some(ImportModelReason::InvalidName)
    );
    let first = response.results[0].model_id.unwrap();
    let saved = CatalogV2Repository::get_model(state.database(), first)
        .await
        .unwrap();
    assert_eq!(saved.current.public_name, "Org/Model-V1");
    assert_eq!(saved.current.upstream_model_name, "Org/Model-V1");
    assert!(saved.current.is_enabled && saved.current.direct_access_enabled);
    assert_eq!(saved.current.default_image_tool_model_id, None);
    assert_eq!(
        saved.current.capabilities.iter().collect::<Vec<_>>(),
        [ModelCapability::Conversation]
    );
    let profiles = CatalogV2Repository::list_accounting_profiles(state.database(), Some(first))
        .await
        .unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].root.scene, BillingScene::Conversation);
    assert_eq!(
        profiles[0].current.accounting_mode,
        AccountingMode::CostOnly
    );
    assert_eq!(profiles[0].current.rate_card_id, None);
    let retry = state
        .admin()
        .model
        .import_models(provider, request(&["Org/Model-V1", "Second"]))
        .await
        .unwrap();
    assert!(
        retry
            .results
            .iter()
            .all(|item| item.status == ImportModelStatus::Exists)
    );
    assert_eq!(retry.results[0].model_id, Some(first));
    assert_eq!(
        CatalogV2Repository::get_model(state.database(), first)
            .await
            .unwrap(),
        saved
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(first))
            .await
            .unwrap(),
        profiles
    );
    assert_eq!(
        CatalogV2Repository::list_models(state.database(), false)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(
        state
            .admin()
            .provider
            .list_provider_credentials(provider)
            .await
            .unwrap()
            .is_empty()
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn disabled_matches_public_conflicts_and_other_providers_have_independent_import_results() {
    let (db, state, provider) = fixture("model-import-matching.sqlite").await;
    let existing = state
        .admin()
        .model
        .create_model(model(provider, "conflict", "upstream", false))
        .await
        .unwrap();
    let response = state
        .admin()
        .model
        .import_models(provider, request(&["upstream", "conflict", "fresh"]))
        .await
        .unwrap();
    assert_eq!(response.results[0].status, ImportModelStatus::Exists);
    assert_eq!(response.results[0].model_id, Some(existing.id));
    assert_eq!(
        response.results[1].reason,
        Some(ImportModelReason::PublicNameConflict)
    );
    assert_eq!(response.results[2].status, ImportModelStatus::Created);
    let other = state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            name: "Other".into(),
            key: "other".into(),
            is_enabled: true,
            credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        })
        .await
        .unwrap();
    let other_result = state
        .admin()
        .model
        .import_models(other.id, request(&["upstream"]))
        .await
        .unwrap();
    assert_eq!(other_result.results[0].status, ImportModelStatus::Created);
    assert_ne!(other_result.results[0].model_id, Some(existing.id));
    state
        .admin()
        .model
        .delete_model(existing.id, existing.revision)
        .await
        .unwrap();
    let recreated = state
        .admin()
        .model
        .import_models(provider, request(&["upstream"]))
        .await
        .unwrap();
    assert_eq!(recreated.results[0].status, ImportModelStatus::Created);
    assert_ne!(recreated.results[0].model_id, Some(existing.id));
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn concurrent_duplicate_imports_and_manual_creation_share_the_same_writer() {
    let (db, state, provider) = fixture("model-import-race.sqlite").await;
    let (a, b) = tokio::join!(
        state
            .admin()
            .model
            .import_models(provider, request(&["race"])),
        state
            .admin()
            .model
            .import_models(provider, request(&["race"]))
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert!(matches!(
        (a.results[0].status, b.results[0].status),
        (ImportModelStatus::Created, ImportModelStatus::Exists)
            | (ImportModelStatus::Exists, ImportModelStatus::Created)
    ));
    assert_eq!(a.results[0].model_id, b.results[0].model_id);
    let (import, manual) = tokio::join!(
        state
            .admin()
            .model
            .import_models(provider, request(&["manual-race"])),
        state
            .admin()
            .model
            .create_model(model(provider, "manual-race", "manual-race", true))
    );
    let import = import.unwrap();
    assert!(matches!(
        import.results[0].status,
        ImportModelStatus::Created | ImportModelStatus::Exists
    ));
    if let Ok(manual) = manual {
        assert_eq!(import.results[0].model_id, Some(manual.id));
    }
    let models = CatalogV2Repository::list_models(state.database(), false)
        .await
        .unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), None)
            .await
            .unwrap()
            .len(),
        2
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn one_item_persistence_failure_keeps_prior_success_and_continues_without_orphan_models() {
    let (db, state, provider) = fixture("model-import-partial.sqlite").await;
    db.execute_batch("CREATE TRIGGER import_reject_second_profile BEFORE INSERT ON model_billing_profile_version WHEN EXISTS(SELECT 1 FROM model WHERE id=NEW.model_id AND current_public_name='reject-second') BEGIN SELECT RAISE(ABORT,'injected profile persistence failure'); END;").await.unwrap();
    let result = state
        .admin()
        .model
        .import_models(provider, request(&["first", "reject-second", "last"]))
        .await
        .unwrap();
    assert_eq!(
        result
            .results
            .iter()
            .map(|item| item.status)
            .collect::<Vec<_>>(),
        [
            ImportModelStatus::Created,
            ImportModelStatus::Failed,
            ImportModelStatus::Created
        ]
    );
    assert_eq!(
        result.results[1].reason,
        Some(ImportModelReason::Persistence)
    );
    assert_eq!(result.results[1].model_id, None);
    let names = CatalogV2Repository::current_model_directory_names(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(names.len(), 2);
    assert!(
        !names
            .iter()
            .any(|item| item.upstream_model_name == "reject-second")
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), None)
            .await
            .unwrap()
            .len(),
        2
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn provider_revision_is_rechecked_after_accounting_fence_admission() {
    let (db, state, provider) = fixture("model-import-revision.sqlite").await;
    let held = state.catalog().begin_accounting_write().await;
    let captured = state.clone();
    let import = tokio::spawn(async move {
        captured
            .admin()
            .model
            .import_models(provider, request(&["stale"]))
            .await
    });
    tokio::task::yield_now().await;
    let current = state.admin().provider.get_provider(provider).await.unwrap();
    state
        .admin()
        .provider
        .update_provider(
            provider,
            ProviderUpdateInput {
                expected_revision: current.revision,
                name: "Updated before import fence".into(),
                is_enabled: true,
                credential_selection_mode: current.credential_selection_mode.clone(),
                channel_type: current.channel_type,
                channel_config: current.channel_config.clone(),
            },
        )
        .await
        .unwrap();
    drop(held);
    let response = import.await.unwrap().unwrap();
    assert_eq!(
        response.results[0].reason,
        Some(ImportModelReason::ProviderRevisionConflict)
    );
    assert!(
        CatalogV2Repository::list_models(state.database(), false)
            .await
            .unwrap()
            .is_empty()
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_after_writer_fence_finishes_started_item_and_stops_unstarted_items() {
    let (db, state, provider) = fixture("model-import-cancel.sqlite").await;
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let captured = state.clone();
    let caller = tokio::spawn(async move {
        captured
            .admin()
            .model
            .import_models(provider, request(&["started", "not-started"]))
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.wait_until_reached())
        .await
        .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let current =
                CatalogV2Repository::current_model_directory_names(state.database(), provider)
                    .await
                    .unwrap();
            if current.len() == 1
                && state
                    .catalog()
                    .trusted_models_catalog_snapshot()
                    .await
                    .is_ok()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let current = CatalogV2Repository::current_model_directory_names(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(current[0].upstream_model_name, "started");
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), None)
            .await
            .unwrap()
            .len(),
        1
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_sync_failure_preserves_identity_and_retry_returns_exists() {
    use crate::service::{
        cache::{
            repository::{InjectedCacheOperation, SwitchableCacheRepository},
            types::CacheModelsCatalog,
        },
        catalog::CatalogService,
    };
    let (db, state, provider) = fixture("model-import-sync-failure.sqlite").await;
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(db.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    catalog.get_models_catalog().await.unwrap();
    let service = ModelAdminService::new(Arc::new(AdminMutationRunner::new(catalog.clone())));
    cache.fail(InjectedCacheOperation::Set);
    let result = service
        .import_models(provider, request(&["committed"]))
        .await
        .unwrap();
    assert_eq!(
        result.results[0].status,
        ImportModelStatus::CommittedSyncFailed
    );
    let id = result.results[0].model_id.unwrap();
    assert_eq!(result.results[0].model_revision, Some(0));
    assert_eq!(
        CatalogV2Repository::get_model(&db.runtime(), id)
            .await
            .unwrap()
            .current
            .upstream_model_name,
        "committed"
    );
    cache.fail(InjectedCacheOperation::None);
    catalog.get_models_catalog().await.unwrap();
    let retry = service
        .import_models(provider, request(&["committed"]))
        .await
        .unwrap();
    assert_eq!(retry.results[0].status, ImportModelStatus::Exists);
    assert_eq!(retry.results[0].model_id, Some(id));
    assert_eq!(
        CatalogV2Repository::list_models(&db.runtime(), false)
            .await
            .unwrap()
            .len(),
        1
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn selected_import_keeps_one_batch_actual_versions_safe_failed_names_and_noop_counts() {
    use super::super::{audit_tests::actor, record_tests::records};
    let (db, state, provider) = fixture("selected-import-results.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let actor = actor(UserOperation::ProviderManagement);
    state
        .admin()
        .model
        .import_models_audited(
            &actor,
            provider,
            request(&["Created", "Created", "", "bad\nname", " bad "]),
        )
        .await
        .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "MODEL_IMPORT");
    assert_eq!(rows[0]["result"], "PARTIAL");
    let items = rows[0]["detail"]["content"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["outcome"]["outcome"], "APPLIED");
    assert_eq!(items[1]["outcome"]["reason"], "BUSINESS_REJECTED");
    assert!(items[1].get("unresolved_public_name").is_none());
    assert!(items[2].get("unresolved_public_name").is_none());
    assert!(!rows[0].to_string().contains("bad\\nname"));
    let id = items[0]["target"]["id"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    let saved = CatalogV2Repository::get_model(state.database(), id)
        .await
        .unwrap();
    let profiles = CatalogV2Repository::list_accounting_profiles(state.database(), Some(id))
        .await
        .unwrap();
    assert_eq!(
        items[0]["outcome"]["changes"]["versions"][0]["after"],
        saved.current.id.to_string()
    );
    assert_eq!(
        items[0]["outcome"]["changes"]["versions"][1]["after"],
        profiles[0].current.id.to_string()
    );
    state
        .admin()
        .model
        .import_models_audited(&actor, provider, request(&["Created"]))
        .await
        .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["result"], "SUCCESS");
    let counts = RecordDetail::decode(rows[1]["detail"].to_string().as_bytes())
        .unwrap()
        .batch_counts()
        .unwrap();
    assert_eq!((counts.modified, counts.noop), (0, 1));
    db.execute_batch("CREATE TRIGGER selected_import_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;").await.unwrap();
    state
        .admin()
        .model
        .import_models_audited(&actor, provider, request(&["Still-created"]))
        .await
        .unwrap();
    assert_eq!(records(db.database_url()).len(), 2);
    assert_eq!(
        CatalogV2Repository::list_models(state.database(), false)
            .await
            .unwrap()
            .len(),
        2
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn selected_import_cancel_has_one_actual_created_item_and_one_known_not_executed_item() {
    use super::super::{audit_tests::actor, record_tests::records};
    let (db, state, provider) = fixture("selected-import-cancel.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let captured = state.clone();
    let response = tokio::spawn(async move {
        captured
            .admin()
            .model
            .import_models_audited(
                &actor(UserOperation::ProviderManagement),
                provider,
                request(&["started", "not-started"]),
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.wait_until_reached())
        .await
        .unwrap();
    assert!(records(db.database_url()).is_empty());
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while records(db.database_url()).is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["result"], "PARTIAL");
    let items = &rows[0]["detail"]["content"]["items"];
    assert_eq!(items[0]["outcome"]["outcome"], "APPLIED");
    assert!(items[0]["target"]["id"].is_string());
    assert_eq!(items[1]["outcome"]["reason"], "CANCELLED_BEFORE_EXECUTION");
    assert!(items[1]["target"]["id"].is_null());
    assert_eq!(items[1]["unresolved_public_name"], "not-started");
    assert_eq!(
        CatalogV2Repository::list_models(state.database(), false)
            .await
            .unwrap()
            .len(),
        1
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn selected_import_committed_cache_failure_keeps_actual_identity_and_versions() {
    use super::super::{audit_tests::actor, record_tests::records};
    use crate::service::{
        cache::{
            repository::{InjectedCacheOperation, SwitchableCacheRepository},
            types::CacheModelsCatalog,
        },
        catalog::CatalogService,
    };
    let (db, state, provider) = fixture("selected-import-committed-sync.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(db.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    catalog.get_models_catalog().await.unwrap();
    let service = ModelAdminService::new(Arc::new(AdminMutationRunner::new(catalog.clone())));
    cache.fail(InjectedCacheOperation::Set);
    let response = service
        .import_models_audited(
            &actor(UserOperation::ProviderManagement),
            provider,
            request(&["committed-selected"]),
        )
        .await
        .unwrap();
    assert_eq!(
        response.results[0].status,
        ImportModelStatus::CommittedSyncFailed
    );
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["result"], "SUCCESS");
    let item = &rows[0]["detail"]["content"]["items"][0];
    assert_eq!(
        item["outcome"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert_eq!(
        item["target"]["id"],
        response.results[0].model_id.unwrap().to_string()
    );
    assert_eq!(
        item["outcome"]["changes"]["versions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let saved =
        CatalogV2Repository::get_model(state.database(), response.results[0].model_id.unwrap())
            .await
            .unwrap();
    assert_eq!(
        item["outcome"]["changes"]["versions"][0]["after"],
        saved.current.id.to_string()
    );
    cache.fail(InjectedCacheOperation::None);
    catalog.get_models_catalog().await.unwrap();
    service
        .import_models_audited(
            &actor(UserOperation::ProviderManagement),
            provider,
            request(&["committed-selected"]),
        )
        .await
        .unwrap();
    assert_eq!(records(db.database_url()).len(), 2);
    assert_eq!(
        records(db.database_url())[1]["detail"]["content"]["items"][0]["outcome"]["outcome"],
        "NOOP"
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}
