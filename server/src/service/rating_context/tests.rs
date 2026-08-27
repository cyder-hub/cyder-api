use super::*;
use crate::{
    database::{
        TestDatabase,
        provider::{NewProvider, NewUpstreamSource},
    },
    schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
};

async fn seeded_catalog(
    name: &str,
) -> (TestDatabase, CatalogService, RatingDispatchTarget, i64, i64) {
    let database = TestDatabase::new_sqlite_default(name).await;
    let runtime = database.runtime();
    let provider_id = 61_001;
    let source_id = 61_002;
    let provider = crate::database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: "rating-context-provider".to_string(),
            name: "Rating Context Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: source_id,
            provider_id,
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
    .unwrap();
    let model = crate::database::model::ModelRepository::create(
        &runtime,
        provider.id,
        "rating-context-model",
        None,
        ModelKind::Chat,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let card_id = 62_001;
    let first_version_id = 62_101;
    let second_version_id = 62_102;
    database
        .execute_sqlite_batch(format!(
            "INSERT INTO rate_card (
                    id, name, name_key, description, model_kind, currency_code,
                    state, revision, created_at, updated_at
                 ) VALUES (
                    {card_id}, 'Rating context', 'rating context', NULL, 'CHAT', 'USD',
                    'ACTIVE', 0, 1, 1
                 );
                 INSERT INTO rate_card_version (
                    id, rate_card_id, version_number, state, revision, effective_from,
                    created_at, updated_at
                 ) VALUES
                    ({first_version_id}, {card_id}, 1, 'PUBLISHED', 2, 100, 1, 1),
                    ({second_version_id}, {card_id}, 2, 'PUBLISHED', 3, 200, 1, 1);
                 INSERT INTO rate_card_price_band (
                    id, version_id, min_total_input_tokens, created_at, updated_at
                 ) VALUES
                    (62101, {first_version_id}, 0, 1, 1),
                    (62102, {second_version_id}, 0, 1, 1);
                 INSERT INTO rate_card_price_item (
                    id, price_band_id, meter, amount_picos, pricing_quantity,
                    charge_trigger, created_at, updated_at
                 ) VALUES
                    (621001, 62101, 'token.uncached_input', 10, 1000, NULL, 1, 1),
                    (621002, 62102, 'token.uncached_input', 20, 1000, NULL, 1, 1);
                 INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, {card_id}, 7, 1, 1);
                 INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision,
                    cancelled_at, terminated_at, created_at, updated_at
                 ) VALUES
                    (62301, 'Provider promotion', NULL, 'PROVIDER', {provider_id}, NULL,
                     900000, 100, 500, 4, NULL, NULL, 1, 1),
                    (62302, 'Model promotion', NULL, 'MODEL', NULL, {},
                     800000, 200, 400, 5, NULL, NULL, 1, 1);",
            model.id, model.id,
        ))
        .await
        .unwrap();
    let catalog = CatalogService::new(runtime, true).await;
    let cached_model = catalog.get_model_by_id(model.id).await.unwrap().unwrap();
    let target = RatingDispatchTarget {
        provider_id,
        model_id: model.id,
        model_kind: ModelKind::Chat,
        upstream_source_id: source_id,
        rate_card_binding: cached_model.rate_card_binding,
    };
    (
        database,
        catalog,
        target,
        first_version_id,
        second_version_id,
    )
}

#[tokio::test]
async fn memory_catalog_freezes_binding_version_and_model_over_provider_promotion() {
    let (_database, catalog, target, first_version_id, second_version_id) =
        seeded_catalog("rating-context-memory.sqlite").await;

    let before_boundary = resolve_dispatch_rating_context(&catalog, target, 199).await;
    assert!(before_boundary.failure.is_none());
    assert_eq!(before_boundary.valid_until(), Some(200));
    assert_eq!(
        before_boundary
            .at_pricing_time(199)
            .unwrap()
            .snapshot
            .unwrap()
            .pricing_at(),
        199
    );
    assert!(before_boundary.at_pricing_time(200).is_none());
    let before_boundary = before_boundary.snapshot.unwrap();
    assert_eq!(before_boundary.state(), RatingContextState::Resolved);
    assert_eq!(before_boundary.pricing_at(), 199);
    assert_eq!(before_boundary.binding().unwrap().revision(), 7);
    assert_eq!(
        before_boundary.version().unwrap().version_id(),
        first_version_id
    );
    assert_eq!(before_boundary.promotion().unwrap().id(), 62_301);

    let at_boundary = resolve_dispatch_rating_context(&catalog, target, 200).await;
    assert!(at_boundary.failure.is_none());
    assert_eq!(at_boundary.valid_until(), Some(400));
    let at_boundary = at_boundary.snapshot.unwrap();
    assert_eq!(
        at_boundary.version().unwrap().version_id(),
        second_version_id
    );
    assert_eq!(at_boundary.promotion().unwrap().id(), 62_302);
    assert_eq!(
        before_boundary.version().unwrap().version_id(),
        first_version_id,
        "a previously frozen request must not drift across a Version boundary",
    );
    assert_eq!(
        before_boundary.promotion().unwrap().id(),
        62_301,
        "a previously frozen request must not drift across a Promotion boundary",
    );
}

#[tokio::test]
async fn configuration_gaps_are_distinct_from_cache_and_snapshot_failures() {
    let (database, catalog, target, _first_version_id, second_version_id) =
        seeded_catalog("rating-context-fail-open.sqlite").await;

    let missing_binding = resolve_dispatch_rating_context(
        &catalog,
        RatingDispatchTarget {
            rate_card_binding: None,
            ..target
        },
        200,
    )
    .await;
    assert!(missing_binding.failure.is_none());
    assert_eq!(
        missing_binding.snapshot.unwrap().state(),
        RatingContextState::MissingBinding
    );

    let missing_version = resolve_dispatch_rating_context(&catalog, target, 99).await;
    assert!(missing_version.failure.is_none());
    assert_eq!(missing_version.valid_until(), Some(100));
    assert!(missing_version.at_pricing_time(100).is_none());
    let missing_version = missing_version.snapshot.unwrap();
    assert_eq!(
        missing_version.state(),
        RatingContextState::MissingEffectiveVersion
    );
    assert_eq!(missing_version.binding().unwrap().revision(), 7);

    let mut corrupt = catalog
        .get_published_rate_card_version(second_version_id)
        .await
        .unwrap()
        .unwrap()
        .as_ref()
        .clone();
    corrupt.currency_code = "INVALID".to_string();
    catalog
        .invalidate_published_rate_card_version(second_version_id)
        .await
        .unwrap();
    catalog
        .set_published_rate_card_version_for_test(second_version_id, &corrupt)
        .await;
    let bad_cache = resolve_dispatch_rating_context(&catalog, target, 250).await;
    assert_eq!(
        bad_cache.failure,
        Some(RatingContextFailureKind::InvalidRateCardSnapshot)
    );
    assert_eq!(
        bad_cache.snapshot.unwrap().state(),
        RatingContextState::ResolutionFailed
    );

    let broken_catalog = CatalogService::new(database.runtime(), true).await;
    database
        .execute_sqlite_batch("DROP TABLE rate_card_price_item;")
        .await
        .unwrap();
    let store_failure = resolve_dispatch_rating_context(&broken_catalog, target, 250).await;
    assert_eq!(
        store_failure.failure,
        Some(RatingContextFailureKind::RateCardStore)
    );
    assert_eq!(
        store_failure.snapshot.unwrap().state(),
        RatingContextState::ResolutionFailed
    );
}
