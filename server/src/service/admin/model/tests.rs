use std::sync::Arc;

use super::*;
use crate::service::cache::repository::FailingCacheRepository;
use crate::service::cache::{
    repository::{InjectedCacheOperation, SwitchableCacheRepository},
    types::CacheModelsCatalog,
};
use crate::service::catalog::CatalogService;
use cyder_database::TestDatabase;
use cyder_database::provider::{NewProvider, NewUpstreamSource};
use cyder_database::rate_card::{CreateEmptyRateCardInput, RateCardRepository};
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_domain::cost::rate_card::{
    CardState, CurrencyCode, RateCardConfigCandidate, RateCardListFilter, VersionState,
    validate_card_metadata,
};
use cyder_domain::enums::{
    ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
};
use cyder_domain::logical_model::CreateLogicalModelInput;
use cyder_domain::model::{ModelSourceBindingInput, ModelSourceConfig};
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};

use super::super::rate_card::{RateCardAdminService, ReplaceRateCardDraftCommand};

#[test]
fn manager_model_billing_readiness_is_server_owned_and_closed() {
    assert_eq!(
        project_model_billing_readiness(BillingMode::Free, false, false),
        ModelBillingReadiness::Free
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Free, true, true),
        ModelBillingReadiness::Free
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, false, true),
        ModelBillingReadiness::RateCardNotReady
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, true, false),
        ModelBillingReadiness::FxNotReady
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, true, true),
        ModelBillingReadiness::MeteredReady
    );
    assert_eq!(
        serde_json::to_value(ModelBillingReadiness::Free).unwrap(),
        serde_json::json!("FREE")
    );
    assert_eq!(
        serde_json::to_value(ModelBillingReadiness::MeteredReady).unwrap(),
        serde_json::json!("METERED_READY")
    );
    assert_eq!(
        serde_json::to_value(ModelBillingReadiness::RateCardNotReady).unwrap(),
        serde_json::json!("RATE_CARD_NOT_READY")
    );
    assert_eq!(
        serde_json::to_value(ModelBillingReadiness::FxNotReady).unwrap(),
        serde_json::json!("FX_NOT_READY")
    );
}

#[test]
fn binding_model_preflight_preserves_database_failures() {
    assert!(matches!(
        map_binding_model_load_error(
            41,
            PersistenceError::ParamInvalid(Some("Model with id 41 not found".to_string())),
        ),
        RateCardAdminError::Lifecycle(RateCardLifecycleError::NotFound(
            RateCardMissingTarget::Model(41)
        ))
    ));

    let error = map_binding_model_load_error(
        41,
        PersistenceError::DatabaseFatal(Some("pool timed out".to_string())),
    );
    match error {
        RateCardAdminError::Database { operation, message } => {
            assert_eq!(operation, "load Model for Rate Card binding");
            assert!(message.contains("pool timed out"));
        }
        error => panic!("database failure was misclassified: {error:?}"),
    }
}

fn provider_input() -> NewProvider {
    NewProvider {
        id: 8101,
        provider_key: "admin-provider".to_string(),
        name: "Admin Provider".to_string(),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
        provider_api_key_mode: ProviderApiKeyMode::Queue,
    }
}

fn source_input() -> NewUpstreamSource {
    NewUpstreamSource {
        id: 8102,
        provider_id: 8101,
        profile_type: UpstreamProfileType::Openai,
        base_url: "https://admin.example.com/v1".to_string(),
        use_proxy: false,
        is_enabled: true,
        is_default: true,
        created_at: 1,
        updated_at: 1,
        ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
    }
}

fn explicit_config() -> ModelSourceConfig {
    ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
        source_id: 8102,
        is_default: true,
    }])
}

async fn apply_source_config(
    service: &ModelAdminService,
    model_id: i64,
    config: ModelSourceConfig,
) -> Result<ModelSourceConfig, ModelAdminError> {
    let preview = service
        .preview_model_source_config_replacement(model_id, config.clone())
        .await?;
    service
        .apply_model_source_config_replacement(
            model_id,
            config,
            preview.public_name_impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
}

async fn seed_admin_model_rate_card_binding(
    database: &TestDatabase,
    card_id: i64,
    draft_id: i64,
) -> Model {
    let runtime = database.runtime();
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &provider_input(),
        &source_input(),
    )
    .await
    .unwrap();
    let model = cyder_database::model::ModelRepository::create(
        &runtime,
        8101,
        "rate-card-bound-model",
        None,
        cyder_domain::enums::ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::create_empty(
        &runtime,
        CreateEmptyRateCardInput {
            rate_card_id: card_id,
            draft_version_id: draft_id,
            metadata: validate_card_metadata("Admin model cleanup", None).unwrap(),
            model_kind: cyder_domain::enums::ModelKind::Chat,
            currency: CurrencyCode::parse("USD").unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    database
        .execute_sqlite_batch(format!(
            "INSERT INTO model_rate_card_binding (
                model_id, rate_card_id, revision, created_at, updated_at
             ) VALUES ({}, {card_id}, 0, 1, 1);",
            model.id
        ))
        .await
        .unwrap();
    model
}

#[tokio::test]
async fn admin_model_source_config_is_atomic_and_core_update_preserves_it() {
    let db = TestDatabase::new_sqlite_default("admin-model-source-config.sqlite").await;
    let database = db.runtime();
    (async {
        cyder_database::provider::ProviderRepository::create(
            &database,
            &provider_input(),
            &source_input(),
        )
        .await
        .expect("provider should seed");
        let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ModelAdminService::new(Arc::clone(&runner));

        let model = service
            .create_model_with_source_config(
                CreateModelInput {
                    provider_id: 8101,
                    model_name: "admin-model".to_string(),
                    real_model_name: None,
                    model_kind: cyder_domain::enums::ModelKind::Chat,
                    billing_mode: cyder_domain::enums::BillingMode::Metered,
                    is_enabled: true,
                },
                Some(explicit_config()),
            )
            .await
            .expect("model create should commit with source config");
        assert_eq!(
            service
                .get_model_source_config(model.id)
                .await
                .expect("source config should load"),
            explicit_config()
        );
        let cached_before = catalog
            .get_model_by_id(model.id)
            .await
            .expect("model cache should load")
            .expect("created model should be cacheable");
        assert_eq!(
            cached_before.source_selection_mode, "EXPLICIT",
            "cache should include the committed source mode"
        );

        service
            .update_model(
                model.id,
                UpdateModelInput {
                    model_name: "admin-model-renamed".to_string(),
                    real_model_name: None,
                    billing_mode: cyder_domain::enums::BillingMode::Metered,
                    is_enabled: true,
                    is_direct_access_enabled: true,
                },
            )
            .await
            .expect("core update should commit");
        assert_eq!(
            service
                .get_model_source_config(model.id)
                .await
                .expect("source config should remain"),
            explicit_config()
        );

        apply_source_config(&service, model.id, ModelSourceConfig::inherit_all())
            .await
            .expect("source config replacement should commit");
        let cached_after = catalog
            .get_model_by_id(model.id)
            .await
            .expect("invalidated model cache should reload")
            .expect("model should remain cacheable");
        assert_eq!(
            cached_after.source_selection_mode, "INHERIT_ALL",
            "source config replacement must invalidate the model snapshot"
        );
        assert_eq!(
            service
                .get_model_source_config(model.id)
                .await
                .expect("replaced config should load"),
            ModelSourceConfig::inherit_all()
        );
        let mutation_events = runner.drain_mutation_events();
        let source_config_event = mutation_events
            .iter()
            .find(|event| event.event_name() == "manager.model_source_config_replaced")
            .expect("source config replacement should be emitted_event");
        for (key, value) in [
            ("model_id", model.id.to_string()),
            ("provider_id", "8101".to_string()),
            ("source_selection_mode", "INHERIT_ALL".to_string()),
            ("binding_count", "0".to_string()),
        ] {
            assert!(
                source_config_event
                    .fields()
                    .iter()
                    .any(|field| field.key() == key && field.value() == value)
            );
        }
        assert!(!source_config_event.fields().iter().any(|field| {
            matches!(
                field.key(),
                "endpoint" | "api_key" | "model_name" | "real_model_name" | "default_source_id"
            )
        }));
    })
    .await;
}

#[tokio::test]
async fn committed_model_catalog_failure_preserves_resource_receipt() {
    let db = TestDatabase::new_sqlite_default("admin-model-committed-receipt.sqlite").await;
    let database = db.runtime();
    cyder_database::provider::ProviderRepository::create(
        &database,
        &provider_input(),
        &source_input(),
    )
    .await
    .unwrap();
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(Arc::clone(&database), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = ModelAdminService::new(runner);

    cache.fail(InjectedCacheOperation::Set);
    let error = service
        .create_model(CreateModelInput {
            provider_id: 8101,
            model_name: "committed-model".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Free,
            is_enabled: true,
        })
        .await
        .unwrap_err();
    let ModelAdminError::RuntimeSync { receipt } = error else {
        panic!("committed model sync failure must retain its receipt")
    };
    assert_eq!(receipt.resource_kind, "model");
    assert!(receipt.resource_id > 0);
    assert_eq!(receipt.revision, None);
    assert!(
        service
            .list_models()
            .await
            .unwrap()
            .iter()
            .any(|model| model.id == receipt.resource_id && model.model_name == "committed-model"),
        "the receipt must identify the Model that was committed"
    );
}

#[tokio::test]
async fn inherit_all_rejects_dormant_model_variant_without_effective_suffix_rules() {
    let db = TestDatabase::new_sqlite_default("admin-model-inherit-all-request-patch.sqlite").await;
    let database = db.runtime();
    (async {
        cyder_database::provider::ProviderRepository::create(
            &database,
            &provider_input(),
            &source_input(),
        )
        .await
        .expect("provider should seed");
        let second_source = cyder_database::provider::UpstreamSourceRepository::create(
            &database,
            &NewUpstreamSource {
                id: 8103,
                provider_id: 8101,
                profile_type: UpstreamProfileType::Anthropic,
                base_url: "https://secondary.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: false,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Anthropic)
            },
        )
        .await
        .expect("second Source should seed");
        let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ModelAdminService::new(Arc::clone(&runner));
        let model = service
            .create_model_with_source_config(
                CreateModelInput {
                    provider_id: 8101,
                    model_name: "inherit-all-model".to_string(),
                    real_model_name: None,
                    model_kind: cyder_domain::enums::ModelKind::Chat,
                    billing_mode: cyder_domain::enums::BillingMode::Metered,
                    is_enabled: true,
                },
                Some(ModelSourceConfig::inherit_all()),
            )
            .await
            .expect("Model should be created in INHERIT_ALL mode");
        let source_variant = RequestPatchVariantRepository::create(
            &database,
            &RequestPatchVariantInput {
                source_id: second_source.id,
                model_id: None,
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/options/temperature".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!(0.2))),
                    description: None,
                }],
            },
        )
        .await
        .expect("Source suffix should be created");
        RequestPatchVariantRepository::create(
            &database,
            &RequestPatchVariantInput {
                source_id: second_source.id,
                model_id: Some(model.id),
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: false,
                rules: Vec::new(),
            },
        )
        .await
        .expect("empty Model suffix should inherit Source Rules");

        apply_source_config(&service, model.id, explicit_config())
            .await
            .expect("switching to the primary explicit Source should make S2 dormant");
        RequestPatchVariantRepository::soft_delete(&database, source_variant.variant.id)
            .await
            .expect("dormant Source suffix may be removed");

        assert!(
            service
                .preview_model_source_config_replacement(
                    model.id,
                    ModelSourceConfig::inherit_all(),
                )
                .await
                .is_err(),
            "INHERIT_ALL must preflight the reactivated S2 Model Variant"
        );
        assert_eq!(
            service
                .get_model_source_config(model.id)
                .await
                .expect("failed replacement must preserve source config"),
            explicit_config()
        );
    })
    .await;
}

#[tokio::test]
async fn rate_card_binding_cleanup_model_admin_refreshes_exact_cache_snapshots() {
    let db = TestDatabase::new_sqlite_default("admin-model-rate-card-cleanup.sqlite").await;
    let database = db.runtime();
    let model = seed_admin_model_rate_card_binding(&db, 82_001, 82_101).await;
    let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = ModelAdminService::new(Arc::clone(&runner));

    assert!(matches!(
        service.delete_model(i64::MAX).await,
        Err(ModelAdminError::Persistence(
            PersistenceError::ParamInvalid(_)
        ))
    ));

    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        Some(82_001)
    );
    assert!(
        catalog
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .iter()
            .any(|candidate| candidate.id == model.id)
    );
    assert_eq!(
        catalog
            .get_rate_card_timeline(82_001)
            .await
            .unwrap()
            .unwrap()
            .state,
        "ACTIVE"
    );
    db.execute_sqlite_batch("UPDATE rate_card SET state = 'ARCHIVED' WHERE id = 82001;")
        .await
        .unwrap();

    service.delete_model(model.id).await.unwrap();

    assert!(
        RateCardRepository::load_bindings_for_models(&database, &[model.id])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(catalog.get_model_by_id(model.id).await.unwrap().is_none());
    assert!(
        !catalog
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .iter()
            .any(|candidate| candidate.id == model.id)
    );
    assert_eq!(
        catalog
            .get_rate_card_timeline(82_001)
            .await
            .unwrap()
            .unwrap()
            .state,
        "ARCHIVED"
    );
}

#[tokio::test]
async fn logical_model_reference_rejects_model_delete_and_keeps_catalog_reloadable() {
    let db = TestDatabase::new_sqlite_default("admin-model-logical-reference.sqlite").await;
    let database = db.runtime();
    let model = seed_admin_model_rate_card_binding(&db, 82_501, 82_601).await;
    let logical = cyder_database::logical_model::LogicalModelRepository::create(
        &database,
        CreateLogicalModelInput {
            name: "protected-model".to_string(),
            description: None,
            target_model_id: model.id,
            is_enabled: true,
        },
    )
    .await
    .expect("Logical Model should bind the physical Model");
    let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = ModelAdminService::new(runner);

    assert!(matches!(
        service.delete_model(model.id).await,
        Err(ModelAdminError::LogicalModelReferences {
            model_id,
            logical_model_ids,
        }) if model_id == model.id
            && logical_model_ids == vec![logical.detail.logical_model.id]
    ));
    assert!(
        cyder_database::model::ModelRepository::get_by_id(&database, model.id)
            .await
            .is_ok(),
        "the rejected transaction must preserve the physical Model"
    );
    assert_eq!(
        RateCardRepository::load_bindings_for_models(&database, &[model.id])
            .await
            .unwrap()[&model.id]
            .rate_card_id,
        82_501,
        "dependent cleanup must also roll back"
    );

    catalog.invalidate_models_catalog().await.unwrap();
    let reloaded = catalog
        .get_models_catalog()
        .await
        .expect("rejected delete must not poison catalog reload");
    assert!(
        reloaded
            .models
            .iter()
            .any(|candidate| candidate.id == model.id)
    );
    assert!(reloaded.logical_models.iter().any(|candidate| {
        candidate.id == logical.detail.logical_model.id && candidate.target_model_id == model.id
    }));
}

#[tokio::test]
async fn rate_card_binding_cleanup_model_commit_survives_cache_failure() {
    let db = TestDatabase::new_sqlite_default("admin-model-rate-card-cache-failure.sqlite").await;
    let database = db.runtime();
    let model = seed_admin_model_rate_card_binding(&db, 83_001, 83_101).await;
    let mut catalog = CatalogService::new(Arc::clone(&database), true).await;
    catalog.set_rate_card_timeline_cache_for_test(Arc::new(FailingCacheRepository));
    let catalog = Arc::new(catalog);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = ModelAdminService::new(runner);

    service
        .delete_model(model.id)
        .await
        .expect("a post-commit cache failure must not roll back model deletion");
    assert!(
        cyder_database::model::ModelRepository::get_by_id(&database, model.id)
            .await
            .is_err()
    );
    assert!(
        RateCardRepository::load_bindings_for_models(&database, &[model.id])
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn admin_model_rate_card_commands_project_warnings_and_refresh_cache() {
    let db = TestDatabase::new_sqlite_default("admin-model-rate-card-commands.sqlite").await;
    let database = db.runtime();
    cyder_database::provider::ProviderRepository::create(
        &database,
        &provider_input(),
        &source_input(),
    )
    .await
    .unwrap();
    let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = ModelAdminService::new(Arc::clone(&runner));
    let model = service
        .create_model(CreateModelInput {
            provider_id: 8101,
            model_name: "priced-chat".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            is_enabled: true,
        })
        .await
        .unwrap();
    let no_current_card = 84_001;
    RateCardLifecycleRepository::create_empty(
        &database,
        CreateEmptyRateCardInput {
            rate_card_id: no_current_card,
            draft_version_id: 84_101,
            metadata: validate_card_metadata("No current", None).unwrap(),
            model_kind: ModelKind::Chat,
            currency: CurrencyCode::parse("USD").unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        None
    );
    let _ = catalog.get_models_catalog().await.unwrap();

    assert!(matches!(
        service
            .set_rate_card_binding(SetModelRateCardCommand {
                model_id: model.id,
                rate_card_id: no_current_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::NoEffectiveVersion { rate_card_id }
        )) if rate_card_id == no_current_card
    ));
    let bound = service
        .set_rate_card_binding(SetModelRateCardCommand {
            model_id: model.id,
            rate_card_id: no_current_card,
            expected_binding: BindingExpectation::Unbound,
            allow_no_effective_version: true,
        })
        .await
        .unwrap();
    assert_eq!(
        bound.binding,
        Some(ModelRateCardBindingSummary {
            rate_card_id: no_current_card,
            revision: 0,
        })
    );
    assert_eq!(
        bound.warnings,
        vec![ModelRateCardWarning::NoEffectiveVersion]
    );
    assert_eq!(bound.rate_card.unwrap().bindings[0].model_id, model.id);
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        Some(no_current_card)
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
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        Some(no_current_card)
    );

    let unbound = service
        .unbind_rate_card(UnbindModelRateCardCommand {
            model_id: model.id,
            expected_binding: BindingExpectation::Bound {
                revision: Revision::new(0).unwrap(),
            },
        })
        .await
        .unwrap();
    assert!(unbound.binding.is_none());
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        None
    );
    let events = runner.drain_mutation_events();
    let binding_events = events
        .iter()
        .filter(|event| event.event_name().starts_with("manager.model_rate_card_"))
        .collect::<Vec<_>>();
    assert_eq!(binding_events.len(), 2);
    assert!(
        binding_events
            .iter()
            .flat_map(|event| event.fields())
            .all(|field| {
                !matches!(
                    field.key(),
                    "amount_picos" | "pricing_quantity" | "currency_code"
                )
            })
    );
}

#[tokio::test]
async fn admin_model_rate_card_atomic_workflows_commit_or_roll_back_together() {
    let db = TestDatabase::new_sqlite_default("admin-model-rate-card-atomic.sqlite").await;
    let database = db.runtime();
    cyder_database::provider::ProviderRepository::create(
        &database,
        &provider_input(),
        &source_input(),
    )
    .await
    .unwrap();
    let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = ModelAdminService::new(Arc::clone(&runner));
    let rate_card_service = RateCardAdminService::new(Arc::clone(&runner));
    let model = service
        .create_model(CreateModelInput {
            provider_id: 8101,
            model_name: "atomic-chat".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            is_enabled: true,
        })
        .await
        .unwrap();
    let quick = service
        .quick_create_rate_card_and_bind(QuickCreateRateCardAndBindCommand {
            model_id: model.id,
            expected_binding: BindingExpectation::Unbound,
            name: "Quick service card".to_string(),
            description: Some("atomic".to_string()),
            currency_code: "USD".to_string(),
            uncached_input_amount_picos: 1_000,
            output_amount_picos: 2_000,
            cache_write_amount_picos: Some(1_500),
            cache_read_amount_picos: Some(500),
        })
        .await
        .unwrap();
    let quick_card = quick.binding.as_ref().unwrap().rate_card_id;
    let quick_detail = quick.rate_card.unwrap();
    assert_eq!(quick_detail.summary.state, CardState::Active);
    assert_eq!(quick_detail.summary.revision, 1);
    assert!(quick_detail.summary.current_version.is_some());
    let quick_version = quick_detail
        .versions
        .iter()
        .find(|version| version.summary.state == VersionState::Published)
        .unwrap();
    let base = quick_version.config.base.as_ref().unwrap();
    assert_eq!(base.items.len(), 4);
    assert!(
        base.items
            .iter()
            .all(|item| item.pricing_quantity == 1_000_000)
    );
    assert!(quick_version.config.tiers.is_empty());
    assert!(quick_version.config.tou_windows.is_empty());
    assert_eq!(
        base.items
            .iter()
            .map(|item| (item.meter, item.amount_picos))
            .collect::<std::collections::BTreeMap<_, _>>(),
        std::collections::BTreeMap::from([
            (UsageMeter::TokenUncachedInput, 1_000),
            (UsageMeter::TokenCacheWrite, 1_500),
            (UsageMeter::TokenCacheRead, 500),
            (UsageMeter::TokenOutput, 2_000),
        ])
    );
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        Some(quick_card)
    );

    let count_before = rate_card_service
        .list(RateCardListFilter {
            limit: 100,
            ..RateCardListFilter::default()
        })
        .await
        .unwrap()
        .total;
    assert!(matches!(
        service
            .quick_create_rate_card_and_bind(QuickCreateRateCardAndBindCommand {
                model_id: model.id,
                expected_binding: BindingExpectation::Unbound,
                name: "Rolled back quick".to_string(),
                description: None,
                currency_code: "USD".to_string(),
                uncached_input_amount_picos: 1,
                output_amount_picos: 1,
                cache_write_amount_picos: None,
                cache_read_amount_picos: None,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::BindingConflict { .. }
        ))
    ));
    assert_eq!(
        rate_card_service
            .list(RateCardListFilter {
                limit: 100,
                ..RateCardListFilter::default()
            })
            .await
            .unwrap()
            .total,
        count_before
    );

    let target_card = 85_001;
    let target_draft = 85_101;
    RateCardLifecycleRepository::create_empty(
        &database,
        CreateEmptyRateCardInput {
            rate_card_id: target_card,
            draft_version_id: target_draft,
            metadata: validate_card_metadata("Copied draft target", None).unwrap(),
            model_kind: ModelKind::Chat,
            currency: CurrencyCode::parse("USD").unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    rate_card_service
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: target_card,
            expected_draft_revision: 0,
            config: RateCardConfigCandidate {
                effective_from: Some(chrono::Utc::now().timestamp_millis() + 600_000),
                base: Some(PriceBandCandidate {
                    min_total_input_tokens: 0,
                    items: vec![
                        PriceItemCandidate {
                            meter: UsageMeter::TokenUncachedInput,
                            amount_picos: 3_000,
                            pricing_quantity: 1_000_000,
                            charge_trigger: None,
                        },
                        PriceItemCandidate {
                            meter: UsageMeter::TokenOutput,
                            amount_picos: 6_000,
                            pricing_quantity: 1_000_000,
                            charge_trigger: None,
                        },
                    ],
                }),
                tiers: Vec::new(),
                tou_windows: Vec::new(),
            },
        })
        .await
        .unwrap();
    let before_publish = chrono::Utc::now().timestamp_millis();
    let published = service
        .publish_rate_card_draft_and_bind(PublishRateCardDraftAndBindCommand {
            model_id: model.id,
            rate_card_id: target_card,
            expected_card_revision: 0,
            expected_draft_revision: 1,
            expected_binding: BindingExpectation::Bound {
                revision: Revision::new(0).unwrap(),
            },
        })
        .await
        .unwrap();
    let after_publish = chrono::Utc::now().timestamp_millis();
    assert_eq!(published.previous_rate_card_id, Some(quick_card));
    assert_eq!(published.binding.as_ref().unwrap().revision, 1);
    let published_detail = published.rate_card.unwrap();
    assert!(
        (before_publish..=after_publish).contains(
            &published_detail
                .summary
                .current_version
                .unwrap()
                .effective_from
                .unwrap()
        )
    );
    assert_eq!(
        catalog
            .get_model_by_id(model.id)
            .await
            .unwrap()
            .unwrap()
            .rate_card_binding
            .map(|binding| binding.rate_card_id),
        Some(target_card)
    );

    let invalid_card = 85_002;
    RateCardLifecycleRepository::create_empty(
        &database,
        CreateEmptyRateCardInput {
            rate_card_id: invalid_card,
            draft_version_id: 85_102,
            metadata: validate_card_metadata("Invalid publish target", None).unwrap(),
            model_kind: ModelKind::Chat,
            currency: CurrencyCode::parse("USD").unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        service
            .publish_rate_card_draft_and_bind(PublishRateCardDraftAndBindCommand {
                model_id: model.id,
                rate_card_id: invalid_card,
                expected_card_revision: 0,
                expected_draft_revision: 0,
                expected_binding: BindingExpectation::Bound {
                    revision: Revision::new(1).unwrap(),
                },
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::Validation(_)
        ))
    ));
    assert_eq!(
        RateCardRepository::load(&database, invalid_card)
            .await
            .unwrap()
            .unwrap()
            .card
            .revision
            .get(),
        0
    );
    assert_eq!(
        RateCardRepository::load_bindings_for_models(&database, &[model.id])
            .await
            .unwrap()
            .get(&model.id)
            .unwrap()
            .rate_card_id,
        target_card
    );
}

#[test]
fn admin_model_rate_card_effects_are_exact_and_same_card_noop_only_emits_events() {
    let provider = Provider {
        id: 1,
        provider_key: "provider".to_string(),
        name: "Provider".to_string(),
        is_enabled: true,
        deleted_at: None,
        created_at: 1,
        updated_at: 1,
        provider_api_key_mode: ProviderApiKeyMode::Queue,
    };
    let model = Model {
        id: 2,
        provider_id: 1,
        model_name: "model".to_string(),
        real_model_name: None,
        model_kind: ModelKind::Chat,
        source_selection_mode: "INHERIT_ALL".to_string(),
        billing_mode: BillingMode::Metered,
        deleted_at: None,
        is_enabled: true,
        is_direct_access_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    let changed = model_rate_card_effects(
        "publish_and_bind",
        &model,
        &provider,
        ModelRateCardBindingWriteReceipt {
            model_id: model.id,
            previous_rate_card_id: Some(10),
            rate_card_id: Some(20),
            binding_revision: Some(1),
            binding_changed: true,
            no_effective_version_warning: false,
            card_receipt: Some(cyder_database::rate_card::lifecycle::RateCardWriteReceipt {
                rate_card_id: 20,
                card_revision: 1,
                version_id: Some(30),
                version_revision: Some(2),
                effective_from: Some(40),
            }),
        },
    );
    assert_eq!(changed.len(), 5);
    assert!(matches!(
        changed[0],
        AdminMutationEffect::CatalogInvalidation(AdminCatalogInvalidation::Model { id: 2, .. })
    ));
    assert!(changed.iter().any(|effect| matches!(
        effect,
        AdminMutationEffect::CatalogInvalidation(
            AdminCatalogInvalidation::PublishedRateCardVersion { version_id: 30 }
        )
    )));
    assert_eq!(
        changed
            .iter()
            .filter_map(|effect| match effect {
                AdminMutationEffect::CatalogInvalidation(
                    AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
                ) => Some(*rate_card_id),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![10, 20]
    );

    let noop = model_rate_card_effects(
        "bind",
        &model,
        &provider,
        ModelRateCardBindingWriteReceipt {
            model_id: model.id,
            previous_rate_card_id: Some(20),
            rate_card_id: Some(20),
            binding_revision: Some(1),
            binding_changed: false,
            no_effective_version_warning: false,
            card_receipt: None,
        },
    );
    assert_eq!(noop.len(), 1);
    assert!(matches!(noop[0], AdminMutationEffect::Event(_)));
}
