use super::*;

#[tokio::test]
async fn native_catalog_retains_all_eighteen_sources_without_generic_mirrors() {
    use cyder_database::provider::{NewProvider, ProviderRepository};
    use cyder_domain::{
        channel::{ChannelConfig, ChannelConfigShape, ChannelType, GenerationApiPolicy},
        enums::ProviderApiKeyMode,
    };
    let database = cyder_database::TestDatabase::new_sqlite_default("catalog-sources.sqlite").await;
    let runtime = database.runtime();
    for (index, channel) in ChannelType::ALL.into_iter().enumerate() {
        let mut config = match channel.definition().config_shape {
            ChannelConfigShape::KnownApiRoot => serde_json::json!({"base_url_override":null}),
            ChannelConfigShape::CompatibleApiRoot => {
                serde_json::json!({"base_url":"https://source.invalid/v1"})
            }
            ChannelConfigShape::DeploymentRoot => {
                serde_json::json!({"base_url":"https://source.invalid/gateway"})
            }
            ChannelConfigShape::VertexDeployment => {
                serde_json::json!({"project":"native-project","location":"us-central1"})
            }
        };
        config["use_proxy"] = serde_json::json!(false);
        config["generation_api_policy"] =
            serde_json::to_value(GenerationApiPolicy::initial(channel)).unwrap();
        ProviderRepository::create(
            &runtime,
            &NewProvider {
                id: index as i64 + 1,
                provider_key: format!("source-{index}"),
                name: channel.as_str().into(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: channel,
                channel_config: ChannelConfig::from_json(channel, &config.to_string()).unwrap(),
            },
        )
        .await
        .unwrap();
    }
    let catalog = CatalogService::new(runtime.clone(), true).await;
    let snapshot = catalog.get_models_catalog().await.unwrap();
    assert_eq!(snapshot.providers.len(), 18);
    for channel in ChannelType::ALL {
        let provider = snapshot
            .providers
            .iter()
            .find(|p| p.channel_type == channel)
            .unwrap();
        provider.channel_config.validate_for(channel).unwrap();
        assert!(Arc::ptr_eq(
            &snapshot,
            &catalog.get_models_catalog().await.unwrap()
        ));
    }
    catalog.reload().await;
    assert_eq!(
        catalog.get_models_catalog().await.unwrap().providers.len(),
        18
    );
    catalog.clear_cache().await;
    assert_eq!(
        catalog.get_models_catalog().await.unwrap().providers.len(),
        18
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn native_catalog_and_credential_load_failures_preserve_closed_publication() {
    let database =
        cyder_database::TestDatabase::new_sqlite_default("catalog-load-failure.sqlite").await;
    let runtime = database.runtime();
    let catalog = CatalogService::new(runtime.clone(), true).await;
    let before = catalog.get_models_catalog().await.unwrap();
    database
        .execute_batch("ALTER TABLE model RENAME TO unavailable_model;")
        .await
        .unwrap();
    catalog.reload().await;
    assert!(catalog.get_models_catalog().await.is_err());
    assert_eq!(catalog.models_catalog_trust_state_for_test().await, "stale");
    database
        .execute_batch("ALTER TABLE unavailable_model RENAME TO model;")
        .await
        .unwrap();
    let recovered = catalog.get_models_catalog().await.unwrap();
    assert!(!Arc::ptr_eq(&before, &recovered));

    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &cyder_database::provider::NewProvider {
            id: 1,
            provider_key: "native".into(),
            name: "Native".into(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
            channel_type: cyder_domain::channel::ChannelType::Openai,
            channel_config: cyder_domain::channel::ChannelConfig::Openai(
                cyder_domain::channel::KnownApiRootConfig::for_channel(
                    cyder_domain::channel::ChannelType::Openai,
                ),
            ),
        },
    )
    .await
    .unwrap();
    assert!(catalog.get_provider_api_keys(1).await.unwrap().is_empty());
    database
        .execute_batch("ALTER TABLE provider_credential RENAME TO unavailable_credential;")
        .await
        .unwrap();
    assert!(catalog.invalidate_provider_api_keys(1).await.is_err());
    database
        .execute_batch("ALTER TABLE unavailable_credential RENAME TO provider_credential;")
        .await
        .unwrap();
    assert!(catalog.get_provider_api_keys(1).await.is_err());
    catalog.invalidate_provider_api_keys(1).await.unwrap();
    assert!(catalog.get_provider_api_keys(1).await.unwrap().is_empty());
    runtime.close_and_drain().await;
}

#[test]
fn cache_backend_status_reports_memory_without_redis_configuration() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Memory, false, false, false);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert!(status.fallback_reason.is_none());
}

#[tokio::test]
async fn models_catalog_reload_retains_current_billing_profiles() {
    let database =
        cyder_database::TestDatabase::new_sqlite_default("models-catalog-billing-profiles.sqlite")
            .await;
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at)
             VALUES(1,2,'deepseek','DeepSeek',0,1,1);
             INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
             VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK','{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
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
async fn native_rate_timeline_and_published_snapshot_read_actual_json() {
    use cyder_database::catalog::rate_card::RateCardPricingRepository as Rates;
    use cyder_domain::{
        cost::rate_card::{
            ChargeTrigger, CurrencyCode, PriceBand, PriceItem, PriceProfile, PriceSelector,
            PricingPayload, RateCardAggregate, RateCardRoot, RateCardVersion, TierMode, UnitPrice,
            ValidatedPricingPayload,
        },
        model::BillingScene,
    };
    let now = chrono::Utc::now().timestamp_millis();
    let db = cyder_database::TestDatabase::new_sqlite_default("native-price-cache.sqlite").await;
    let rt = db.runtime();
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector: PriceSelector::RequestCount,
                        unit_price: UnitPrice::Flat {
                            amount_picos: 9_007_199_254_740_993,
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
    let initial = RateCardAggregate {
        root: RateCardRoot {
            id: 10,
            name_key: "current".into(),
            name: "Current".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersion {
            id: 9000,
            rate_card_id: 10,
            effective_from: 100,
            pricing_payload: pricing.canonical().into(),
            schedule_id: None,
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
    assert_eq!(
        (*published).clone().try_into_rating_snapshot().unwrap(),
        pricing
    );
    let mut forged = (*published).clone();
    forged.schedule_id = Some(99);
    assert!(forged.try_into_rating_snapshot().is_err());
    let mut obsolete = (*published).clone();
    obsolete.pricing_payload = "{}".into();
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
