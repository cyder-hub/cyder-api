use super::*;

fn r105_r109_cache_providers() -> Vec<CacheProvider> {
    use cyder_domain::{
        channel::{
            CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, DeploymentRootConfig,
            GenerationApiPolicy, KnownApiRootConfig,
        },
        enums::ProviderApiKeyMode,
    };
    [ChannelType::Xai, ChannelType::NewApi]
        .into_iter()
        .enumerate()
        .map(|(index, channel_type)| CacheProvider {
            id: index as i64 + 1,
            version_id: index as i64 + 11,
            provider_key: channel_type.as_str().to_lowercase(),
            name: channel_type.as_str().to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            channel_type,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: match channel_type {
                ChannelType::Xai => {
                    ChannelConfig::Xai(KnownApiRootConfig::for_channel(channel_type))
                }
                ChannelType::NewApi => ChannelConfig::NewApi(DeploymentRootConfig {
                    base_url: "https://new.example/gateway".into(),
                    use_proxy: true,
                    generation_api_policy: GenerationApiPolicy::initial(channel_type),
                }),
                _ => unreachable!(),
            },
            is_enabled: true,
        })
        .collect()
}

#[tokio::test]
async fn r105_r109_memory_catalog_round_trips_new_channel_types() {
    use crate::service::cache::{CacheBackend, types::CacheEntry};
    let cache = MemoryCacheBackend::<CacheProvider>::new();
    for provider in r105_r109_cache_providers() {
        let key = provider.provider_key.clone();
        cache
            .set(
                &key,
                Arc::new(CacheEntry::Positive(Arc::new(provider.clone()))),
                None,
            )
            .await
            .unwrap();
        let restored = cache.get(&key).await.unwrap().unwrap();
        assert_eq!(restored.as_ref(), &CacheEntry::Positive(Arc::new(provider)));
    }
}

#[test]
fn cache_backend_status_reports_memory_without_redis_configuration() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Memory, false, false, false);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert!(status.fallback_reason.is_none());
}

#[tokio::test]
async fn models_catalog_reload_retains_current_billing_profiles() {
    let database = cyder_database::TestDatabase::new_sqlite_default(
        "r102-models-catalog-billing-profiles.sqlite",
    )
    .await;
    database.upgrade_to_current_boundary_for_test().unwrap();
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at)
             VALUES(1,2,'deepseek','DeepSeek',0,1,1);
             INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
             VALUES(10,1,11,'deepseek-flash',0,1,1);
             INSERT INTO model_version_capability(model_version_id,capability)
             VALUES(11,'CONVERSATION');
             INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
             VALUES(11,10,1,'deepseek-flash','deepseek-flash',TRUE,TRUE,1);
             INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
             VALUES(30,10,'CONVERSATION',31,1,1,2);
             INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,created_at)
             VALUES(31,30,10,'COST_ONLY',2);
             COMMIT;",
        )
        .await
        .unwrap();

    let catalog = CatalogService::new(database.runtime(), true).await;
    let snapshot = catalog
        .load_models_catalog()
        .await
        .expect("a runtime catalog reload should include billing profiles");
    let model = snapshot
        .models
        .iter()
        .find(|model| model.id == 10)
        .expect("fixture model should be present");
    let profile = model
        .billing_profile(cyder_domain::model::BillingScene::Conversation)
        .expect("the current Conversation billing profile must survive catalog reload");
    assert_eq!(profile.profile_id, 30);
    assert_eq!(profile.profile_version_id, 31);
    assert_eq!(
        profile.accounting_mode,
        cyder_domain::cost::accounting::AccountingMode::CostOnly
    );

    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn api_key_snapshot_fences_fail_closed_and_acquire_in_stable_hash_order() {
    let database =
        cyder_database::TestDatabase::new_sqlite_default("key-snapshot-fence.sqlite").await;
    let catalog = CatalogService::new(database.runtime(), true).await;
    let fences = catalog
        .begin_api_key_snapshot_mutations(vec![
            ApiKeySnapshotMutationTarget {
                api_key_id: 20,
                api_key_hash: "hash-b".into(),
            },
            ApiKeySnapshotMutationTarget {
                api_key_id: 10,
                api_key_hash: "hash-a".into(),
            },
        ])
        .await
        .unwrap();
    assert_eq!(
        catalog.drain_api_key_snapshot_fence_order_for_test(),
        [10, 20]
    );
    for hash in ["hash-a", "hash-b"] {
        let error = catalog
            .ensure_api_key_snapshot_trusted(hash)
            .await
            .expect_err("an active Key snapshot mutation must fail closed");
        assert!(error.to_string().contains("mutation_in_progress"));
    }
    catalog.finish_api_key_snapshot_mutations_noop(fences).await;
    for hash in ["hash-a", "hash-b"] {
        catalog
            .ensure_api_key_snapshot_trusted(hash)
            .await
            .expect("a released no-op fence restores the prior trusted state");
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn redis_catalog_schema_prefix_isolated_restart_and_retired_namespace_contract() {
    use crate::service::{
        cache::{CacheBackend, redis::RedisCacheBackend, types::CacheEntry},
        redis::RedisPool,
    };
    use bb8_redis::{RedisConnectionManager, bb8::Pool};

    assert_eq!(CATALOG_CACHE_SCHEMA_PREFIX, "price_v4:");
    assert!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"provider_credential_revision:"));
    assert!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"user_group_access:"));
    assert!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"home_usage_accounting:"));
    assert!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r10509:"));
    assert!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r10407:"));
    assert!(
        RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r10608:"),
        "the R10.6/R10.8 prefix must be retired so old bincode is never read as a new structure"
    );
    assert!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r102:"));
    assert!(!RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&CATALOG_CACHE_SCHEMA_PREFIX));
    let Ok(url) = std::env::var("CYDER_TEST_REDIS_URL") else {
        println!("skipping catalog Redis namespace test: CYDER_TEST_REDIS_URL is not set");
        return;
    };
    let manager = RedisConnectionManager::new(url).expect("valid dedicated Redis URL");
    let pool: RedisPool = Pool::builder()
        .max_size(2)
        .build(manager)
        .await
        .expect("dedicated Redis pool");
    let run = format!(
        "cyder-test:{}:{}:",
        std::process::id(),
        crate::service::id_generator::generate_id()
    );
    let current_prefix = format!("{run}{CATALOG_CACHE_SCHEMA_PREFIX}");
    let current = RedisCacheBackend::<Vec<String>>::new(pool.clone(), current_prefix.clone());
    let key = "models";
    // Every retired namespace must stay unreadable from the current one,
    // including the R10.6/R10.8 prefix whose bincode shape this increment
    // changed by adding channel types.
    let mut retired_backends = Vec::new();
    for prefix in [
        "provider_credential_revision:",
        "r10407:",
        "r10608:",
        "r102:",
        "user_group_access:",
    ] {
        assert!(
            RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&prefix),
            "{prefix} must be retired"
        );
        let retired = RedisCacheBackend::<Vec<String>>::new(pool.clone(), format!("{run}{prefix}"));
        retired
            .set(
                key,
                Arc::new(CacheEntry::Positive(Arc::new(vec!["stale".into()]))),
                None,
            )
            .await
            .unwrap();
        assert!(
            current.get(key).await.unwrap().is_none(),
            "the current namespace must never read {prefix}"
        );
        retired_backends.push(retired);
    }
    current
        .set(
            key,
            Arc::new(CacheEntry::Positive(Arc::new(vec!["current".into()]))),
            None,
        )
        .await
        .unwrap();

    let provider_cache =
        RedisCacheBackend::<CacheProvider>::new(pool.clone(), current_prefix.clone());
    for provider in r105_r109_cache_providers() {
        let key = provider.provider_key.clone();
        provider_cache
            .set(
                &key,
                Arc::new(CacheEntry::Positive(Arc::new(provider.clone()))),
                None,
            )
            .await
            .unwrap();
        let restarted_provider_cache =
            RedisCacheBackend::<CacheProvider>::new(pool.clone(), current_prefix.clone());
        assert_eq!(
            restarted_provider_cache
                .get(&key)
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &CacheEntry::Positive(Arc::new(provider))
        );
    }
    let unrelated = RedisCacheBackend::<Vec<String>>::new(pool.clone(), format!("{run}unrelated:"));
    unrelated
        .set(
            key,
            Arc::new(CacheEntry::Positive(Arc::new(vec!["keep".into()]))),
            None,
        )
        .await
        .unwrap();
    let restarted = RedisCacheBackend::<Vec<String>>::new(pool, current_prefix);
    let restored = restarted.get(key).await.unwrap().unwrap();
    assert_eq!(
        restored.as_ref(),
        &CacheEntry::Positive(Arc::new(vec!["current".into()]))
    );
    for retired in retired_backends {
        retired.clear().await.unwrap();
        assert!(retired.get(key).await.unwrap().is_none());
    }
    // Clearing a retired namespace must not remove the current entry.
    assert!(restarted.get(key).await.unwrap().is_some());
    restarted.clear().await.unwrap();
    assert!(unrelated.get(key).await.unwrap().is_some());
    unrelated.clear().await.unwrap();
}

#[tokio::test]
async fn current_v4_rate_timeline_and_published_snapshot_read_actual_json() {
    use cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository as Rates;
    use cyder_domain::{
        cost::rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::*,
        },
        model::BillingScene,
    };
    let now = chrono::Utc::now().timestamp_millis();
    let db = cyder_database::TestDatabase::new_sqlite_phase1_for_test(
        "current-v4-price-cache.sqlite",
        now,
    )
    .await;
    let rt = db.runtime();
    let pricing = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 9_007_199_254_740_993,
                            pricing_quantity: 1,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let initial = RateCardAggregateV4 {
        root: RateCardRootV4 {
            id: 10,
            name_key: "current".into(),
            name: "Current".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            revision: 0,
            archived_at: None,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersionV4 {
            id: 9000,
            rate_card_id: 10,
            effective_from: 100,
            pricing_schema_version: 4,
            pricing_payload: pricing.canonical().into(),
            schedule_id: None,
            payload_hash: pricing.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        }],
    };
    Rates::insert_with_initial_version(&rt, initial.clone(), now)
        .await
        .unwrap();
    let plan = initial
        .plan_version(0, 100, now + 600_000, pricing.clone(), now)
        .unwrap();
    Rates::commit_version(&rt, 10, plan, now).await.unwrap();
    let catalog = CatalogService::new(rt.clone(), true).await;
    let timeline = catalog.get_rate_card_timeline(10).await.unwrap().unwrap();
    assert_eq!(timeline.resolve(now).unwrap().version_id, 9000);
    assert_eq!(timeline.resolve(now + 600_000).unwrap().version_id, 100);
    let published = catalog
        .get_published_rate_card_version(100)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(published.pricing_schema_version, 4);
    assert_eq!(
        (*published).clone().try_into_rating_snapshot().unwrap(),
        pricing
    );
    let mut forged = (*published).clone();
    forged.schedule_id = Some(99);
    assert!(forged.try_into_rating_snapshot().is_err());
    let mut obsolete = (*published).clone();
    obsolete.pricing_schema_version = 3;
    assert!(obsolete.try_into_rating_snapshot().is_err());
    assert!(
        catalog
            .get_published_rate_card_version(99999)
            .await
            .unwrap()
            .is_none()
    );
    let current = Rates::get(&rt, 10, now).await.unwrap();
    Rates::cancel_version(
        &rt,
        10,
        current
            .plan_cancel(1, 100, now + 1, "superseded".into())
            .unwrap(),
    )
    .await
    .unwrap();
    catalog
        .invalidate_rate_card_version_change(10, 100)
        .await
        .unwrap();
    let timeline = catalog.get_rate_card_timeline(10).await.unwrap().unwrap();
    assert_eq!(timeline.resolve(now + 600_000).unwrap().version_id, 9000);
    assert!(
        catalog
            .get_published_rate_card_version(100)
            .await
            .unwrap()
            .is_none()
    );
    rt.close_and_drain().await;
}
