use super::{CatalogService, select_catalog_cache_backend_status};
use crate::config::CacheBackendType;
use crate::service::cache::repository::FailingCacheRepository;
use cyder_database::provider::{
    BootstrapProviderInput, NewProviderApiKey, ProviderApiKeyRepository, ProviderRepository,
    ProviderVersionedRepository,
};
use cyder_database::rate_card::{PricingAdjustmentWriter, RateCardV1Repository, RateCardV1Writer};
use cyder_database::{StoredSecretEnvelope, TestDatabase};
use cyder_domain::channel::{
    CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
    KnownApiRootConfig,
};
use cyder_domain::cost::rate_card::{
    CurrencyCode, PRICING_SCHEMA_VERSION, PriceBandV1, PriceItemV1, PriceProfileV1,
    PricingAdjustmentV1, PricingPayloadV1, RateCardRootV1, ValidatedPricingPayloadV1,
};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode};
use cyder_domain::provider::ProviderVersionDraft;
use cyder_domain::usage::UsageMeter;
use std::sync::Arc;

#[test]
fn catalog_backend_selection_is_explicit_about_redis_fallback() {
    let forced = select_catalog_cache_backend_status(CacheBackendType::Redis, true, true, true);
    assert_eq!(forced.effective_backend, CacheBackendType::Memory);
    assert_eq!(forced.fallback_reason.as_deref(), Some("test_isolation"));

    let unavailable =
        select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, false);
    assert_eq!(unavailable.effective_backend, CacheBackendType::Memory);
    assert_eq!(
        unavailable.fallback_reason.as_deref(),
        Some("redis_unavailable")
    );

    let available = select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, true);
    assert_eq!(available.effective_backend, CacheBackendType::Redis);
    assert!(available.fallback_reason.is_none());
}

#[test]
fn catalog_cache_namespace_reads_only_r103_and_retires_pre_policy_entries() {
    assert_eq!(super::CATALOG_CACHE_SCHEMA_PREFIX, "r103:");
    assert!(
        super::RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r101:"),
        "pre-policy bincode entries must remain cleanup-only"
    );
    assert!(
        super::RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r53:"),
        "the old r53 namespace must be cleanup-only"
    );
    assert!(!super::RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES.contains(&"r103:"));
}

async fn seed_model(database: &TestDatabase) -> i64 {
    ProviderRepository::bootstrap(
        database,
        &BootstrapProviderInput {
            provider_id: 6_101,
            provider_key: "catalog-provider".to_string(),
            name: "Catalog Provider".to_string(),
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://catalog.example.com/v1".to_string()),
                use_proxy: false,
            }),
            credential_form: ChannelCredentialForm::ApiKey,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential_id: 6_102,
            credential_description: None,
            key_prefix: "test".to_string(),
            key_last4: "test".to_string(),
            encrypted_secret: StoredSecretEnvelope::new(vec![1, 2], vec![3; 24], 1, "a".repeat(64)),
            secret_hmac: "b".repeat(64),
            model_name: "catalog-model".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: BillingMode::Free,
        },
    )
    .await
    .unwrap()
    .created_model
    .id
}

fn pricing() -> ValidatedPricingPayloadV1 {
    ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemV1 {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos: 3_000,
                        pricing_quantity: 1_000,
                        charge_trigger: None,
                    }],
                },
                tiers: Vec::new(),
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

#[tokio::test]
async fn rate_card_cache_resolves_terminal_v1_payload_at_half_open_bound_boundary() {
    let database = TestDatabase::new_sqlite_default("catalog-rate-card-v1.sqlite").await;
    let runtime = database.runtime();
    let root = RateCardRootV1 {
        id: 6_201,
        name_key: "catalog-usd".to_string(),
        name: "Catalog USD".to_string(),
        description: None,
        model_kind: ModelKind::Chat,
        currency_code: CurrencyCode::parse("USD").unwrap(),
        archived_at: None,
        revision: 0,
        created_at: 100,
        updated_at: 100,
    };
    RateCardV1Writer::create_root(&runtime, root).await.unwrap();
    let aggregate = RateCardV1Repository::get(&runtime, 6_201).await.unwrap();
    let plan = aggregate
        .plan_version(0, 6_202, 100, pricing(), 100)
        .unwrap();
    RateCardV1Writer::create_version(&runtime, 6_201, plan)
        .await
        .unwrap();

    let catalog = CatalogService::new(runtime, true).await;
    let selected = catalog
        .resolve_published_rate_card_version(6_201, 100)
        .await
        .unwrap();
    assert_eq!(selected.version_id, 6_202);
    assert_eq!(selected.pricing_schema_version, PRICING_SCHEMA_VERSION);
    assert_eq!(
        (*selected)
            .clone()
            .try_into_rating_snapshot()
            .unwrap()
            .pricing(),
        pricing().payload()
    );
    assert!(
        catalog
            .resolve_published_rate_card_version(6_201, 99)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn pricing_adjustment_cache_invalidates_and_reloads_terminal_model_timeline() {
    let database = TestDatabase::new_sqlite_default("catalog-adjustment-v1.sqlite").await;
    let model_id = seed_model(&database).await;
    PricingAdjustmentWriter::create(
        &database,
        PricingAdjustmentV1 {
            id: 6_301,
            model_id,
            name: "Launch".to_string(),
            description: None,
            factor_ppm: 800_000,
            starts_at: 100,
            ends_at: 200,
            stopped_at: None,
            created_at: 50,
        },
    )
    .await
    .unwrap();
    let catalog = CatalogService::new(database.runtime(), true).await;
    let resolved = catalog
        .resolve_effective_pricing_adjustment(model_id, 150)
        .await
        .unwrap();
    let winner = resolved.winner.unwrap();
    assert_eq!(winner.id(), 6_301);
    assert_eq!(resolved.next_change_at, Some(200));

    PricingAdjustmentWriter::stop(&database, 6_301, 175)
        .await
        .unwrap();
    catalog
        .invalidate_pricing_adjustment_timeline(model_id)
        .await
        .unwrap();
    assert!(
        catalog
            .resolve_effective_pricing_adjustment(model_id, 180)
            .await
            .unwrap()
            .winner
            .is_none()
    );
}

#[tokio::test]
async fn timeline_cache_failure_degrades_to_database_resolution() {
    let database =
        TestDatabase::new_sqlite_default("catalog-adjustment-cache-failure.sqlite").await;
    let model_id = seed_model(&database).await;
    PricingAdjustmentWriter::create(
        &database,
        PricingAdjustmentV1 {
            id: 6_401,
            model_id,
            name: "Database fallback".to_string(),
            description: None,
            factor_ppm: 900_000,
            starts_at: 10,
            ends_at: 20,
            stopped_at: None,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let mut catalog = CatalogService::new(database.runtime(), true).await;
    catalog.set_pricing_adjustment_timeline_cache_for_test(Arc::new(FailingCacheRepository));
    let resolved = catalog
        .resolve_effective_pricing_adjustment(model_id, 15)
        .await
        .unwrap();
    assert_eq!(resolved.winner.unwrap().id(), 6_401);
}

#[tokio::test]
async fn catalog_and_credential_fences_publish_future_snapshots_without_mutating_inflight_arcs() {
    let database = TestDatabase::new_sqlite_default("catalog-channel-fences.sqlite").await;
    seed_model(&database).await;
    let catalog = CatalogService::new(database.runtime(), true).await;
    catalog.reload().await;

    let in_flight_catalog = catalog.get_models_catalog().await.unwrap();
    assert_eq!(in_flight_catalog.providers[0].name, "Catalog Provider");
    let fence = catalog.begin_models_catalog_mutation().await;
    assert!(catalog.trusted_models_catalog_snapshot().await.is_err());
    let before = ProviderVersionedRepository::get(&database, 6_101)
        .await
        .unwrap();
    ProviderVersionedRepository::update_provider(
        &database,
        6_101,
        before.root.revision,
        6_103,
        before.root.updated_at.saturating_add(1),
        ProviderVersionDraft {
            name: "Catalog Provider Edited".to_string(),
            is_enabled: before.current.is_enabled,
            credential_selection_mode: before.current.credential_selection_mode,
            channel_type: before.current.channel_type,
            config_structure_version: before.current.config_structure_version,
            channel_config: before.current.channel_config,
        },
        before.root.balance_query_config,
    )
    .await
    .unwrap();
    catalog
        .finish_models_catalog_mutation_committed(
            fence,
            super::ModelsCatalogCommittedResource::new("provider", 6_101, Some(1)),
        )
        .await
        .unwrap();
    let future_catalog = catalog.get_models_catalog().await.unwrap();
    assert_eq!(future_catalog.providers[0].name, "Catalog Provider Edited");
    assert_eq!(in_flight_catalog.providers[0].name, "Catalog Provider");
    assert!(!Arc::ptr_eq(&in_flight_catalog, &future_catalog));

    let in_flight_credentials = catalog.get_provider_api_keys(6_101).await.unwrap();
    ProviderApiKeyRepository::insert(
        &database,
        &NewProviderApiKey {
            id: 6_104,
            provider_id: 6_101,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("rotated".to_string()),
            key_prefix: "next".to_string(),
            key_last4: "next".to_string(),
            encrypted_secret: StoredSecretEnvelope::new(vec![4, 5], vec![6; 24], 1, "c".repeat(64)),
            secret_hmac: "d".repeat(64),
            is_enabled: true,
            created_at: 2,
            updated_at: 2,
        },
    )
    .await
    .unwrap();
    catalog.invalidate_provider_api_keys(6_101).await.unwrap();
    let future_credentials = catalog.get_provider_api_keys(6_101).await.unwrap();
    assert_eq!(in_flight_credentials.len(), 1);
    assert_eq!(future_credentials.len(), 2);
    assert!(!Arc::ptr_eq(&in_flight_credentials, &future_credentials));
}
