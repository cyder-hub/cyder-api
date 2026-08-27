use super::{
    CATALOG_CACHE_SCHEMA_PREFIX, CatalogService, RETIRED_CATALOG_CACHE_SCHEMA_PREFIX,
    select_catalog_cache_backend_status,
};
use crate::config::{CacheBackendType, DatabaseIoConfig};
use crate::database::TestDatabase;
use crate::database::provider::NewProvider;
use crate::database::provider::NewUpstreamSource;
use crate::database::request_patch::RequestPatchVariantRepository;
use crate::domain::provider::ProviderAggregate;
use crate::domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use crate::schema::enum_def::{
    Action, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
};
use crate::service::cache::repository::FailingCacheRepository;
use crate::service::cache::types::{
    CacheApiKey, CacheEntry, CacheModel, CacheModelRateCardBinding, CacheModelSourceBinding,
    CacheModelsCatalog, CachePromotionTimeline, CachePromotionTimelineEntry,
    CachePublishedVersionSnapshot, CacheRateCardTimeline,
};
use crate::service::catalog::keys::CacheKey;
use chrono::Utc;
use std::{sync::Arc, time::Duration};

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
    database: &crate::database::runtime::DatabaseRuntime,
    id: i64,
    provider_key: &str,
) -> ProviderAggregate {
    crate::database::provider::ProviderRepository::create(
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
    database: &crate::database::runtime::DatabaseRuntime,
    provider_id: i64,
    model_name: &str,
) -> CacheModel {
    let model = crate::database::model::ModelRepository::create(
        database,
        provider_id,
        model_name,
        None,
        crate::schema::enum_def::ModelKind::Chat,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .expect("model seed should succeed");
    let bindings =
        crate::database::model_source_binding::ModelSourceBindingRepository::list_visible_by_model_id(database, model.id)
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
fn catalog_cache_schema_uses_r315_and_retires_r314() {
    assert_eq!(CATALOG_CACHE_SCHEMA_PREFIX, "r315:");
    assert_eq!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIX, "r314:");
    assert_ne!(
        CATALOG_CACHE_SCHEMA_PREFIX,
        RETIRED_CATALOG_CACHE_SCHEMA_PREFIX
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
            crate::domain::cost::promotion::PromotionTarget::model(model.id).unwrap(),
        )
        .await
        .unwrap();
    let refreshed = catalog
        .resolve_effective_promotion(provider.id, model.id, 250)
        .await
        .unwrap();
    assert!(refreshed.model_candidate.is_none());
    assert_eq!(refreshed.winner.unwrap().id(), 70_101);

    let missing_target = crate::domain::cost::promotion::PromotionTarget::provider(79_999).unwrap();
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
#[ignore = "requires CYDER_TEST_REDIS_URL"]
async fn r7_4_redis_external() {
    use crate::service::cache::{
        memory::MemoryCacheBackend, redis::RedisCacheBackend, repository::CacheRepository,
    };
    use bb8::Pool;
    use bb8_redis::RedisConnectionManager;

    let url = std::env::var("CYDER_TEST_REDIS_URL")
        .expect("CYDER_TEST_REDIS_URL must be set for this ignored test");
    let manager = RedisConnectionManager::new(url.as_str()).unwrap();
    let pool = Pool::builder().max_size(2).build(manager).await.unwrap();
    let unique = format!(
        "cyder:test:r74:{}:{}:",
        std::process::id(),
        Utc::now().timestamp_micros()
    );
    let current_prefix = format!("{unique}{CATALOG_CACHE_SCHEMA_PREFIX}");
    let retired_prefix = format!("{unique}{RETIRED_CATALOG_CACHE_SCHEMA_PREFIX}");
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
    let retired: CacheRepository<CacheRateCardTimeline, _> =
        CacheRepository::new(RedisCacheBackend::new(pool.clone(), retired_prefix), None);
    let unrelated: CacheRepository<CacheRateCardTimeline, _> =
        CacheRepository::new(RedisCacheBackend::new(pool.clone(), unrelated_prefix), None);
    let timeline = CacheRateCardTimeline {
        rate_card_id: 50_001,
        state: "ACTIVE".to_string(),
        model_kind: crate::schema::enum_def::ModelKind::Chat,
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
        model_kind: crate::schema::enum_def::ModelKind::Chat,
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
        model_kind: crate::schema::enum_def::ModelKind::Chat,
        billing_mode: crate::schema::enum_def::BillingMode::Metered,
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
    retired.set_positive("retired", &timeline).await.unwrap();
    unrelated.set_positive("kept", &timeline).await.unwrap();
    retired.clear().await.unwrap();
    assert!(retired.get("retired").await.unwrap().is_none());
    assert!(redis.get("kept").await.unwrap().is_some());
    assert!(unrelated.get("kept").await.unwrap().is_some());

    redis.clear().await.unwrap();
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

        let catalog = CatalogService::new(runtime, true).await;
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
        assert_eq!(snapshot.request_patch_variants.len(), 2);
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
