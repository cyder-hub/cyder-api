use std::sync::Arc;

use super::*;
use crate::config::SecretEncryptionConfig;
use crate::service::admin::mutation::AdminMutationRunner;
use crate::service::cache::repository::FailingCacheRepository;
use crate::service::catalog::CatalogService;
use crate::service::secret_encryption::SecretEncryptionService;
use cyder_database::TestDatabase;
use cyder_database::provider::NewProvider;
use cyder_database::provider::NewUpstreamSource;
use cyder_database::rate_card::{
    CreateEmptyRateCardInput, RateCardRepository, lifecycle::RateCardLifecycleRepository,
};
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_domain::cost::rate_card::{CurrencyCode, validate_card_metadata};
use cyder_domain::enums::{
    ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
};
use cyder_domain::logical_model::CreateLogicalModelInput;
use cyder_domain::model::Model;
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use serde_json::json;

async fn seed_provider_rate_card_cleanup_fixture(
    database: &TestDatabase,
    provider_id: i64,
    source_id: i64,
    card_id: i64,
    draft_id: i64,
    provider_key: &str,
) -> Vec<Model> {
    let runtime = database.runtime();
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: provider_key.to_string(),
            name: provider_key.to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: source_id,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: format!("https://{provider_key}.example/v1"),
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
    RateCardLifecycleRepository::create_empty(
        &runtime,
        CreateEmptyRateCardInput {
            rate_card_id: card_id,
            draft_version_id: draft_id,
            metadata: validate_card_metadata(format!("Cleanup {provider_key}"), None).unwrap(),
            model_kind: ModelKind::Chat,
            currency: CurrencyCode::parse("USD").unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let mut models = Vec::new();
    for suffix in ["a", "b"] {
        let model = cyder_database::model::ModelRepository::create(
            &runtime,
            provider_id,
            &format!("{provider_key}-{suffix}"),
            None,
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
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
        models.push(model);
    }
    models
}

fn provider_admin_service(
    catalog: Arc<CatalogService>,
) -> (Arc<AdminMutationRunner>, ProviderAdminService) {
    let runner = Arc::new(AdminMutationRunner::new(catalog));
    let service = ProviderAdminService::new(
        Arc::clone(&runner),
        Arc::new(SecretEncryptionService::from_config(
            &SecretEncryptionConfig::default(),
        )),
    );
    (runner, service)
}

#[test]
fn provider_secret_masks_always_hide_at_least_one_character() {
    let cases = [
        ("a", "", ""),
        ("ab", "a", ""),
        ("abc", "a", "c"),
        ("abcd", "ab", "d"),
        ("abcde", "ab", "de"),
        ("abcdef", "abc", "ef"),
        ("abcdefg", "abc", "efg"),
        ("abcdefgh", "abcd", "fgh"),
        ("abcdefghi", "abcd", "fghi"),
        ("abcdefghij", "abcd", "ghij"),
    ];

    for (secret, expected_prefix, expected_suffix) in cases {
        let (prefix, suffix) = secret_mask_parts(secret);
        assert_eq!(prefix, expected_prefix, "unexpected prefix for {secret}");
        assert_eq!(suffix, expected_suffix, "unexpected suffix for {secret}");
        assert!(
            prefix.chars().count() + suffix.chars().count() < secret.chars().count(),
            "mask fragments must not expose the complete secret: {secret}"
        );
    }
}

#[test]
fn provider_secret_masks_count_unicode_characters_without_overlap() {
    let secret = "密钥甲乙丙";
    let (prefix, suffix) = secret_mask_parts(secret);

    assert_eq!(prefix, "密钥");
    assert_eq!(suffix, "乙丙");
}

#[test]
fn provider_secret_validation_accepts_non_empty_secrets_of_any_length() {
    let secret = validate_provider_secret("x".to_string())
        .expect("single-character provider credentials remain valid");

    assert_eq!(secret.expose(), "x");
}

#[test]
fn provider_credentials_are_opaque_for_every_source_profile() {
    for profile in [
        UpstreamProfileType::Vertex,
        UpstreamProfileType::Openai,
        UpstreamProfileType::Gemini,
    ] {
        let secret = validate_provider_secret(format!("not-json-or-profile-specific-{profile:?}"))
            .expect("non-empty provider credentials should remain opaque");
        assert!(!secret.expose().is_empty());
    }
}

#[tokio::test]
async fn source_reactivation_validates_variants_and_refreshes_catalog() {
    let database = TestDatabase::new_sqlite_default("admin-source-reactivation.sqlite").await;
    let runtime = database.runtime();
    (async {
        cyder_database::provider::ProviderRepository::create(
            &runtime,
            &NewProvider {
                id: 9201,
                provider_key: "source-reactivation".to_string(),
                name: "Source Reactivation".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: 9202,
                provider_id: 9201,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://source-reactivation.example/v1".to_string(),
                use_proxy: false,
                is_enabled: false,
                is_default: false,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("provider should be seeded");
        RequestPatchVariantRepository::create(
            &runtime,
            &RequestPatchVariantInput {
                source_id: 9202,
                model_id: None,
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/options/temperature".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!(0.2))),
                    description: None,
                }],
            },
        )
        .await
        .expect("disabled source should accept preconfigured Variant");

        let catalog = Arc::new(CatalogService::new(runtime, true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ProviderAdminService::new(
            Arc::clone(&runner),
            Arc::new(SecretEncryptionService::from_config(
                &SecretEncryptionConfig::default(),
            )),
        );
        let source = service
            .update_source(
                9201,
                9202,
                UpstreamSourceUpdateInput {
                    reported_cost_profile: None,
                    base_url: None,
                    use_proxy: None,
                    chat_completions_enabled: None,
                    chat_completions_path_override: None,
                    embeddings_enabled: None,
                    embeddings_path_override: None,
                    rerank_enabled: None,
                    rerank_path_override: None,
                    is_enabled: Some(true),
                    is_default: Some(true),
                },
            )
            .await
            .expect("source reactivation should validate and commit");
        assert!(source.is_enabled && source.is_default);
        let events = runner.drain_mutation_events();
        let event = events
            .iter()
            .find(|event| event.event_name() == "manager.provider_source_updated")
            .expect("source update should emit a mutation event");
        for (key, value) in [
            ("provider_id", "9201"),
            ("upstream_source_id", "9202"),
            ("profile_type", "OPENAI"),
            ("is_enabled", "true"),
            ("is_default", "true"),
        ] {
            assert_eq!(
                event
                    .fields()
                    .iter()
                    .find(|field| field.key() == key)
                    .map(|field| field.value()),
                Some(value)
            );
        }
        for forbidden in [
            "source_id",
            "provider_key",
            "provider_name",
            "description",
            "base_url",
        ] {
            assert!(event.fields().iter().all(|field| field.key() != forbidden));
        }
        assert_eq!(
            catalog
                .get_models_catalog()
                .await
                .expect("catalog should reload after source update")
                .request_patch_variants
                .len(),
            1
        );
    })
    .await;
}

#[tokio::test]
async fn r53_source_deletion_preview_merges_selection_and_public_name_impact_before_apply() {
    let database = TestDatabase::new_sqlite_default("r53-admin-source-deletion.sqlite").await;
    let runtime = database.runtime();
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: 9301,
            provider_key: "r53-source-delete".to_string(),
            name: "R5.3 Source Delete".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: 9302,
            provider_id: 9301,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://r53-source-delete.example/v1".to_string(),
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
    let model = cyder_database::model::ModelRepository::create(
        &runtime,
        9301,
        "physical-chat",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    cyder_database::logical_model::LogicalModelRepository::create(
        &runtime,
        CreateLogicalModelInput {
            name: "chat".to_string(),
            description: None,
            target_model_id: model.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    RequestPatchVariantRepository::create(
        &runtime,
        &RequestPatchVariantInput {
            source_id: 9302,
            model_id: None,
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: "/options/temperature".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(json!(0.2))),
                description: None,
            }],
        },
    )
    .await
    .unwrap();
    let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
    let (runner, service) = provider_admin_service(Arc::clone(&catalog));

    assert!(matches!(
        service.delete_source(9301, 9302).await,
        Err(ProviderAdminError::SourceDeletion(
            cyder_database::provider::SourceDeletionError::PreviewRequired { .. }
        ))
    ));
    let preview = service
        .preview_source_impact(9301, 9302, SourceImpactAction::Delete)
        .await
        .unwrap();
    assert_eq!(preview.inherit_all_model_count, 1);
    assert!(
        preview
            .protocols
            .iter()
            .any(|protocol| protocol.would_become_unselectable_count == 1)
    );
    let public_name_impact = preview.public_name_impact.as_ref().unwrap();
    assert!(
        public_name_impact
            .removed_entries()
            .iter()
            .any(|entry| entry.public_name == "chat-fast")
    );
    service
        .apply_source_deletion(
            9301,
            9302,
            public_name_impact.contract_version(),
            preview.state_fingerprint.unwrap(),
        )
        .await
        .unwrap();
    assert!(
        runner
            .drain_mutation_events()
            .iter()
            .any(|event| { event.event_name() == "manager.provider_source_deleted" })
    );
    assert!(
        catalog
            .get_models_catalog()
            .await
            .unwrap()
            .request_patch_variants
            .is_empty()
    );
}

#[tokio::test]
async fn reported_cost_profile_flows_through_admin_and_exact_catalog_invalidation() {
    let database =
        TestDatabase::new_sqlite_default("admin-source-reported-cost-profile-cache.sqlite").await;
    let runtime = database.runtime();
    (async {
        cyder_database::provider::ProviderRepository::create_optional(
            &runtime,
            &NewProvider {
                id: 9251,
                provider_key: "reported-cost-admin".to_string(),
                name: "Reported Cost Admin".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            None,
        )
        .await
        .expect("provider should be seeded without a Source");

        let catalog = Arc::new(CatalogService::new(runtime, true).await);
        let (_runner, service) = provider_admin_service(Arc::clone(&catalog));
        let primed = catalog
            .get_provider_by_id(9251)
            .await
            .expect("provider cache should load")
            .expect("provider should exist");
        assert!(primed.upstream_sources.is_empty());

        let created = service
            .create_source(
                9251,
                UpstreamSourceCreateInput {
                    profile_type: UpstreamProfileType::OpenaiCompatible,
                    reported_cost_profile: ReportedCostProfile::OpenrouterUsageCostUsd,
                    base_url: Some("https://openrouter.example/api/v1/".to_string()),
                    use_proxy: false,
                    chat_completions_enabled: Some(true),
                    chat_completions_path_override: None,
                    embeddings_enabled: Some(false),
                    embeddings_path_override: None,
                    rerank_enabled: Some(false),
                    rerank_path_override: None,
                    is_enabled: true,
                    is_default: true,
                },
            )
            .await
            .expect("admin create should accept the compatible producer profile");
        assert_eq!(
            created.reported_cost_profile,
            ReportedCostProfile::OpenrouterUsageCostUsd
        );

        let refreshed = catalog
            .get_provider_by_id(9251)
            .await
            .expect("invalidated provider cache should reload")
            .expect("provider should exist");
        assert_eq!(refreshed.upstream_sources.len(), 1);
        assert_eq!(
            refreshed.upstream_sources[0].reported_cost_profile,
            ReportedCostProfile::OpenrouterUsageCostUsd
        );
        let encoded = bincode::encode_to_vec(&*refreshed, bincode::config::standard())
            .expect("provider execution snapshot should encode");
        let (decoded, consumed) = bincode::decode_from_slice::<
            crate::service::cache::types::CacheProvider,
            _,
        >(&encoded, bincode::config::standard())
        .expect("provider execution snapshot should decode");
        assert_eq!(consumed, encoded.len());
        assert_eq!(
            decoded.upstream_sources[0].reported_cost_profile,
            ReportedCostProfile::OpenrouterUsageCostUsd
        );

        let updated = service
            .update_source(
                9251,
                created.id,
                UpstreamSourceUpdateInput {
                    reported_cost_profile: Some(ReportedCostProfile::None),
                    base_url: None,
                    use_proxy: None,
                    chat_completions_enabled: None,
                    chat_completions_path_override: None,
                    embeddings_enabled: None,
                    embeddings_path_override: None,
                    rerank_enabled: None,
                    rerank_path_override: None,
                    is_enabled: None,
                    is_default: None,
                },
            )
            .await
            .expect("admin update should disable reported-cost observation");
        assert_eq!(updated.reported_cost_profile, ReportedCostProfile::None);
        assert_eq!(
            catalog
                .get_provider_by_id(9251)
                .await
                .expect("updated provider cache should reload")
                .expect("provider should exist")
                .upstream_sources[0]
                .reported_cost_profile,
            ReportedCostProfile::None
        );

        let invalid = service
            .create_source(
                9251,
                UpstreamSourceCreateInput {
                    profile_type: UpstreamProfileType::Responses,
                    reported_cost_profile: ReportedCostProfile::OpenrouterUsageCostUsd,
                    base_url: Some("https://responses.example/v1".to_string()),
                    use_proxy: false,
                    chat_completions_enabled: None,
                    chat_completions_path_override: None,
                    embeddings_enabled: None,
                    embeddings_path_override: None,
                    rerank_enabled: None,
                    rerank_path_override: None,
                    is_enabled: true,
                    is_default: false,
                },
            )
            .await
            .expect_err("admin must reject a producer profile on a non-compatible Source");
        assert!(matches!(
            invalid,
            ProviderAdminError::InvalidInput(Some(ref message))
                if message
                    == "OPENROUTER_USAGE_COST_USD requires an OPENAI_COMPATIBLE upstream Source"
        ));
    })
    .await;
}

#[tokio::test]
async fn rate_card_binding_cleanup_provider_admin_refreshes_only_affected_snapshots() {
    let database =
        TestDatabase::new_sqlite_default("admin-provider-rate-card-cleanup.sqlite").await;
    let runtime = database.runtime();
    let deleted_models = seed_provider_rate_card_cleanup_fixture(
        &database,
        93_001,
        93_101,
        94_001,
        94_101,
        "cleanup-deleted",
    )
    .await;
    let kept_models = seed_provider_rate_card_cleanup_fixture(
        &database,
        93_002,
        93_102,
        94_002,
        94_102,
        "cleanup-kept",
    )
    .await;
    let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
    let (_runner, service) = provider_admin_service(Arc::clone(&catalog));

    assert!(service.delete_provider(i64::MAX).await.is_err());

    for model in deleted_models.iter().chain(&kept_models) {
        assert!(catalog.get_model_by_id(model.id).await.unwrap().is_some());
    }
    assert_eq!(
        catalog
            .get_rate_card_timeline(94_001)
            .await
            .unwrap()
            .unwrap()
            .state,
        "ACTIVE"
    );
    database
        .execute_sqlite_batch("UPDATE rate_card SET state = 'ARCHIVED' WHERE id = 94001;")
        .await
        .unwrap();

    service.delete_provider(93_001).await.unwrap();

    let all_model_ids = deleted_models
        .iter()
        .chain(&kept_models)
        .map(|model| model.id)
        .collect::<Vec<_>>();
    let bindings = RateCardRepository::load_bindings_for_models(&runtime, &all_model_ids)
        .await
        .unwrap();
    for model in &deleted_models {
        assert!(!bindings.contains_key(&model.id));
        assert!(catalog.get_model_by_id(model.id).await.unwrap().is_none());
    }
    for model in &kept_models {
        assert_eq!(bindings[&model.id].rate_card_id, 94_002);
        assert!(catalog.get_model_by_id(model.id).await.unwrap().is_some());
    }
    assert_eq!(
        catalog
            .get_rate_card_timeline(94_001)
            .await
            .unwrap()
            .unwrap()
            .state,
        "ARCHIVED"
    );
    assert!(
        catalog
            .get_models_catalog()
            .await
            .unwrap()
            .models
            .iter()
            .all(|model| model.provider_id != 93_001)
    );
}

#[tokio::test]
async fn logical_model_reference_rejects_provider_delete_and_keeps_catalog_reloadable() {
    let database =
        TestDatabase::new_sqlite_default("admin-provider-logical-reference.sqlite").await;
    let runtime = database.runtime();
    let models = seed_provider_rate_card_cleanup_fixture(
        &database,
        93_501,
        93_601,
        93_701,
        93_801,
        "protected-provider",
    )
    .await;
    let logical = cyder_database::logical_model::LogicalModelRepository::create(
        &runtime,
        CreateLogicalModelInput {
            name: "protected-provider-model".to_string(),
            description: None,
            target_model_id: models[1].id,
            is_enabled: false,
        },
    )
    .await
    .expect("disabled but active Logical Model should bind the physical Model");
    let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
    let (_runner, service) = provider_admin_service(Arc::clone(&catalog));

    let error = service
        .delete_provider(93_501)
        .await
        .expect_err("an active Logical Model must protect the target Provider");
    let ProviderAdminError::LogicalModelReferences {
        provider_id,
        references,
    } = error
    else {
        panic!("unexpected Provider delete error: {error:?}");
    };
    assert_eq!(provider_id, 93_501);
    assert_eq!(
        references,
        vec![cyder_database::provider::LogicalModelTargetReference {
            logical_model_id: logical.detail.logical_model.id,
            target_model_id: models[1].id,
        }]
    );
    let provider = cyder_database::provider::ProviderRepository::get_by_id(&runtime, 93_501)
        .await
        .expect("rejected transaction must preserve the Provider");
    assert_eq!(provider.upstream_sources.len(), 1);
    for model in &models {
        assert!(
            cyder_database::model::ModelRepository::get_by_id(&runtime, model.id)
                .await
                .is_ok(),
            "rejected transaction must preserve every Provider Model"
        );
    }
    assert_eq!(
        RateCardRepository::load_bindings_for_models(
            &runtime,
            &models.iter().map(|model| model.id).collect::<Vec<_>>(),
        )
        .await
        .unwrap()
        .len(),
        models.len(),
        "dependent cleanup must also roll back"
    );

    catalog.invalidate_models_catalog().await.unwrap();
    let reloaded = catalog
        .get_models_catalog()
        .await
        .expect("rejected delete must not poison catalog reload");
    assert!(
        reloaded
            .providers
            .iter()
            .any(|candidate| candidate.id == 93_501)
    );
    assert!(reloaded.logical_models.iter().any(|candidate| {
        candidate.id == logical.detail.logical_model.id && candidate.target_model_id == models[1].id
    }));
}

#[tokio::test]
async fn rate_card_binding_cleanup_provider_commit_is_reported_after_cache_failure() {
    let database =
        TestDatabase::new_sqlite_default("admin-provider-rate-card-cache-failure.sqlite").await;
    let runtime = database.runtime();
    let models = seed_provider_rate_card_cleanup_fixture(
        &database,
        95_001,
        95_101,
        96_001,
        96_101,
        "cleanup-cache-failure",
    )
    .await;
    let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;
    catalog.set_rate_card_timeline_cache_for_test(Arc::new(FailingCacheRepository));
    let catalog = Arc::new(catalog);
    let (_runner, service) = provider_admin_service(catalog);

    assert!(matches!(
        service.delete_provider(95_001).await,
        Err(ProviderAdminError::RuntimeRefreshFailed)
    ));
    assert!(
        cyder_database::provider::ProviderRepository::get_by_id(&runtime, 95_001)
            .await
            .is_err()
    );
    assert!(
        RateCardRepository::load_bindings_for_models(
            &runtime,
            &models.iter().map(|model| model.id).collect::<Vec<_>>(),
        )
        .await
        .unwrap()
        .is_empty(),
        "cache failure occurs post-commit and cannot resurrect bindings"
    );
}

#[test]
fn deleting_a_source_removes_its_bindings_from_the_simulated_snapshots() {
    let mut snapshots = HashMap::from([(
        1,
        CacheModel {
            id: 1,
            provider_id: 2,
            model_name: "model".to_string(),
            real_model_name: None,
            model_kind: cyder_domain::enums::ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "EXPLICIT".to_string(),
            source_bindings: vec![
                crate::service::source_selector::source_binding(10, true),
                crate::service::source_selector::source_binding(20, false),
            ],
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        },
    )]);

    remove_simulated_source_bindings(&mut snapshots, 10);

    assert_eq!(
        snapshots[&1].source_bindings,
        vec![crate::service::source_selector::source_binding(20, false)]
    );
}
