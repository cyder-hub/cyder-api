use super::{
    CATALOG_CACHE_SCHEMA_PREFIX, CatalogService, ModelsCatalogCommittedResource,
    RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES, select_catalog_cache_backend_status,
};
use crate::config::{CacheBackendType, DatabaseIoConfig};
use crate::service::cache::repository::{
    FailingCacheRepository, InjectedCacheOperation, SwitchableCacheRepository,
};
use crate::service::cache::types::{
    CacheApiKey, CacheEntry, CacheLogicalModel, CacheModel, CacheModelRateCardBinding,
    CacheModelSourceBinding, CacheModelsCatalog, CachePromotionTimeline,
    CachePromotionTimelineEntry, CachePublishedVersionSnapshot, CacheRateCardTimeline,
};
use crate::service::catalog::keys::CacheKey;
use crate::service::lifecycle::{TaskId, TaskState, TaskSupervisor};
use chrono::Utc;
use cyder_database::provider::NewProvider;
use cyder_database::provider::NewUpstreamSource;
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_database::{
    TestDatabase,
    logical_model::{LogicalModelRepository, LogicalModelWriteResult},
    logical_public_name::LogicalPublicNameRepository,
    runtime::DatabaseRuntime,
};
use cyder_domain::enums::{
    Action, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, RuleScope,
    UpstreamProfileType,
};
use cyder_domain::logical_model::{
    CreateLogicalModelInput, RenameLogicalModelInput, UpdateLogicalModelInput,
};
use cyder_domain::provider::ProviderAggregate;
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use std::{sync::Arc, time::Duration};

async fn rename_logical_model(
    runtime: &DatabaseRuntime,
    logical_model_id: i64,
    name: &str,
    expected_revision: i64,
) -> LogicalModelWriteResult {
    let input = RenameLogicalModelInput {
        name: name.to_string(),
        expected_revision,
    };
    let preview = LogicalModelRepository::preview_rename(runtime, logical_model_id, input.clone())
        .await
        .unwrap();
    LogicalModelRepository::apply_rename(
        runtime,
        logical_model_id,
        input,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap()
}

async fn seed_rate_card_cache_fixture(
    database: &TestDatabase,
    card_id: i64,
    version_1_id: i64,
    version_2_id: i64,
) {
    database
        .execute_sqlite_batch(format!(
            "INSERT INTO rate_card (
                    id, name, name_key, description, model_kind, currency_code,
                    state, revision, created_at, updated_at
                 ) VALUES (
                    {card_id}, 'Cache {card_id}', 'cache {card_id}', NULL, 'CHAT', 'USD',
                    'ACTIVE', 0, 1, 1
                 );
                 INSERT INTO rate_card_version (
                    id, rate_card_id, version_number, state, revision, effective_from,
                    created_at, updated_at
                 ) VALUES
                    ({version_1_id}, {card_id}, 1, 'PUBLISHED', 1, 100, 1, 1),
                    ({version_2_id}, {card_id}, 2, 'PUBLISHED', 1, 200, 1, 1),
                    ({}, {card_id}, 3, 'CANCELLED', 2, 300, 1, 1);
                 INSERT INTO rate_card_price_band (
                    id, version_id, min_total_input_tokens, created_at, updated_at
                 ) VALUES
                    ({}, {version_1_id}, 0, 1, 1),
                    ({}, {version_2_id}, 0, 1, 1),
                    ({}, {}, 0, 1, 1);
                 INSERT INTO rate_card_price_item (
                    id, price_band_id, meter, amount_picos, pricing_quantity,
                    charge_trigger, created_at, updated_at
                 ) VALUES
                    ({}, {}, 'token.uncached_input', 10, 1000, NULL, 1, 1),
                    ({}, {}, 'token.uncached_input', 20, 1000, NULL, 1, 1),
                    ({}, {}, 'token.uncached_input', 30, 1000, NULL, 1, 1);",
            version_2_id + 1,
            version_1_id * 10,
            version_2_id * 10,
            (version_2_id + 1) * 10,
            version_2_id + 1,
            version_1_id * 100,
            version_1_id * 10,
            version_2_id * 100,
            version_2_id * 10,
            (version_2_id + 1) * 100,
            (version_2_id + 1) * 10,
        ))
        .await
        .expect("Rate Card cache fixture should be inserted");
}

fn cache_api_key() -> CacheApiKey {
    CacheApiKey {
        id: 42,
        api_key_hash: "hash".to_string(),
        key_prefix: "cyder-prefix".to_string(),
        key_last4: "1234".to_string(),
        name: "runtime".to_string(),
        description: None,
        default_action: Action::Allow,
        is_enabled: true,
        expires_at: None,
        rate_limit_rpm: Some(2),
        max_concurrent_requests: Some(2),
        quota_daily_requests: Some(3),
        quota_daily_tokens: Some(100),
        quota_monthly_tokens: Some(200),
        acl_rules: vec![],
    }
}

async fn seed_provider(
    database: &cyder_database::runtime::DatabaseRuntime,
    id: i64,
    provider_key: &str,
) -> ProviderAggregate {
    cyder_database::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id,
            provider_key: provider_key.to_string(),
            name: provider_key.to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: id + 10_000,
            provider_id: id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://api.example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .expect("provider seed should succeed")
}

async fn seed_model(
    database: &cyder_database::runtime::DatabaseRuntime,
    provider_id: i64,
    model_name: &str,
) -> CacheModel {
    let model = cyder_database::model::ModelRepository::create(
        database,
        provider_id,
        model_name,
        None,
        cyder_domain::enums::ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .expect("model seed should succeed");
    let bindings =
        cyder_database::model_source_binding::ModelSourceBindingRepository::list_visible_by_model_id(database, model.id)
            .await
            .expect("model source snapshot should load");
    CacheModel::from_db_with_bindings(model, bindings)
}

#[test]
fn catalog_cache_backend_status_uses_memory_when_memory_is_configured() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Memory, false, true, true);

    assert_eq!(status.configured_backend, CacheBackendType::Memory);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert!(status.fallback_reason.is_none());
}

#[test]
fn catalog_cache_backend_status_exposes_missing_redis_config_fallback() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Redis, false, false, false);

    assert_eq!(status.configured_backend, CacheBackendType::Redis);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert_eq!(
        status.fallback_reason.as_deref(),
        Some("redis_config_missing")
    );
}

#[test]
fn catalog_cache_backend_status_exposes_unavailable_redis_fallback() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, false);

    assert_eq!(status.configured_backend, CacheBackendType::Redis);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert_eq!(status.fallback_reason.as_deref(), Some("redis_unavailable"));
}

#[test]
fn catalog_cache_backend_status_uses_redis_when_configured_and_available() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, true);

    assert_eq!(status.configured_backend, CacheBackendType::Redis);
    assert_eq!(status.effective_backend, CacheBackendType::Redis);
    assert!(status.fallback_reason.is_none());
}

#[test]
fn catalog_cache_backend_status_exposes_test_isolation() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Redis, true, true, true);

    assert_eq!(status.configured_backend, CacheBackendType::Redis);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert_eq!(status.fallback_reason.as_deref(), Some("test_isolation"));
}

#[test]
fn catalog_memory_cleanup_registration_follows_the_effective_backend() {
    for (status, expected_state) in [
        (
            select_catalog_cache_backend_status(CacheBackendType::Memory, false, true, true),
            TaskState::Running,
        ),
        (
            select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, true),
            TaskState::Disabled,
        ),
        (
            select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, false),
            TaskState::Running,
        ),
    ] {
        let supervisor = TaskSupervisor::new();
        let reporter = supervisor
            .register(
                TaskId::CatalogMemoryCacheCleanup,
                TaskId::CatalogMemoryCacheCleanup.policy(),
                status.memory_cache_cleanup_enabled(),
            )
            .expect("fixed Catalog cleanup task should register");
        if status.memory_cache_cleanup_enabled() {
            assert!(reporter.entered_run_body());
        }
        assert_eq!(
            supervisor.snapshot().tasks[TaskId::CatalogMemoryCacheCleanup.index()].state,
            expected_state
        );
    }
}

#[tokio::test]
async fn catalog_memory_sweep_covers_all_eight_caches_and_preserves_live_entries() {
    let database = TestDatabase::new_sqlite_default("catalog-memory-cache-sweep.sqlite").await;
    let catalog = CatalogService::new(database.runtime(), true).await;

    macro_rules! seed_expired {
        ($cache:expr, $key:literal) => {
            $cache
                .set_negative($key, Duration::ZERO)
                .await
                .expect("expired Catalog cache entry should seed");
        };
    }
    seed_expired!(catalog.api_key_cache, "expired-api-key");
    seed_expired!(catalog.models_catalog_cache, "expired-models-catalog");
    seed_expired!(catalog.provider_cache, "expired-provider");
    seed_expired!(catalog.model_cache, "expired-model");
    seed_expired!(
        catalog.promotion_timeline_cache,
        "expired-promotion-timeline"
    );
    seed_expired!(
        catalog.rate_card_timeline_cache,
        "expired-rate-card-timeline"
    );
    seed_expired!(
        catalog.published_rate_card_version_cache,
        "expired-published-rate-card-version"
    );
    seed_expired!(catalog.provider_api_keys_cache, "expired-provider-api-keys");
    catalog
        .api_key_cache
        .set_negative("live-api-key", Duration::from_secs(60))
        .await
        .expect("live Catalog cache entry should seed");

    assert!(catalog.memory_cache_cleanup_enabled());
    assert_eq!(catalog.cleanup_expired_memory_cache_entries(), 8);
    assert!(
        catalog
            .api_key_cache
            .get_entry("expired-api-key")
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        catalog
            .api_key_cache
            .get_entry("live-api-key")
            .await
            .unwrap()
            .as_deref(),
        Some(CacheEntry::Negative)
    ));
    assert_eq!(catalog.cleanup_expired_memory_cache_entries(), 0);
}

#[test]
fn catalog_cache_schema_uses_r53_and_retires_r52_r51_and_r315() {
    assert_eq!(CATALOG_CACHE_SCHEMA_PREFIX, "r53:");
    assert_eq!(
        RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES,
        &["r52:", "r51:", "r315:"]
    );
    assert!(!RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&CATALOG_CACHE_SCHEMA_PREFIX));
}

#[test]
fn r52_models_catalog_payload_is_not_decoded_as_r53() {
    #[derive(bincode::Encode)]
    struct R52CacheModelsCatalog {
        providers: Vec<crate::service::cache::types::CacheProvider>,
        models: Vec<CacheModel>,
        logical_models: Vec<CacheLogicalModel>,
        request_patch_variants: Vec<cyder_domain::request_patch::CatalogRequestPatchVariant>,
    }

    let encoded = bincode::encode_to_vec(
        R52CacheModelsCatalog {
            providers: vec![],
            models: vec![],
            logical_models: vec![],
            request_patch_variants: vec![],
        },
        bincode::config::standard(),
    )
    .unwrap();
    assert!(
        bincode::decode_from_slice::<CacheModelsCatalog, _>(&encoded, bincode::config::standard())
            .is_err(),
        "the r53 DTO must not accept an r52 payload missing logical_public_names"
    );
}

#[tokio::test]
async fn r53_models_catalog_invalid_startup_repairs_progressively_and_restores_trust() {
    let database = TestDatabase::new_sqlite_default("r53-models-catalog-repair.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 88_001, "r53-repair-provider").await;
    let target = seed_model(&runtime, provider.id, "r53-repair-target").await;
    let source_id = provider.upstream_sources[0].id;
    RequestPatchVariantRepository::create(
        &runtime,
        &RequestPatchVariantInput {
            source_id,
            model_id: None,
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(serde_json::json!(0.2))),
                description: None,
            }],
        },
    )
    .await
    .unwrap();
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id,
                is_enabled, revision, deleted_at, created_at, updated_at
             ) VALUES
                (88101, 'alpha', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1),
                (88102, 'alpha-fast', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1),
                (88103, 'beta', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1),
                (88104, 'beta-fast', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1);",
            target.id, target.id, target.id, target.id
        ))
        .await;
    assert_eq!(
        LogicalPublicNameRepository::report(&runtime)
            .await
            .unwrap()
            .diagnostics
            .len(),
        2
    );

    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    catalog.reload().await;
    assert_eq!(catalog.models_catalog_trust_state_for_test().await, "stale");
    assert!(catalog.get_models_catalog().await.is_err());
    assert!(catalog.get_provider_by_id(provider.id).await.is_err());
    assert!(catalog.get_model_by_id(target.id).await.is_err());
    assert!(catalog.get_logical_models().await.is_err());
    assert!(catalog.get_request_patch_variants().await.is_err());
    assert!(catalog.get_logical_public_name("alpha").await.is_err());

    let first_repair_fence = catalog.begin_models_catalog_mutation().await;
    let first_repair = rename_logical_model(&runtime, 88_102, "alpha-tail", 0).await;
    let first_sync = catalog
        .finish_models_catalog_mutation_committed(
            first_repair_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                first_repair.detail.logical_model.id,
                Some(first_repair.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(first_sync.stage, super::CatalogSyncStage::Load);
    assert_eq!(catalog.models_catalog_trust_state_for_test().await, "stale");
    assert_eq!(
        LogicalPublicNameRepository::report(&runtime)
            .await
            .unwrap()
            .diagnostics
            .len(),
        1
    );
    assert!(catalog.get_models_catalog().await.is_err());

    let final_repair_fence = catalog.begin_models_catalog_mutation().await;
    let final_repair = rename_logical_model(&runtime, 88_104, "beta-tail", 0).await;
    catalog
        .finish_models_catalog_mutation_committed(
            final_repair_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                final_repair.detail.logical_model.id,
                Some(final_repair.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );

    let report = LogicalPublicNameRepository::report(&runtime).await.unwrap();
    assert!(report.is_trusted());
    let snapshot = catalog.get_models_catalog().await.unwrap();
    assert_eq!(snapshot.logical_public_names, report.entries);
    assert_eq!(
        catalog
            .get_logical_public_name("alpha-fast")
            .await
            .unwrap()
            .unwrap()
            .logical_model_id,
        88_101
    );
    assert!(
        catalog
            .get_logical_public_name("missing")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn models_catalog_memory_fence_publishes_create_rename_disable_and_recovers_rollback() {
    let database = TestDatabase::new_sqlite_default("r52-models-catalog-memory.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 81_001, "r52-models-memory-provider").await;
    let target = seed_model(&runtime, provider.id, "r52-models-memory-target").await;
    let catalog = CatalogService::new(Arc::clone(&runtime), true).await;

    assert!(catalog.get_logical_models().await.unwrap().is_empty());
    let create_fence = catalog.begin_models_catalog_mutation().await;
    assert_eq!(
        catalog.models_catalog_trust_state_for_test().await,
        "mutating"
    );
    assert!(catalog.get_logical_models().await.is_err());
    assert!(catalog.get_models_catalog().await.is_err());
    let created = cyder_database::logical_model::LogicalModelRepository::create(
        &runtime,
        CreateLogicalModelInput {
            name: "public-chat".to_string(),
            description: None,
            target_model_id: target.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    catalog
        .finish_models_catalog_mutation_committed(
            create_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                created.detail.logical_model.id,
                Some(created.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap();
    assert!(
        catalog
            .get_logical_model_by_name("public-chat")
            .await
            .unwrap()
            .is_some()
    );

    let rename_fence = catalog.begin_models_catalog_mutation().await;
    let renamed =
        rename_logical_model(&runtime, created.detail.logical_model.id, "renamed-chat", 0).await;
    catalog
        .finish_models_catalog_mutation_committed(
            rename_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                renamed.detail.logical_model.id,
                Some(renamed.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap();
    assert!(
        catalog
            .get_logical_model_by_name("public-chat")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        catalog
            .get_logical_model_by_name("renamed-chat")
            .await
            .unwrap()
            .unwrap()
            .revision,
        1
    );

    let disable_fence = catalog.begin_models_catalog_mutation().await;
    let disabled = cyder_database::logical_model::LogicalModelRepository::update(
        &runtime,
        created.detail.logical_model.id,
        UpdateLogicalModelInput {
            description: None,
            is_enabled: false,
            expected_revision: 1,
        },
    )
    .await
    .unwrap();
    catalog
        .finish_models_catalog_mutation_committed(
            disable_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                disabled.detail.logical_model.id,
                Some(disabled.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap();
    assert!(
        !catalog
            .get_logical_model_by_name("renamed-chat")
            .await
            .unwrap()
            .unwrap()
            .is_enabled
    );

    let rollback_fence = catalog.begin_models_catalog_mutation().await;
    assert!(
        cyder_database::logical_model::LogicalModelRepository::create(
            &runtime,
            CreateLogicalModelInput {
                name: "renamed-chat".to_string(),
                description: None,
                target_model_id: target.id,
                is_enabled: true,
            },
        )
        .await
        .is_err()
    );
    catalog
        .finish_models_catalog_mutation_uncommitted(rollback_fence)
        .await
        .unwrap();
    assert_eq!(
        catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );
    assert!(
        !catalog
            .get_logical_model_by_name("renamed-chat")
            .await
            .unwrap()
            .unwrap()
            .is_enabled
    );
}

#[tokio::test]
async fn models_catalog_failures_stay_closed_and_concurrent_reads_singleflight_self_heal() {
    let database = TestDatabase::new_sqlite_default("r52-models-catalog-failures.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 82_001, "r52-models-failure-provider").await;
    let target = seed_model(&runtime, provider.id, "r52-models-failure-target").await;
    let created = cyder_database::logical_model::LogicalModelRepository::create(
        &runtime,
        CreateLogicalModelInput {
            name: "fault-one".to_string(),
            description: None,
            target_model_id: target.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    assert!(
        catalog
            .get_logical_model_by_name("fault-one")
            .await
            .unwrap()
            .is_some()
    );

    let invalidate_fence = catalog.begin_models_catalog_mutation().await;
    let renamed =
        rename_logical_model(&runtime, created.detail.logical_model.id, "fault-two", 0).await;
    cache.fail(InjectedCacheOperation::Delete);
    let error = catalog
        .finish_models_catalog_mutation_committed(
            invalidate_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                renamed.detail.logical_model.id,
                Some(renamed.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, super::CatalogSyncStage::Invalidate);
    assert_eq!(catalog.models_catalog_trust_state_for_test().await, "stale");
    assert!(catalog.get_logical_models().await.is_err());
    assert!(catalog.get_models_catalog().await.is_err());
    assert!(catalog.get_provider_by_id(provider.id).await.is_err());
    assert!(catalog.get_model_by_id(target.id).await.is_err());

    cache.fail(InjectedCacheOperation::None);
    let writes_before_heal = cache.positive_write_count();
    let reads = (0..12).map(|_| {
        let catalog = Arc::clone(&catalog);
        tokio::spawn(async move {
            catalog
                .get_logical_model_by_name("fault-two")
                .await
                .unwrap()
                .unwrap()
        })
    });
    for read in futures::future::join_all(reads).await {
        assert_eq!(read.unwrap().revision, 1);
    }
    assert_eq!(cache.positive_write_count(), writes_before_heal + 1);

    let publish_fence = catalog.begin_models_catalog_mutation().await;
    let renamed =
        rename_logical_model(&runtime, created.detail.logical_model.id, "fault-three", 1).await;
    cache.fail(InjectedCacheOperation::Set);
    let error = catalog
        .finish_models_catalog_mutation_committed(
            publish_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                renamed.detail.logical_model.id,
                Some(renamed.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, super::CatalogSyncStage::Publish);
    assert!(catalog.get_logical_models().await.is_err());
    assert!(catalog.get_models_catalog().await.is_err());
    cache.fail(InjectedCacheOperation::None);
    assert_eq!(
        catalog
            .get_logical_model_by_name("fault-three")
            .await
            .unwrap()
            .unwrap()
            .revision,
        2
    );

    let load_fence = catalog.begin_models_catalog_mutation().await;
    let renamed =
        rename_logical_model(&runtime, created.detail.logical_model.id, "fault-four", 2).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE logical_model SET model_kind = 'EMBEDDING' WHERE id = {};",
            created.detail.logical_model.id
        ))
        .await;
    let error = catalog
        .finish_models_catalog_mutation_committed(
            load_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                renamed.detail.logical_model.id,
                Some(renamed.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, super::CatalogSyncStage::Load);
    assert!(catalog.get_logical_models().await.is_err());
    assert!(catalog.get_models_catalog().await.is_err());
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE logical_model SET model_kind = 'CHAT' WHERE id = {};",
            created.detail.logical_model.id
        ))
        .await;
    assert_eq!(
        catalog
            .get_logical_model_by_name("fault-four")
            .await
            .unwrap()
            .unwrap()
            .revision,
        3
    );
}

#[tokio::test]
async fn api_key_acl_fence_is_per_key_and_committed_deny_singleflight_replaces_old_allow() {
    let database = TestDatabase::new_sqlite_default("r51-api-key-acl-fence.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 83_001, "r51-acl-fence-provider").await;
    let target = seed_model(&runtime, provider.id, "r51-acl-fence-target").await;
    let logical = cyder_database::logical_model::LogicalModelRepository::create(
        &runtime,
        CreateLogicalModelInput {
            name: "acl-fence-logical".to_string(),
            description: None,
            target_model_id: target.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    let first_hash = CatalogService::hash_api_key("first-secret");
    let second_hash = CatalogService::hash_api_key("second-secret");
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
             ) VALUES
                (83011, '{first_hash}', 'first', '1111', 'first-key', 'DENY', TRUE, 1, 1),
                (83012, '{second_hash}', 'second', '2222', 'second-key', 'ALLOW', TRUE, 1, 1);
             INSERT INTO api_key_acl_rule (
                id, api_key_id, effect, scope, provider_id, model_id, logical_model_id,
                priority, is_enabled, description, created_at, updated_at, deleted_at
             ) VALUES
                (83101, 83011, 'ALLOW', 'LOGICAL_MODEL', NULL, NULL, {},
                 1, TRUE, NULL, 1, 1, NULL);",
            logical.detail.logical_model.id
        ))
        .await;
    let cache = Arc::new(SwitchableCacheRepository::<CacheApiKey>::new());
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;
    catalog.set_api_key_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    let first = catalog
        .get_api_key_by_hash(&first_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.acl_rules[0].effect, Action::Allow);
    assert_eq!(first.acl_rules[0].scope, RuleScope::LogicalModel);
    assert!(
        catalog
            .get_api_key_by_hash(&second_hash)
            .await
            .unwrap()
            .is_some()
    );

    let fence = catalog
        .begin_api_key_acl_mutation(83_011, &first_hash)
        .await;
    assert!(catalog.get_api_key_by_hash(&first_hash).await.is_err());
    assert!(
        catalog
            .get_api_key_by_hash(&second_hash)
            .await
            .unwrap()
            .is_some()
    );
    database
        .execute_unbounded_fixture_batch(format!(
            "DELETE FROM api_key_acl_rule WHERE api_key_id = 83011;
             INSERT INTO api_key_acl_rule (
                id, api_key_id, effect, scope, provider_id, model_id, logical_model_id,
                priority, is_enabled, description, created_at, updated_at, deleted_at
             ) VALUES
                (83102, 83011, 'DENY', 'LOGICAL_MODEL', NULL, NULL, {},
                 1, TRUE, NULL, 2, 2, NULL);
             UPDATE api_key SET updated_at = 2 WHERE id = 83011;",
            logical.detail.logical_model.id
        ))
        .await;
    cache.fail(InjectedCacheOperation::Delete);
    let error = catalog
        .finish_api_key_acl_mutation_committed(fence, 2)
        .await
        .unwrap_err();
    assert_eq!(error.stage, super::CatalogSyncStage::Invalidate);
    assert_eq!(
        catalog.api_key_acl_trust_state_for_test(&first_hash).await,
        "stale"
    );
    assert!(
        catalog.get_api_key_by_hash(&first_hash).await.is_err(),
        "the cached old Allow must remain unreachable after committed Deny"
    );
    assert!(
        catalog
            .get_api_key_by_hash(&second_hash)
            .await
            .unwrap()
            .is_some(),
        "an unrelated API key must not inherit the target key fence"
    );

    cache.fail(InjectedCacheOperation::None);
    let writes_before_heal = cache.positive_write_count();
    let reads = (0..12).map(|_| {
        let catalog = Arc::clone(&catalog);
        let first_hash = first_hash.clone();
        tokio::spawn(async move {
            catalog
                .get_api_key_by_hash(&first_hash)
                .await
                .unwrap()
                .unwrap()
        })
    });
    for read in futures::future::join_all(reads).await {
        let key = read.unwrap();
        assert_eq!(key.acl_rules.len(), 1);
        assert_eq!(key.acl_rules[0].effect, Action::Deny);
        assert_eq!(
            key.acl_rules[0].logical_model_id,
            Some(logical.detail.logical_model.id)
        );
    }
    assert_eq!(cache.positive_write_count(), writes_before_heal + 1);
    assert_eq!(
        catalog.api_key_acl_trust_state_for_test(&first_hash).await,
        "trusted"
    );
}

#[tokio::test]
async fn r54_availability_api_key_catalog_is_complete_read_only_and_fail_closed() {
    let database = TestDatabase::new_sqlite_default("r54-availability-key-catalog.sqlite").await;
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, expires_at, created_at, updated_at, deleted_at
             ) VALUES
                (85401, 'r54-availability-active', 'active', '5401', 'active', 'ALLOW',
                 TRUE, NULL, 1, 1, NULL),
                (85402, 'r54-availability-disabled', 'disable', '5402', 'disabled', 'DENY',
                 FALSE, NULL, 1, 1, NULL),
                (85403, 'r54-availability-expired', 'expired', '5403', 'expired', 'ALLOW',
                 TRUE, 1, 1, 1, NULL);",
        )
        .await;
    let cache = Arc::new(SwitchableCacheRepository::<CacheApiKey>::new());
    let mut catalog = CatalogService::new(database.runtime(), true).await;
    catalog.set_api_key_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    catalog.reload().await;

    cache.fail(InjectedCacheOperation::Get);
    let disabled = catalog
        .trusted_availability_api_key_snapshot(85_402)
        .await
        .unwrap()
        .unwrap();
    assert!(!disabled.is_enabled);
    let expired = catalog
        .trusted_availability_api_key_snapshot(85_403)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(expired.expires_at, Some(1));
    assert!(
        catalog
            .trusted_availability_api_key_snapshot(999_999)
            .await
            .unwrap()
            .is_none()
    );

    let fence = catalog
        .begin_api_key_acl_mutation(85_402, &disabled.api_key_hash)
        .await;
    assert!(
        catalog
            .trusted_availability_api_key_snapshot(85_402)
            .await
            .is_err(),
        "a mutating key snapshot must fail closed without DB/cache repair"
    );
    cache.fail(InjectedCacheOperation::None);
    catalog
        .finish_api_key_acl_mutation_uncommitted(fence)
        .await
        .unwrap();

    database
        .execute_unbounded_fixture_batch(
            "UPDATE api_key SET deleted_at = 2, updated_at = 2 WHERE id = 85402;",
        )
        .await;
    catalog.invalidate_api_key_id(85_402).await.unwrap();
    assert!(
        catalog
            .trusted_availability_api_key_snapshot(85_402)
            .await
            .unwrap()
            .is_none()
    );

    database
        .execute_unbounded_fixture_batch("DROP TABLE api_key_acl_rule;")
        .await;
    catalog.reload().await;
    assert!(
        catalog
            .trusted_availability_api_key_snapshot(85_401)
            .await
            .is_err(),
        "an API Key Catalog load error must publish only a fail-closed state"
    );

    catalog.clear_cache().await;
    assert!(
        catalog
            .trusted_availability_api_key_snapshot(85_401)
            .await
            .is_err(),
        "a cleared/stale explain catalog must never fall back to persistence"
    );
}

#[tokio::test]
async fn promotion_cache_memory_resolves_override_negative_and_invalidation() {
    let database = TestDatabase::new_sqlite_default("promotion-cache-memory.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 70_001, "promotion-cache-provider").await;
    let model = seed_model(&runtime, provider.id, "promotion-cache-model").await;
    database
        .execute_sqlite_batch(format!(
            "INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision,
                    cancelled_at, terminated_at, created_at, updated_at
                 ) VALUES
                    (70101, 'Provider candidate', NULL, 'PROVIDER', {}, NULL,
                     900000, 100, 500, 0, NULL, NULL, 1, 1),
                    (70102, 'Model candidate', NULL, 'MODEL', NULL, {},
                     800000, 200, 400, 0, NULL, NULL, 1, 1);",
            provider.id, model.id
        ))
        .await
        .unwrap();
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;

    let provider_only = catalog
        .resolve_effective_promotion(provider.id, model.id, 150)
        .await
        .unwrap();
    assert_eq!(
        provider_only.winner_scope,
        Some(super::CatalogPromotionWinnerScope::Provider)
    );
    assert_eq!(provider_only.next_change_at, Some(200));
    assert_eq!(provider_only.winner.unwrap().id(), 70_101);

    let overridden = catalog
        .resolve_effective_promotion(provider.id, model.id, 250)
        .await
        .unwrap();
    assert_eq!(overridden.provider_candidate.unwrap().id(), 70_101);
    assert_eq!(overridden.model_candidate.unwrap().id(), 70_102);
    assert_eq!(
        overridden.winner_scope,
        Some(super::CatalogPromotionWinnerScope::Model)
    );
    assert_eq!(overridden.next_change_at, Some(400));
    assert_eq!(overridden.winner.unwrap().id(), 70_102);

    database
        .execute_sqlite_batch(
            "UPDATE promotion
                 SET cancelled_at = 150, revision = 1, updated_at = 150
                 WHERE id = 70102;",
        )
        .await
        .unwrap();
    assert_eq!(
        catalog
            .resolve_effective_promotion(provider.id, model.id, 250)
            .await
            .unwrap()
            .winner
            .unwrap()
            .id(),
        70_102,
        "the test must observe a stale timeline before invalidation"
    );
    catalog
        .invalidate_promotion_timeline(
            cyder_domain::cost::promotion::PromotionTarget::model(model.id).unwrap(),
        )
        .await
        .unwrap();
    let refreshed = catalog
        .resolve_effective_promotion(provider.id, model.id, 250)
        .await
        .unwrap();
    assert!(refreshed.model_candidate.is_none());
    assert_eq!(refreshed.winner.unwrap().id(), 70_101);

    let missing_target = cyder_domain::cost::promotion::PromotionTarget::provider(79_999).unwrap();
    assert!(
        catalog
            .get_promotion_timeline(missing_target)
            .await
            .unwrap()
            .is_none()
    );
    let negative = catalog
        .promotion_timeline_cache
        .get_entry(&CacheKey::PromotionTimeline("PROVIDER", 79_999).to_compact_string())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(&*negative, CacheEntry::Negative));
    database
        .execute_sqlite_batch(
            "INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision,
                    cancelled_at, terminated_at, created_at, updated_at
                 ) VALUES (
                    79991, 'Orphan retained', NULL, 'PROVIDER', 79999, NULL,
                    950000, 100, 200, 0, NULL, NULL, 1, 1
                 );",
        )
        .await
        .unwrap();
    assert!(
        catalog
            .get_promotion_timeline(missing_target)
            .await
            .unwrap()
            .is_none()
    );
    catalog
        .invalidate_promotion_timeline(missing_target)
        .await
        .unwrap();
    assert!(
        catalog
            .get_promotion_timeline(missing_target)
            .await
            .unwrap()
            .is_some()
    );

    catalog.set_promotion_timeline_cache_for_test(Arc::new(FailingCacheRepository));
    let fallback = catalog
        .resolve_effective_promotion(provider.id, model.id, 250)
        .await
        .expect("cache failures must fall back to Promotion persistence");
    assert_eq!(fallback.winner.unwrap().id(), 70_101);
}

#[tokio::test]
async fn rate_card_cache_memory_resolves_arbitrary_time_and_invalidates_exactly() {
    let database = TestDatabase::new_sqlite_default("rate-card-cache-memory.sqlite").await;
    seed_rate_card_cache_fixture(&database, 10_001, 10_101, 10_102).await;
    seed_rate_card_cache_fixture(&database, 20_001, 20_101, 20_102).await;
    let runtime = database.runtime();
    let catalog = CatalogService::new(runtime, true).await;

    let timeline = catalog
        .get_rate_card_timeline(10_001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(timeline.state, "ACTIVE");
    assert_eq!(
        timeline
            .versions
            .iter()
            .map(|version| version.version_id)
            .collect::<Vec<_>>(),
        vec![10_101, 10_102]
    );
    assert!(timeline.resolve(99).is_err());
    assert_eq!(timeline.resolve(100).unwrap().version_id, 10_101);
    assert_eq!(timeline.resolve(199).unwrap().version_id, 10_101);
    assert_eq!(timeline.resolve(200).unwrap().version_id, 10_102);
    assert_eq!(timeline.resolve(i64::MAX).unwrap().version_id, 10_102);

    let first = catalog
        .resolve_published_rate_card_version(10_001, 150)
        .await
        .unwrap();
    let second = catalog
        .resolve_published_rate_card_version(10_001, 250)
        .await
        .unwrap();
    assert_eq!(first.version_id, 10_101);
    assert_eq!(first.base.items[0].amount_picos, 10);
    assert_eq!(second.version_id, 10_102);
    assert_eq!(second.base.items[0].amount_picos, 20);

    database
        .execute_sqlite_batch(
            "UPDATE rate_card_version
                 SET state = 'CANCELLED', revision = revision + 1
                 WHERE id = 10102;",
        )
        .await
        .unwrap();
    assert_eq!(
        catalog
            .get_rate_card_timeline(10_001)
            .await
            .unwrap()
            .unwrap()
            .resolve(250)
            .unwrap()
            .version_id,
        10_102,
        "the test must prove the pre-invalidation cache is stale"
    );
    catalog
        .invalidate_rate_card_version_change(10_001, 10_102)
        .await
        .unwrap();
    assert_eq!(
        catalog
            .resolve_published_rate_card_version(10_001, 250)
            .await
            .unwrap()
            .version_id,
        10_101
    );
    assert!(
        catalog
            .get_published_rate_card_version(10_102)
            .await
            .is_err(),
        "the cancelled version's cached immutable snapshot must be evicted"
    );

    catalog.get_rate_card_timeline(20_001).await.unwrap();
    database
        .execute_sqlite_batch("UPDATE rate_card SET state = 'ARCHIVED' WHERE id IN (10001, 20001);")
        .await
        .unwrap();
    catalog.invalidate_rate_card_timeline(10_001).await.unwrap();

    let refreshed = catalog
        .get_rate_card_timeline(10_001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refreshed.state, "ARCHIVED");
    assert_eq!(refreshed.resolve(250).unwrap().version_id, 10_101);
    let untouched = catalog
        .get_rate_card_timeline(20_001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(untouched.state, "ACTIVE");

    catalog
        .invalidate_published_rate_card_version(10_101)
        .await
        .unwrap();
    let reloaded = catalog
        .get_published_rate_card_version(10_101)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reloaded.base.items[0].amount_picos, 10);
}

#[tokio::test]
async fn rate_card_cache_negative_entries_and_backend_errors_fall_back_to_database() {
    let database = TestDatabase::new_sqlite_default("rate-card-cache-fallback.sqlite").await;
    let runtime = database.runtime();
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;

    assert!(
        catalog
            .get_rate_card_timeline(30_001)
            .await
            .unwrap()
            .is_none()
    );
    let negative = catalog
        .rate_card_timeline_cache
        .get_entry(&CacheKey::RateCardTimeline(30_001).to_compact_string())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(&*negative, CacheEntry::Negative));

    seed_rate_card_cache_fixture(&database, 30_001, 30_101, 30_102).await;
    assert!(
        catalog
            .get_rate_card_timeline(30_001)
            .await
            .unwrap()
            .is_none()
    );
    catalog.invalidate_rate_card_timeline(30_001).await.unwrap();
    assert!(
        catalog
            .get_rate_card_timeline(30_001)
            .await
            .unwrap()
            .is_some()
    );

    catalog.rate_card_timeline_cache = Arc::new(FailingCacheRepository);
    catalog.published_rate_card_version_cache = Arc::new(FailingCacheRepository);
    let resolved = catalog
        .resolve_published_rate_card_version(30_001, 250)
        .await
        .expect("cache read and write failures must not replace database authority");
    assert_eq!(resolved.version_id, 30_102);
    assert_eq!(resolved.base.items[0].amount_picos, 20);
}

#[tokio::test]
async fn rate_card_cache_reload_and_model_invalidation_refresh_binding_snapshot() {
    let database = TestDatabase::new_sqlite_default("rate-card-cache-binding.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 40_001, "rate-card-cache-provider").await;
    let model = seed_model(&runtime, provider.id, "rate-card-cache-model").await;
    seed_rate_card_cache_fixture(&database, 41_001, 41_101, 41_102).await;
    seed_rate_card_cache_fixture(&database, 42_001, 42_101, 42_102).await;
    database
        .execute_sqlite_batch(format!(
            "INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, 41001, 0, 1, 1);",
            model.id
        ))
        .await
        .unwrap();

    let catalog = CatalogService::new(runtime, true).await;
    catalog.reload().await;
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding,
        Some(CacheModelRateCardBinding {
            rate_card_id: 41_001,
            revision: 0,
        })
    );
    assert_eq!(
        catalog
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .iter()
            .find(|candidate| candidate.id == model.id)
            .unwrap()
            .rate_card_binding,
        Some(CacheModelRateCardBinding {
            rate_card_id: 41_001,
            revision: 0,
        })
    );

    let binding_fence = catalog.begin_models_catalog_mutation().await;
    database
        .execute_sqlite_batch(format!(
            "UPDATE model_rate_card_binding
                 SET rate_card_id = 42001, revision = revision + 1
                 WHERE model_id = {};",
            model.id
        ))
        .await
        .unwrap();
    catalog
        .finish_models_catalog_mutation_committed(
            binding_fence,
            ModelsCatalogCommittedResource::new("model_rate_card_binding", model.id, Some(1)),
        )
        .await
        .unwrap();
    catalog
        .invalidate_model(
            model.id,
            Some("rate-card-cache-provider/rate-card-cache-model"),
        )
        .await
        .unwrap();
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding,
        Some(CacheModelRateCardBinding {
            rate_card_id: 42_001,
            revision: 1,
        })
    );
    assert_eq!(
        catalog
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .iter()
            .find(|candidate| candidate.id == model.id)
            .unwrap()
            .rate_card_binding,
        Some(CacheModelRateCardBinding {
            rate_card_id: 42_001,
            revision: 1,
        })
    );
}

#[tokio::test]
#[ignore = "requires an isolated Redis 7 CYDER_R53_REDIS_URL instance"]
async fn r53_models_catalog_redis_contract() {
    let url = std::env::var("CYDER_R53_REDIS_URL")
        .expect("CYDER_R53_REDIS_URL must be set for this ignored test");
    models_catalog_redis_contract(&url, "r53").await;
}

#[tokio::test]
#[ignore = "requires an isolated Redis 7 CYDER_R54_REDIS_URL instance"]
async fn r54_models_catalog_redis_contract() {
    let url = std::env::var("CYDER_R54_REDIS_URL")
        .expect("CYDER_R54_REDIS_URL must be set for this ignored test");
    models_catalog_redis_contract(&url, "r54").await;
}

async fn models_catalog_redis_contract(url: &str, release: &str) {
    use crate::service::cache::{
        memory::MemoryCacheBackend, redis::RedisCacheBackend, repository::CacheRepository,
    };
    use crate::service::model_availability::{ModelAvailabilityInput, evaluate_model_availability};
    use bb8::Pool;
    use bb8_redis::RedisConnectionManager;
    use cyder_domain::logical_model::availability_cell_specs;

    assert_eq!(CATALOG_CACHE_SCHEMA_PREFIX, "r53:");
    let manager = RedisConnectionManager::new(url).unwrap();
    let pool = Pool::builder().max_size(2).build(manager).await.unwrap();
    let unique = format!(
        "cyder:test:{release}:{}:{}:",
        std::process::id(),
        Utc::now().timestamp_micros()
    );
    let current_prefix = format!("{unique}{CATALOG_CACHE_SCHEMA_PREFIX}");
    let retired_r52_prefix = format!("{unique}{}", RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES[0]);
    let retired_r51_prefix = format!("{unique}{}", RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES[1]);
    let retired_r315_prefix = format!("{unique}{}", RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES[2]);
    let unrelated_prefix = format!("{unique}unrelated:");

    let redis: CacheRepository<CacheRateCardTimeline, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
        None,
    );
    let memory: CacheRepository<CacheRateCardTimeline, _> =
        CacheRepository::new(MemoryCacheBackend::new(), None);
    let redis_promotion: CacheRepository<CachePromotionTimeline, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
        None,
    );
    let memory_promotion: CacheRepository<CachePromotionTimeline, _> =
        CacheRepository::new(MemoryCacheBackend::new(), None);
    let redis_snapshot: CacheRepository<CachePublishedVersionSnapshot, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
        None,
    );
    let memory_snapshot: CacheRepository<CachePublishedVersionSnapshot, _> =
        CacheRepository::new(MemoryCacheBackend::new(), None);
    let redis_model: CacheRepository<CacheModel, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
        None,
    );
    let memory_model: CacheRepository<CacheModel, _> =
        CacheRepository::new(MemoryCacheBackend::new(), None);
    let redis_catalog = Arc::new(CacheRepository::<CacheModelsCatalog, _>::new(
        RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
        None,
    ));
    let retired_r52: CacheRepository<CacheRateCardTimeline, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), retired_r52_prefix),
        None,
    );
    let retired_r51: CacheRepository<CacheRateCardTimeline, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), retired_r51_prefix),
        None,
    );
    let retired_r315: CacheRepository<CacheRateCardTimeline, _> = CacheRepository::new(
        RedisCacheBackend::new(pool.clone(), retired_r315_prefix),
        None,
    );
    let unrelated: CacheRepository<CacheRateCardTimeline, _> =
        CacheRepository::new(RedisCacheBackend::new(pool.clone(), unrelated_prefix), None);
    let timeline = CacheRateCardTimeline {
        rate_card_id: 50_001,
        state: "ACTIVE".to_string(),
        model_kind: cyder_domain::enums::ModelKind::Chat,
        currency_code: "USD".to_string(),
        versions: vec![crate::service::cache::types::CachePublishedVersionRef {
            version_id: 50_101,
            version_number: 1,
            revision: 1,
            effective_from: 100,
        }],
    };
    let snapshot = CachePublishedVersionSnapshot {
        rate_card_id: 50_001,
        version_id: 50_101,
        version_number: 1,
        revision: 1,
        model_kind: cyder_domain::enums::ModelKind::Chat,
        currency_code: "USD".to_string(),
        effective_from: 100,
        base: crate::service::cache::types::CacheRateCardPriceBand {
            min_total_input_tokens: 0,
            items: vec![crate::service::cache::types::CacheRateCardPriceItem {
                meter: "token.uncached_input".to_string(),
                amount_picos: 10,
                pricing_quantity: 1_000,
                charge_trigger: None,
            }],
        },
        tiers: vec![],
        tou_windows: vec![],
    };
    let promotion = CachePromotionTimeline {
        scope: "MODEL".to_string(),
        target_id: 50_201,
        entries: vec![CachePromotionTimelineEntry {
            promotion_id: 50_301,
            revision: 1,
            multiplier_ppm: 750_000,
            starts_at: 100,
            ends_at: Some(200),
        }],
    };
    let model = CacheModel {
        id: 50_201,
        provider_id: 50_200,
        model_name: "redis-rating-context".to_string(),
        real_model_name: None,
        model_kind: cyder_domain::enums::ModelKind::Chat,
        billing_mode: cyder_domain::enums::BillingMode::Metered,
        source_selection_mode: "EXPLICIT".to_string(),
        source_bindings: vec![CacheModelSourceBinding {
            source_id: 50_202,
            is_default: true,
        }],
        rate_card_binding: Some(CacheModelRateCardBinding {
            rate_card_id: 50_001,
            revision: 7,
        }),
        is_enabled: true,
        is_direct_access_enabled: true,
    };

    assert!(redis.get("timeline").await.unwrap().is_none());
    assert!(memory.get("timeline").await.unwrap().is_none());
    redis.set_positive("timeline", &timeline).await.unwrap();
    memory.set_positive("timeline", &timeline).await.unwrap();
    assert_eq!(*redis.get("timeline").await.unwrap().unwrap(), timeline);
    assert_eq!(*memory.get("timeline").await.unwrap().unwrap(), timeline);
    redis_model.set_positive("model", &model).await.unwrap();
    memory_model.set_positive("model", &model).await.unwrap();
    assert_eq!(*redis_model.get("model").await.unwrap().unwrap(), model);
    assert_eq!(*memory_model.get("model").await.unwrap().unwrap(), model);
    redis_promotion
        .set_positive("promotion", &promotion)
        .await
        .unwrap();
    memory_promotion
        .set_positive("promotion", &promotion)
        .await
        .unwrap();
    assert_eq!(
        *redis_promotion.get("promotion").await.unwrap().unwrap(),
        promotion
    );
    assert_eq!(
        *memory_promotion.get("promotion").await.unwrap().unwrap(),
        promotion
    );
    assert_eq!(
        redis_promotion
            .get("promotion")
            .await
            .unwrap()
            .unwrap()
            .resolve(100)
            .unwrap()
            .unwrap()
            .promotion_id,
        50_301
    );
    redis_snapshot
        .set_positive("version", &snapshot)
        .await
        .unwrap();
    memory_snapshot
        .set_positive("version", &snapshot)
        .await
        .unwrap();
    assert_eq!(
        *redis_snapshot.get("version").await.unwrap().unwrap(),
        snapshot
    );
    assert_eq!(
        *memory_snapshot.get("version").await.unwrap().unwrap(),
        snapshot
    );
    redis.delete("timeline").await.unwrap();
    memory.delete("timeline").await.unwrap();
    assert!(redis.get("timeline").await.unwrap().is_none());
    assert!(memory.get("timeline").await.unwrap().is_none());

    redis
        .set_negative("negative", Duration::from_secs(60))
        .await
        .unwrap();
    memory
        .set_negative("negative", Duration::from_secs(60))
        .await
        .unwrap();
    assert!(matches!(
        &*redis.get_entry("negative").await.unwrap().unwrap(),
        CacheEntry::Negative
    ));
    assert!(matches!(
        &*memory.get_entry("negative").await.unwrap().unwrap(),
        CacheEntry::Negative
    ));

    redis.set_positive("kept", &timeline).await.unwrap();
    retired_r52
        .set_positive("retired", &timeline)
        .await
        .unwrap();
    retired_r51
        .set_positive("retired", &timeline)
        .await
        .unwrap();
    retired_r315
        .set_positive("retired", &timeline)
        .await
        .unwrap();
    unrelated.set_positive("kept", &timeline).await.unwrap();
    retired_r52.clear().await.unwrap();
    retired_r51.clear().await.unwrap();
    retired_r315.clear().await.unwrap();
    assert!(retired_r52.get("retired").await.unwrap().is_none());
    assert!(retired_r51.get("retired").await.unwrap().is_none());
    assert!(retired_r315.get("retired").await.unwrap().is_none());
    assert!(redis.get("kept").await.unwrap().is_some());
    assert!(unrelated.get("kept").await.unwrap().is_some());

    let database = TestDatabase::new_sqlite_default("r52-models-catalog-redis.sqlite").await;
    let runtime = database.runtime();
    let provider = seed_provider(&runtime, 84_001, "r52-models-redis-provider").await;
    let target = seed_model(&runtime, provider.id, "r52-models-redis-target").await;
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;
    catalog.set_models_catalog_cache_for_test(redis_catalog.clone());
    let catalog = Arc::new(catalog);
    assert!(catalog.get_logical_models().await.unwrap().is_empty());

    let create_fence = catalog.begin_models_catalog_mutation().await;
    assert!(catalog.get_models_catalog().await.is_err());
    let created = cyder_database::logical_model::LogicalModelRepository::create(
        &runtime,
        CreateLogicalModelInput {
            name: "redis-public".to_string(),
            description: None,
            target_model_id: target.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    catalog
        .finish_models_catalog_mutation_committed(
            create_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                created.detail.logical_model.id,
                Some(0),
            ),
        )
        .await
        .unwrap();
    assert!(
        redis_catalog
            .get(&CacheKey::ModelsCatalog.to_compact_string())
            .await
            .unwrap()
            .unwrap()
            .logical_models
            .iter()
            .any(|logical| logical.name == "redis-public")
    );

    let rename_fence = catalog.begin_models_catalog_mutation().await;
    let renamed = rename_logical_model(
        &runtime,
        created.detail.logical_model.id,
        "redis-renamed",
        0,
    )
    .await;
    catalog
        .finish_models_catalog_mutation_committed(
            rename_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                renamed.detail.logical_model.id,
                Some(1),
            ),
        )
        .await
        .unwrap();
    assert!(
        catalog
            .get_logical_model_by_name("redis-public")
            .await
            .unwrap()
            .is_none()
    );

    let disable_fence = catalog.begin_models_catalog_mutation().await;
    let disabled = cyder_database::logical_model::LogicalModelRepository::update(
        &runtime,
        created.detail.logical_model.id,
        UpdateLogicalModelInput {
            description: None,
            is_enabled: false,
            expected_revision: 1,
        },
    )
    .await
    .unwrap();
    catalog
        .finish_models_catalog_mutation_committed(
            disable_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                disabled.detail.logical_model.id,
                Some(2),
            ),
        )
        .await
        .unwrap();
    assert!(
        !catalog
            .get_logical_model_by_name("redis-renamed")
            .await
            .unwrap()
            .unwrap()
            .is_enabled
    );

    redis_catalog.clear().await.unwrap();
    let repair_database =
        TestDatabase::new_sqlite_default("r53-models-catalog-redis-repair.sqlite").await;
    let repair_runtime = repair_database.runtime();
    let repair_provider = seed_provider(&repair_runtime, 89_001, "r53-redis-repair-provider").await;
    let repair_target = seed_model(
        &repair_runtime,
        repair_provider.id,
        "r53-redis-repair-target",
    )
    .await;
    let repair_source_id = repair_provider.upstream_sources[0].id;
    RequestPatchVariantRepository::create(
        &repair_runtime,
        &RequestPatchVariantInput {
            source_id: repair_source_id,
            model_id: None,
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(serde_json::json!(0.2))),
                description: None,
            }],
        },
    )
    .await
    .unwrap();
    repair_database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id,
                is_enabled, revision, deleted_at, created_at, updated_at
             ) VALUES
                (89101, 'alpha', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1),
                (89102, 'alpha-fast', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1),
                (89103, 'beta', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1),
                (89104, 'beta-fast', NULL, 'CHAT', {}, TRUE, 0, NULL, 1, 1);",
            repair_target.id, repair_target.id, repair_target.id, repair_target.id
        ))
        .await;
    assert_eq!(
        LogicalPublicNameRepository::report(&repair_runtime)
            .await
            .unwrap()
            .diagnostics
            .len(),
        2
    );

    let mut repair_catalog = CatalogService::new(Arc::clone(&repair_runtime), true).await;
    repair_catalog.set_models_catalog_cache_for_test(redis_catalog.clone());
    repair_catalog.reload().await;
    assert_eq!(
        repair_catalog.models_catalog_trust_state_for_test().await,
        "stale"
    );
    assert!(repair_catalog.get_models_catalog().await.is_err());
    assert!(
        repair_catalog
            .get_provider_by_id(repair_provider.id)
            .await
            .is_err()
    );
    assert!(
        repair_catalog
            .get_model_by_id(repair_target.id)
            .await
            .is_err()
    );
    assert!(
        repair_catalog
            .get_logical_public_name("alpha")
            .await
            .is_err()
    );
    assert!(
        redis_catalog
            .get(&CacheKey::ModelsCatalog.to_compact_string())
            .await
            .unwrap()
            .is_none()
    );

    let first_repair_fence = repair_catalog.begin_models_catalog_mutation().await;
    let first_repair = rename_logical_model(&repair_runtime, 89_102, "alpha-tail", 0).await;
    let first_sync = repair_catalog
        .finish_models_catalog_mutation_committed(
            first_repair_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                first_repair.detail.logical_model.id,
                Some(first_repair.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(first_sync.stage, super::CatalogSyncStage::Load);
    assert_eq!(
        repair_catalog.models_catalog_trust_state_for_test().await,
        "stale"
    );
    assert_eq!(
        LogicalPublicNameRepository::report(&repair_runtime)
            .await
            .unwrap()
            .diagnostics
            .len(),
        1
    );
    assert!(repair_catalog.get_models_catalog().await.is_err());

    let final_repair_fence = repair_catalog.begin_models_catalog_mutation().await;
    let final_repair = rename_logical_model(&repair_runtime, 89_104, "beta-tail", 0).await;
    repair_catalog
        .finish_models_catalog_mutation_committed(
            final_repair_fence,
            ModelsCatalogCommittedResource::new(
                "logical_model",
                final_repair.detail.logical_model.id,
                Some(final_repair.detail.logical_model.revision),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        repair_catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );
    let repair_report = LogicalPublicNameRepository::report(&repair_runtime)
        .await
        .unwrap();
    assert!(repair_report.is_trusted());
    let trusted_snapshot = repair_catalog
        .trusted_models_catalog_snapshot()
        .await
        .unwrap();
    assert_eq!(trusted_snapshot.logical_public_names, repair_report.entries);
    let redis_snapshot = redis_catalog
        .get(&CacheKey::ModelsCatalog.to_compact_string())
        .await
        .unwrap()
        .expect("trusted Models Catalog snapshot should be published to Redis");
    let trusted_bytes = bincode::encode_to_vec(&*trusted_snapshot, bincode::config::standard())
        .expect("trusted in-memory snapshot should encode");
    let redis_bytes = bincode::encode_to_vec(&*redis_snapshot, bincode::config::standard())
        .expect("trusted Redis snapshot should encode");
    assert_eq!(
        trusted_bytes, redis_bytes,
        "Redis and in-memory consumers must observe the same trusted snapshot"
    );
    for public_name in &trusted_snapshot.logical_public_names {
        let redis_public_name = redis_snapshot
            .logical_public_names
            .iter()
            .find(|candidate| *candidate == public_name)
            .expect("Redis snapshot should preserve each public name");
        let logical_model = trusted_snapshot
            .logical_models
            .iter()
            .find(|logical| logical.id == public_name.logical_model_id)
            .expect("trusted public name should reference a Logical Model");
        for spec in availability_cell_specs(logical_model.model_kind) {
            let memory_evaluation = evaluate_model_availability(ModelAvailabilityInput {
                catalog: &trusted_snapshot,
                public_name,
                cell: spec.key,
                api_key: None,
                now_ms: 1_000,
            })
            .expect("trusted in-memory snapshot should evaluate");
            let redis_evaluation = evaluate_model_availability(ModelAvailabilityInput {
                catalog: &redis_snapshot,
                public_name: redis_public_name,
                cell: spec.key,
                api_key: None,
                now_ms: 1_000,
            })
            .expect("trusted Redis snapshot should evaluate");
            assert_eq!(
                memory_evaluation.cell, redis_evaluation.cell,
                "Availability parity must hold for {} / {:?}",
                public_name.public_name, spec.key
            );
        }
    }

    redis.clear().await.unwrap();
    retired_r52.clear().await.unwrap();
    retired_r51.clear().await.unwrap();
    retired_r315.clear().await.unwrap();
    unrelated.clear().await.unwrap();
}

#[tokio::test]
async fn reload_preheats_source_bound_request_patch_variants_and_roundtrips_catalog() {
    let database =
        TestDatabase::new_sqlite_default("catalog-source-bound-request-patch.sqlite").await;
    let runtime = database.runtime();
    (async {
        let provider = seed_provider(&runtime, 301, "catalog-provider").await;
        let model = seed_model(&runtime, provider.id, "catalog-model").await;
        let logical = cyder_database::logical_model::LogicalModelRepository::create(
            &runtime,
            CreateLogicalModelInput {
                name: "catalog-logical".to_string(),
                description: None,
                target_model_id: model.id,
                is_enabled: true,
            },
        )
        .await
        .expect("Logical Model should be persisted");
        let source_id = provider.upstream_sources[0].id;
        let variant = RequestPatchVariantRepository::create(
            &runtime,
            &RequestPatchVariantInput {
                source_id,
                model_id: None,
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/options/temperature".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!(0.2))),
                    description: Some("catalog test".to_string()),
                }],
            },
        )
        .await
        .expect("request patch Variant should be persisted");
        let model_variant = RequestPatchVariantRepository::create(
            &runtime,
            &RequestPatchVariantInput {
                source_id,
                model_id: Some(model.id),
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/options/top_p".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!(0.8))),
                    description: Some("model catalog test".to_string()),
                }],
            },
        )
        .await
        .expect("model request patch Variant should be persisted");

        let catalog = CatalogService::new(Arc::clone(&runtime), true).await;
        catalog.reload().await;
        let snapshot = catalog
            .get_models_catalog()
            .await
            .expect("catalog should load");
        let cached = snapshot
            .request_patch_variants
            .iter()
            .find(|item| item.id == variant.variant.id)
            .expect("request patch Variant should be in catalog");
        assert_eq!(cached.source_id, source_id);
        assert_eq!(cached.model_id, None);
        assert_eq!(cached.suffix.as_deref(), Some("fast"));
        assert_eq!(cached.rules.len(), 1);
        assert!(snapshot.models.iter().any(|item| item.id == model.id));
        assert_eq!(
            snapshot.logical_models,
            vec![CacheLogicalModel {
                id: logical.detail.logical_model.id,
                name: "catalog-logical".to_string(),
                model_kind: cyder_domain::enums::ModelKind::Chat,
                target_model_id: model.id,
                is_enabled: true,
                revision: 0,
            }]
        );
        assert_eq!(snapshot.request_patch_variants.len(), 2);
        assert_eq!(
            snapshot
                .logical_public_names
                .iter()
                .map(|entry| entry.public_name.as_str())
                .collect::<Vec<_>>(),
            vec!["catalog-logical", "catalog-logical-fast"]
        );
        let database_registry = LogicalPublicNameRepository::report(&runtime).await.unwrap();
        assert_eq!(snapshot.logical_public_names, database_registry.entries);
        assert_eq!(
            catalog
                .get_logical_public_name("catalog-logical-fast")
                .await
                .unwrap()
                .unwrap()
                .suffix
                .as_deref(),
            Some("fast")
        );
        assert!(
            snapshot
                .request_patch_variants
                .iter()
                .any(|item| item.id == model_variant.variant.id)
        );

        let encoded = bincode::encode_to_vec(&*snapshot, bincode::config::standard())
            .expect("catalog should encode");
        let (decoded, _): (CacheModelsCatalog, usize) =
            bincode::decode_from_slice(&encoded, bincode::config::standard())
                .expect("catalog should decode");
        assert_eq!(
            decoded.request_patch_variants,
            snapshot.request_patch_variants
        );
        assert_eq!(decoded.logical_models, snapshot.logical_models);
        assert_eq!(decoded.logical_public_names, snapshot.logical_public_names);
    })
    .await;
}

#[tokio::test]
async fn expired_api_key_cache_hit_is_evicted() {
    let database = TestDatabase::new_sqlite(
        "catalog-expired-api-key.sqlite",
        2,
        DatabaseIoConfig::default(),
    )
    .await;
    let catalog = CatalogService::new(database.runtime(), true).await;
    let expired_at = Utc::now().timestamp_millis() - 1;
    let api_key_hash = "expired-hash".to_string();
    let cache_key = CacheKey::ApiKeyHash(&api_key_hash).to_compact_string();
    let cached_key = CacheApiKey {
        api_key_hash: api_key_hash.clone(),
        expires_at: Some(expired_at),
        ..cache_api_key()
    };

    catalog
        .api_key_cache
        .set_positive(&cache_key, &cached_key)
        .await
        .expect("seed expired cache entry");

    let result = catalog
        .get_api_key_by_hash(&api_key_hash)
        .await
        .expect("expired cache hit should not error");
    assert!(result.is_none());

    let cached_after = catalog
        .api_key_cache
        .get_entry(&cache_key)
        .await
        .expect("read cache after eviction");
    assert!(cached_after.is_none());
}

#[tokio::test]
async fn get_or_load_rehydrates_after_cache_clear() {
    let database =
        TestDatabase::new_sqlite("catalog-rehydrate.sqlite", 2, DatabaseIoConfig::default()).await;
    let catalog = CatalogService::new(database.runtime(), true).await;
    let cache_key = CacheKey::ApiKeyHash("rehydrate").to_compact_string();
    let cached_key = cache_api_key();

    catalog
        .api_key_cache
        .set_positive(&cache_key, &cached_key)
        .await
        .expect("seed cache");
    catalog.clear_cache().await;

    let loaded = catalog
        .get_or_load(&catalog.api_key_cache, &cache_key, || async {
            Ok(Some(cached_key.clone()))
        })
        .await
        .expect("reload after clear should succeed")
        .expect("loader should repopulate cache");

    assert_eq!(loaded.id, cached_key.id);

    let cached_after = catalog
        .api_key_cache
        .get_entry(&cache_key)
        .await
        .expect("read cache after reload");
    assert!(matches!(
        cached_after.as_deref(),
        Some(CacheEntry::Positive(_))
    ));
}
