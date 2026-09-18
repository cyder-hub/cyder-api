use super::*;
use {
    cyder_database::{
        TestDatabase,
        model::{ModelVersionedRepository, ModelVersionedWriter},
        provider::NewProvider,
        rate_card::{PricingAdjustmentWriter, RateCardV1Writer},
    },
    cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, CHANNEL_RULES_VERSION,
            ChannelApiId, ChannelApiIdentity, ChannelConfig, ChannelType, FrozenChannelApiIdentity,
            FrozenChannelApiIdentityInput, KnownApiRootConfig,
        },
        cost::rate_card::{
            CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingAdjustmentV1,
            PricingPayloadV1, RateCardRootV1, RateCardVersionPlanV1, RateCardVersionV1,
            ValidatedPricingPayloadV1,
        },
        enums::ProviderApiKeyMode,
        usage::UsageMeter,
    },
};

fn pricing(amount_picos: i64) -> ValidatedPricingPayloadV1 {
    ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemV1 {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos,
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

async fn seeded_catalog(
    name: &str,
) -> (TestDatabase, CatalogService, RatingDispatchTarget, i64, i64) {
    let database = TestDatabase::new_sqlite_default(name).await;
    let runtime = database.runtime();
    let provider_id = 61_001;
    let provider = cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: "rating-context-provider".to_string(),
            name: "Rating Context Provider".to_string(),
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
                base_url_override: Some("https://api.example.com/v1".to_string()),
                use_proxy: false,
            }),
        },
    )
    .await
    .unwrap();
    let model = cyder_database::model::ModelRepository::create(
        &runtime,
        provider.id,
        "rating-context-model",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let card_id = 62_001;
    let first_version_id = 62_101;
    let second_version_id = 62_102;
    RateCardV1Writer::create_root(
        &runtime,
        RateCardRootV1 {
            id: card_id,
            name_key: "rating context".into(),
            name: "Rating context".into(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
    )
    .await
    .unwrap();
    for (version_id, version_no, effective_from, amount_picos) in [
        (first_version_id, 1, 100, 10),
        (second_version_id, 2, 200, 20),
    ] {
        let pricing = pricing(amount_picos);
        RateCardV1Writer::create_version(
            &runtime,
            card_id,
            RateCardVersionPlanV1::Create {
                expected_revision: version_no - 1,
                new_revision: version_no,
                version: RateCardVersionV1 {
                    id: version_id,
                    rate_card_id: card_id,
                    version_no,
                    effective_from,
                    pricing_schema_version: 1,
                    pricing_payload: pricing.canonical().into(),
                    payload_hash: pricing.digest(),
                    cancelled_at: None,
                    cancellation_reason: None,
                    created_at: effective_from,
                },
            },
        )
        .await
        .unwrap();
    }
    let model_aggregate = ModelVersionedRepository::get(&runtime, model.id)
        .await
        .unwrap();
    let governance = model_aggregate
        .plan_governance_update(
            model_aggregate.root.revision,
            cyder_domain::enums::BillingMode::Metered,
            Some(card_id),
        )
        .unwrap();
    ModelVersionedWriter::commit_governance(
        &runtime,
        model.id,
        governance,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    for (id, factor_ppm, starts_at, ends_at) in
        [(62_301, 900_000, 100, 200), (62_302, 800_000, 200, 400)]
    {
        PricingAdjustmentWriter::create(
            &runtime,
            PricingAdjustmentV1 {
                id,
                model_id: model.id,
                name: format!("Adjustment {id}"),
                description: None,
                factor_ppm,
                starts_at,
                ends_at,
                stopped_at: None,
                created_at: starts_at,
            },
        )
        .await
        .unwrap();
    }
    let catalog = CatalogService::new(runtime, true).await;
    let cached_model = catalog.get_model_by_id(model.id).await.unwrap().unwrap();
    let target = RatingDispatchTarget {
        channel_api: FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id,
            provider_version_id: provider.current_version_id,
            model_id: model.id,
            model_version_id: cached_model.version_id,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .expect("rating fixture channel identity should be valid"),
        model_kind: ModelKind::Chat,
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
async fn memory_catalog_freezes_binding_version_and_pricing_adjustment() {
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
    assert_eq!(before_boundary.binding().unwrap().revision(), 1);
    assert_eq!(
        before_boundary.version().unwrap().version_id(),
        first_version_id
    );
    assert_eq!(before_boundary.adjustment().unwrap().id(), 62_301);

    let at_boundary = resolve_dispatch_rating_context(&catalog, target, 200).await;
    assert!(at_boundary.failure.is_none());
    assert_eq!(at_boundary.valid_until(), Some(400));
    let at_boundary = at_boundary.snapshot.unwrap();
    assert_eq!(
        at_boundary.version().unwrap().version_id(),
        second_version_id
    );
    assert_eq!(at_boundary.adjustment().unwrap().id(), 62_302);
    assert_eq!(
        before_boundary.version().unwrap().version_id(),
        first_version_id,
        "a previously frozen request must not drift across a Version boundary",
    );
    assert_eq!(
        before_boundary.adjustment().unwrap().id(),
        62_301,
        "a previously frozen request must not drift across a Pricing Adjustment boundary",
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
    assert_eq!(missing_version.binding().unwrap().revision(), 1);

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
        .execute_sqlite_batch("DROP TABLE rate_card_version;")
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
