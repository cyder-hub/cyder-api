use std::{sync::Arc, time::Duration};

use super::*;
use crate::service::{
    cache::{
        repository::{InjectedCacheOperation, SwitchableCacheRepository},
        types::CacheModelsCatalog,
    },
    catalog::CatalogService,
};
use cyder_database::{TestDatabase, provider::NewProvider};
use cyder_domain::{
    channel::{CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig},
    enums::{BillingMode, ModelKind, ProviderApiKeyMode},
};

struct Fixture {
    database: TestDatabase,
    catalog: Arc<CatalogService>,
    service: Arc<LogicalModelAdminService>,
    cache: Arc<SwitchableCacheRepository<CacheModelsCatalog>>,
    target_model_id: i64,
}

async fn fixture(name: &str) -> Fixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    let runtime = database.runtime();
    let provider_id = 86_001;
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: "logical-admin".to_string(),
            name: "Logical Admin".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://logical-admin.example/v1".to_string()),
                use_proxy: false,
            }),
        },
    )
    .await
    .unwrap();
    let target = cyder_database::model::ModelRepository::create(
        &runtime,
        provider_id,
        "physical-chat",
        Some("upstream-chat"),
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap();

    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(runtime, true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    catalog.reload().await;
    let catalog = Arc::new(catalog);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = Arc::new(LogicalModelAdminService::new(runner));
    Fixture {
        database,
        catalog,
        service,
        cache,
        target_model_id: target.id,
    }
}

fn create_input(target_model_id: i64, name: &str) -> CreateLogicalModelInput {
    CreateLogicalModelInput {
        name: name.to_string(),
        description: Some("  public chat  ".to_string()),
        target_model_id,
        is_enabled: true,
    }
}

#[tokio::test]
async fn logical_admin_create_query_update_and_noop_preserve_contract() {
    let fixture = fixture("logical-admin-contract.sqlite").await;
    let created = fixture
        .service
        .create(create_input(fixture.target_model_id, "PublicChat"))
        .await
        .unwrap();
    assert_eq!(created.logical_model.name, "PublicChat");
    assert_eq!(
        created.logical_model.description.as_deref(),
        Some("public chat")
    );
    assert_eq!(created.logical_model.revision, 0);
    assert_eq!(created.target.provider.provider_key, "logical-admin");
    assert_eq!(
        fixture
            .catalog
            .get_logical_model_by_name("PublicChat")
            .await
            .unwrap()
            .unwrap()
            .target_model_id,
        fixture.target_model_id
    );

    let listed = fixture
        .service
        .list(LogicalModelListFilter {
            q: Some("UPSTREAM".to_string()),
            is_enabled: Some(true),
            model_kind: Some(ModelKind::Chat),
            target_model_id: Some(fixture.target_model_id),
        })
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        fixture.service.get(created.logical_model.id).await.unwrap(),
        created
    );

    let updated = fixture
        .service
        .update(
            created.logical_model.id,
            UpdateLogicalModelInput {
                description: None,
                is_enabled: false,
                expected_revision: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.logical_model.revision, 1);
    assert!(
        !fixture
            .catalog
            .get_logical_model_by_name("PublicChat")
            .await
            .unwrap()
            .unwrap()
            .is_enabled
    );
    let rename_input = RenameLogicalModelInput {
        name: "RenamedChat".to_string(),
        expected_revision: 1,
    };
    let rename_preview = fixture
        .service
        .preview_rename(created.logical_model.id, rename_input.clone())
        .await
        .unwrap();
    let renamed = fixture
        .service
        .apply_rename(
            created.logical_model.id,
            rename_input,
            rename_preview.impact.contract_version(),
            rename_preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(renamed.logical_model.revision, 2);
    assert!(
        fixture
            .catalog
            .get_logical_model_by_name("PublicChat")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !fixture
            .catalog
            .get_logical_model_by_name("RenamedChat")
            .await
            .unwrap()
            .unwrap()
            .is_enabled
    );

    let events = fixture.service.mutation_runner().drain_mutation_events();
    assert_eq!(events.len(), 3);
    let rename_event = events
        .iter()
        .find(|event| event.event_name() == "manager.logical_model_renamed")
        .expect("rename should emit a mutation event");
    for (key, value) in [
        ("logical_model_id", renamed.logical_model.id.to_string()),
        ("model_id", fixture.target_model_id.to_string()),
        ("model_kind", "CHAT".to_string()),
        ("revision", "2".to_string()),
    ] {
        assert!(
            rename_event
                .fields()
                .iter()
                .any(|field| field.key() == key && field.value() == value)
        );
    }
    for forbidden in ["logical_model_name", "description", "target_model_id"] {
        assert!(
            rename_event
                .fields()
                .iter()
                .all(|field| field.key() != forbidden)
        );
    }
    let writes_before = fixture.cache.positive_write_count();
    let noop = fixture
        .service
        .update(
            renamed.logical_model.id,
            UpdateLogicalModelInput {
                description: renamed.logical_model.description.clone(),
                is_enabled: renamed.logical_model.is_enabled,
                expected_revision: renamed.logical_model.revision,
            },
        )
        .await
        .unwrap();
    assert_eq!(noop.logical_model.revision, 2);
    assert_eq!(fixture.cache.positive_write_count(), writes_before);
    assert!(
        fixture
            .service
            .mutation_runner()
            .drain_mutation_events()
            .is_empty(),
        "matching no-op must not emit a management event"
    );
}

#[tokio::test]
async fn logical_public_name_report_remains_db_backed_while_catalog_is_stale() {
    let fixture = fixture("r53-logical-admin-registry-report.sqlite").await;
    let first = fixture
        .service
        .create(create_input(fixture.target_model_id, "report-chat"))
        .await
        .unwrap();
    let second = fixture
        .service
        .create(create_input(fixture.target_model_id, "report-chat-fast"))
        .await
        .unwrap();
    fixture
        .database
        .execute_unbounded_fixture_batch(
            r#"BEGIN;
             INSERT INTO request_patch_variant (
                id, provider_id, request_contract, model_id, current_version_id,
                current_suffix, revision, deleted_at, created_at, updated_at
             ) VALUES (86901, 86001, 'CHAT_COMPLETIONS', NULL, 86902, 'fast', 0, NULL, 1, 1);
             INSERT INTO request_patch_variant_version (
                id, variant_id, version_no, suffix, is_enabled, expose_in_models,
                rules_schema_version, rules_payload, payload_hash, created_at
             ) VALUES (
                86902, 86901, 1, 'fast', TRUE, FALSE, 1,
                '[{"operation":"SET","ordinal":1,"placement":"BODY","target":"/temperature","value_json":true,"description":null}]',
                X'daa0145cf89ee3cbded11700955bf4a4add9ee9903cea812309359d8678f5827', 1
             );
             COMMIT;"#,
        )
        .await;

    fixture.catalog.reload().await;
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "stale"
    );
    assert!(fixture.catalog.get_models_catalog().await.is_err());

    let report = fixture.service.public_name_registry().await.unwrap();
    assert!(!report.is_trusted());
    assert!(report.diagnostics.iter().any(|diagnostic| {
        diagnostic.key.kind
            == cyder_domain::logical_model::LogicalPublicNameDiagnosticKind::PublicNameConflict
            && diagnostic.key.logical_model_ids
                == vec![first.logical_model.id, second.logical_model.id]
            && diagnostic.key.provider_ids == vec![86_001]
            && diagnostic.key.variant_ids == vec![86_901]
    }));
}

#[tokio::test]
async fn logical_admin_classifies_conflicts_and_committed_runtime_sync_failure() {
    let fixture = fixture("logical-admin-failures.sqlite").await;
    let first = fixture
        .service
        .create(create_input(fixture.target_model_id, "FirstLogical"))
        .await
        .unwrap();
    fixture
        .service
        .create(create_input(fixture.target_model_id, "SecondLogical"))
        .await
        .unwrap();

    let revision = fixture
        .service
        .update(
            first.logical_model.id,
            UpdateLogicalModelInput {
                description: None,
                is_enabled: false,
                expected_revision: 99,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        revision,
        LogicalModelAdminError::Repository(LogicalModelRepositoryError::RevisionConflict {
            expected: 99,
            actual: 0,
            ..
        })
    ));

    let duplicate = fixture
        .service
        .preview_rename(
            first.logical_model.id,
            RenameLogicalModelInput {
                name: "SecondLogical".to_string(),
                expected_revision: 0,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        duplicate,
        LogicalModelAdminError::Repository(LogicalModelRepositoryError::PublicName(_))
    ));

    let rename_input = RenameLogicalModelInput {
        name: "CommittedLogical".to_string(),
        expected_revision: 0,
    };
    let rename_preview = fixture
        .service
        .preview_rename(first.logical_model.id, rename_input.clone())
        .await
        .unwrap();
    fixture.cache.fail(InjectedCacheOperation::Set);
    let committed = fixture
        .service
        .apply_rename(
            first.logical_model.id,
            rename_input,
            rename_preview.impact.contract_version(),
            rename_preview.state_fingerprint,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        committed,
        LogicalModelAdminError::RuntimeSync {
            id,
            revision: 1,
            ..
        } if id == first.logical_model.id
    ));
    assert_eq!(
        fixture
            .service
            .get(first.logical_model.id)
            .await
            .unwrap()
            .logical_model
            .name,
        "CommittedLogical",
        "503 fact must reflect a committed database mutation"
    );
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "stale"
    );
    fixture.cache.fail(InjectedCacheOperation::None);
    assert_eq!(
        fixture
            .catalog
            .get_logical_model_by_name("CommittedLogical")
            .await
            .unwrap()
            .unwrap()
            .revision,
        1
    );
}

#[tokio::test]
async fn cancelled_logical_update_still_publishes_and_releases_the_fence() {
    let fixture = fixture("logical-admin-cancelled.sqlite").await;
    let created = fixture
        .service
        .create(create_input(fixture.target_model_id, "BeforeCancel"))
        .await
        .unwrap();
    fixture.service.mutation_runner().drain_mutation_events();

    let rename_input = RenameLogicalModelInput {
        name: "AfterCancel".to_string(),
        expected_revision: 0,
    };
    let rename_preview = fixture
        .service
        .preview_rename(created.logical_model.id, rename_input.clone())
        .await
        .unwrap();

    let gate = fixture
        .service
        .mutation_runner()
        .pause_before_effects_for_test();
    let service = Arc::clone(&fixture.service);
    let id = created.logical_model.id;
    let caller = tokio::spawn(async move {
        service
            .apply_rename(
                id,
                rename_input,
                rename_preview.impact.contract_version(),
                rename_preview.state_fingerprint,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), gate.wait_until_reached())
        .await
        .expect("owned mutation should reach its post-publish event boundary");
    caller.abort();
    let _ = caller.await;
    gate.resume();
    tokio::time::timeout(Duration::from_secs(2), gate.wait_until_completed())
        .await
        .expect("owned mutation should complete after caller cancellation");

    assert_eq!(
        LogicalModelRepository::get_by_id(&fixture.database.runtime(), id)
            .await
            .unwrap()
            .logical_model
            .name,
        "AfterCancel"
    );
    assert_eq!(
        fixture
            .catalog
            .get_logical_model_by_name("AfterCancel")
            .await
            .unwrap()
            .unwrap()
            .revision,
        1
    );
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );
}
