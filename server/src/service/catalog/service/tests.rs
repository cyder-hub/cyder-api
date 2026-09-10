use super::{CatalogService, select_catalog_cache_backend_status};
use crate::config::CacheBackendType;
use crate::service::cache::repository::FailingCacheRepository;
use cyder_database::TestDatabase;
use cyder_database::model::ModelRepository;
use cyder_database::provider::{NewProvider, NewUpstreamSource, ProviderRepository};
use cyder_database::rate_card::{PricingAdjustmentWriter, RateCardV1Repository, RateCardV1Writer};
use cyder_domain::cost::rate_card::{
    CurrencyCode, PRICING_SCHEMA_VERSION, PriceBandV1, PriceItemV1, PriceProfileV1,
    PricingAdjustmentV1, PricingPayloadV1, RateCardRootV1, ValidatedPricingPayloadV1,
};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode, UpstreamProfileType};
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

async fn seed_model(database: &TestDatabase) -> i64 {
    ProviderRepository::create(
        database,
        &NewProvider {
            id: 6_101,
            provider_key: "catalog-provider".to_string(),
            name: "Catalog Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: 6_102,
            provider_id: 6_101,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://catalog.example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .unwrap();
    ModelRepository::create(
        database,
        6_101,
        "catalog-model",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap()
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
