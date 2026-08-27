use super::*;
use crate::database::TestDatabase;
use crate::database::provider::{NewProvider, NewUpstreamSource, UpdateUpstreamSourceData};
use crate::domain::provider::{Provider, UpstreamSource};
use crate::domain::request_patch::{
    RequestPatchRuleInput, RequestPatchVariantInput, normalize_rules,
};
use crate::schema::enum_def::{ModelKind, ProviderApiKeyMode, UpstreamProfileType};
use serde_json::{Value, json};

fn rule(
    placement: RequestPatchPlacement,
    target: &str,
    operation: RequestPatchOperation,
    value_json: Option<Value>,
) -> RequestPatchRuleInput {
    RequestPatchRuleInput {
        placement,
        target: target.to_string(),
        operation,
        value_json: value_json.map(Some),
        description: None,
    }
}

#[test]
fn exact_body_targets_do_not_conflict_but_ancestors_do() {
    let left = RequestPatchVariant {
        id: 1,
        source_id: 10,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        deleted_at: None,
        created_at: 1,
        updated_at: 1,
    };
    let right = RequestPatchVariant {
        id: 2,
        ..left.clone()
    };
    let exact = rule(
        RequestPatchPlacement::Body,
        "/metadata/tag",
        RequestPatchOperation::Set,
        Some(json!(1)),
    );
    let exact_normalized = normalize_rules(&[exact]).expect("exact rule should normalize");
    let exact_existing = VariantSnapshot {
        variant: right.clone(),
        rules: vec![RequestPatchRule {
            id: 3,
            variant_id: right.id,
            placement: RequestPatchPlacement::Body,
            target: "/metadata/tag".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some("2".to_string()),
            description: None,
            deleted_at: None,
            created_at: 1,
            updated_at: 1,
        }],
    };
    assert!(validate_cross_layer_conflicts(&left, &exact_normalized, &[exact_existing]).is_ok());

    let ancestor = rule(
        RequestPatchPlacement::Body,
        "/metadata",
        RequestPatchOperation::Set,
        Some(json!({})),
    );
    let ancestor_normalized = normalize_rules(&[ancestor]).expect("ancestor should normalize");
    assert!(
        validate_cross_layer_conflicts(
            &left,
            &ancestor_normalized,
            &[VariantSnapshot {
                variant: right,
                rules: vec![RequestPatchRule {
                    id: 4,
                    variant_id: 2,
                    placement: RequestPatchPlacement::Body,
                    target: "/metadata/tag".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some("2".to_string()),
                    description: None,
                    deleted_at: None,
                    created_at: 1,
                    updated_at: 1,
                }],
            }],
        )
        .is_err()
    );
}

#[test]
fn reactivation_validation_rejects_body_ancestor_conflicts_in_either_order() {
    let source_variant = RequestPatchVariant {
        id: 11,
        source_id: 12,
        model_id: None,
        suffix: Some("tools".to_string()),
        enabled: true,
        expose_in_models: true,
        deleted_at: None,
        created_at: 1,
        updated_at: 1,
    };
    let model_variant = RequestPatchVariant {
        id: 13,
        model_id: Some(14),
        ..source_variant.clone()
    };
    let source_rules = vec![RequestPatchRule {
        id: 15,
        variant_id: source_variant.id,
        placement: RequestPatchPlacement::Body,
        target: "/metadata".to_string(),
        operation: RequestPatchOperation::Set,
        value_json: Some("{}".to_string()),
        description: None,
        deleted_at: None,
        created_at: 1,
        updated_at: 1,
    }];
    let model_rules = vec![RequestPatchRule {
        id: 16,
        variant_id: model_variant.id,
        placement: RequestPatchPlacement::Body,
        target: "/metadata/tag".to_string(),
        operation: RequestPatchOperation::Set,
        value_json: Some("1".to_string()),
        description: None,
        deleted_at: None,
        created_at: 1,
        updated_at: 1,
    }];
    let source_aggregate = RequestPatchVariantAggregate {
        variant: source_variant,
        rules: source_rules,
    };
    let model_aggregate = RequestPatchVariantAggregate {
        variant: model_variant,
        rules: model_rules,
    };
    assert!(
        validate_active_variant_aggregates(&[source_aggregate.clone(), model_aggregate.clone()])
            .is_err()
    );
    assert!(validate_active_variant_aggregates(&[model_aggregate, source_aggregate]).is_err());
}

#[test]
fn reactivation_validation_allows_empty_model_suffix_only_with_source_rules() {
    let source_variant = RequestPatchVariant {
        id: 21,
        source_id: 22,
        model_id: None,
        suffix: Some("fast".to_string()),
        enabled: true,
        expose_in_models: true,
        deleted_at: None,
        created_at: 1,
        updated_at: 1,
    };
    let model_variant = RequestPatchVariant {
        id: 23,
        model_id: Some(24),
        ..source_variant.clone()
    };
    let source_aggregate = RequestPatchVariantAggregate {
        variant: source_variant.clone(),
        rules: vec![RequestPatchRule {
            id: 25,
            variant_id: source_variant.id,
            placement: RequestPatchPlacement::Body,
            target: "/options/temperature".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some("0.2".to_string()),
            description: None,
            deleted_at: None,
            created_at: 1,
            updated_at: 1,
        }],
    };
    let model_aggregate = RequestPatchVariantAggregate {
        variant: model_variant,
        rules: Vec::new(),
    };
    assert!(validate_active_variant_aggregates(&[source_aggregate, model_aggregate]).is_ok());
}

async fn seed_provider(
    database: &DatabaseRuntime,
    provider_id: i64,
    source_id: i64,
) -> (Provider, UpstreamSource) {
    let aggregate = crate::database::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id: provider_id,
            provider_key: format!("provider-{provider_id}"),
            name: format!("Provider {provider_id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: source_id,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: format!("https://source-{source_id}.example/v1"),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .expect("provider seed should succeed");
    (aggregate.provider, aggregate.upstream_sources[0].clone())
}

fn variant_input(
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<&str>,
    enabled: bool,
    expose_in_models: bool,
    rules: Vec<RequestPatchRuleInput>,
) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        source_id,
        model_id,
        suffix: suffix.map(str::to_string),
        enabled,
        expose_in_models,
        rules,
    }
}

fn body_set(target: &str, value: Value) -> RequestPatchRuleInput {
    rule(
        RequestPatchPlacement::Body,
        target,
        RequestPatchOperation::Set,
        Some(value),
    )
}

#[tokio::test]
async fn repository_writes_and_replaces_full_variant_atomically() {
    let database =
        TestDatabase::new_sqlite_default("request-patch-variant-repository.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8101, 8111).await;
        let created = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                true,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("variant should be created");
        assert_eq!(created.variant.source_id, source.id);
        assert_eq!(created.variant.suffix.as_deref(), Some("fast"));
        assert_eq!(created.rules.len(), 1);

        let replaced = RequestPatchVariantRepository::replace(
            &database,
            created.variant.id,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                false,
                vec![body_set("/options/top_p", json!(0.8))],
            ),
        )
        .await
        .expect("variant replacement should succeed");
        assert_eq!(replaced.variant.id, created.variant.id);
        assert!(!replaced.variant.expose_in_models);
        assert_eq!(replaced.rules.len(), 1);
        assert_eq!(replaced.rules[0].target, "/options/top_p");
        assert_ne!(replaced.rules[0].id, created.rules[0].id);
    })
    .await;
}

#[tokio::test]
async fn repository_rejects_invalid_write_without_partial_rows() {
    let database = TestDatabase::new_sqlite_default("request-patch-variant-rollback.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8201, 8211).await;
        let invalid = variant_input(
            source.id,
            None,
            None,
            true,
            false,
            vec![rule(
                RequestPatchPlacement::Header,
                "Authorization",
                RequestPatchOperation::Set,
                Some(json!("secret")),
            )],
        );
        assert!(
            RequestPatchVariantRepository::create(&database, &invalid)
                .await
                .is_err()
        );
        assert!(
            RequestPatchVariantRepository::list_by_source(&database, source.id)
                .await
                .expect("variant list should succeed")
                .is_empty()
        );
    })
    .await;
}

#[tokio::test]
async fn repository_enforces_owner_and_suffix_uniqueness_contracts() {
    let database = TestDatabase::new_sqlite_default("request-patch-variant-owners.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8301, 8311).await;
        let (_other_provider, other_source) = seed_provider(&database, 8302, 8312).await;
        let model = crate::database::model::ModelRepository::create(
            &database,
            source.provider_id,
            "model-a",
            None,
            ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .expect("model should be created");
        let first = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                true,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("first suffix should be created");
        let duplicate = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                false,
                vec![body_set("/options/top_p", json!(0.8))],
            ),
        )
        .await;
        assert!(duplicate.is_err());

        let cross_provider = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                other_source.id,
                Some(model.id),
                Some("cross"),
                true,
                false,
                vec![body_set("/options/top_p", json!(0.8))],
            ),
        )
        .await;
        assert!(cross_provider.is_err());
        assert_eq!(first.variant.source_id, source.id);
    })
    .await;
}

#[tokio::test]
async fn repository_soft_delete_removes_active_rules_and_keeps_audit_rows() {
    let database =
        TestDatabase::new_sqlite_default("request-patch-variant-soft-delete.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8401, 8411).await;
        let created = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                false,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("variant should be created");
        let deleted = RequestPatchVariantRepository::soft_delete(&database, created.variant.id)
            .await
            .expect("variant should be deleted");
        assert!(deleted.variant.deleted_at.is_some());
        assert!(
            RequestPatchVariantRepository::get(&database, created.variant.id)
                .await
                .is_err()
        );
        assert!(
            RequestPatchVariantRepository::list_by_source(&database, source.id)
                .await
                .expect("active list should succeed")
                .is_empty()
        );
        let historical = RequestPatchVariantRepository::list_by_source_ids_including_deleted(
            &database,
            &[source.id],
        )
        .await
        .expect("historical list should succeed");
        assert_eq!(historical.len(), 1);
        assert!(historical[0].rules.is_empty());
    })
    .await;
}

#[tokio::test]
async fn replacing_empty_base_variant_retires_the_complete_aggregate() {
    let database = TestDatabase::new_sqlite_default("request-patch-empty-base-delete.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8451, 8461).await;
        let created = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                None,
                true,
                false,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("base Variant should be created");

        let deleted = RequestPatchVariantRepository::replace(
            &database,
            created.variant.id,
            &variant_input(source.id, None, None, true, false, Vec::new()),
        )
        .await
        .expect("empty base replacement should delete the aggregate");

        assert!(deleted.variant.deleted_at.is_some());
        assert!(deleted.rules.is_empty());
        let historical = RequestPatchVariantRepository::list_by_source_ids_including_deleted(
            &database,
            &[source.id],
        )
        .await
        .expect("historical aggregate should load");
        assert_eq!(historical.len(), 1);
        assert!(historical[0].rules.is_empty());
    })
    .await;
}

#[tokio::test]
async fn source_suffix_mutations_reject_post_states_that_break_model_inheritance() {
    let database =
        TestDatabase::new_sqlite_default("request-patch-source-dependent-validation.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8471, 8481).await;
        let model = crate::database::model::ModelRepository::create(
            &database,
            source.provider_id,
            "dependent-model",
            None,
            ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .expect("model should be created");
        let source_variant = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                true,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("source suffix should be created");
        RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                Some(model.id),
                Some("fast"),
                true,
                false,
                Vec::new(),
            ),
        )
        .await
        .expect("empty Model suffix may inherit Source Rules");

        for invalid_replacement in [
            variant_input(
                source.id,
                None,
                Some("fast"),
                false,
                false,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
            variant_input(
                source.id,
                None,
                Some("slow"),
                true,
                true,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        ] {
            assert!(
                RequestPatchVariantRepository::replace(
                    &database,
                    source_variant.variant.id,
                    &invalid_replacement,
                )
                .await
                .is_err()
            );
        }
        assert!(
            RequestPatchVariantRepository::soft_delete(&database, source_variant.variant.id)
                .await
                .is_err()
        );

        let persisted = RequestPatchVariantRepository::get(&database, source_variant.variant.id)
            .await
            .expect("failed mutations must leave the Source suffix intact");
        assert!(persisted.variant.enabled);
        assert_eq!(persisted.variant.suffix.as_deref(), Some("fast"));
    })
    .await;
}

#[tokio::test]
async fn source_reactivation_validates_model_variants_on_the_source() {
    let database =
        TestDatabase::new_sqlite_default("request-patch-source-reactivation.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8491, 8501).await;
        let model = crate::database::model::ModelRepository::create(
            &database,
            source.provider_id,
            "reactivated-model",
            None,
            ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .expect("model should be created");
        let source_variant = RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                true,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("source suffix should be created");
        RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                Some(model.id),
                Some("fast"),
                true,
                false,
                Vec::new(),
            ),
        )
        .await
        .expect("empty Model suffix may inherit Source Rules");
        crate::database::provider::UpstreamSourceRepository::update(
            &database,
            source.id,
            source.provider_id,
            &UpdateUpstreamSourceData {
                base_url: None,
                use_proxy: None,
                is_enabled: Some(false),
                is_default: None,
                updated_at: 2,
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("Source should be disabled");
        RequestPatchVariantRepository::soft_delete(&database, source_variant.variant.id)
            .await
            .expect("dormant Source suffix may be deleted while Source is disabled");

        assert!(
            RequestPatchVariantRepository::validate_source_reactivation(&database, source.id)
                .await
                .is_err(),
            "reactivation must reject the now-empty effective Model suffix"
        );
    })
    .await;
}

#[tokio::test]
async fn repository_preview_reports_conflicts_and_bounded_model_impact_without_writing() {
    let database = TestDatabase::new_sqlite_default("request-patch-variant-preview.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8501, 8511).await;
        let model = crate::database::model::ModelRepository::create(
            &database,
            source.provider_id,
            "preview-model",
            None,
            ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .expect("model should be created");
        RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                true,
                vec![body_set("/options", json!({"temperature": 0.2}))],
            ),
        )
        .await
        .expect("source Variant should be created");

        let preview = RequestPatchVariantRepository::preview(
            &database,
            &variant_input(
                source.id,
                Some(model.id),
                Some("fast"),
                true,
                false,
                vec![body_set("/options/temperature", json!(0.8))],
            ),
            None,
        )
        .await
        .expect("preview should return conflicts as data");
        assert!(!preview.valid);
        assert_eq!(preview.conflicts.len(), 1);
        assert_eq!(
            preview.conflicts[0].existing_suffix.as_deref(),
            Some("fast")
        );
        assert_eq!(preview.affected_model_count, 1);
        assert!(preview.failure_reason.is_some());
        assert!(
            RequestPatchVariantRepository::list_by_model_source(&database, model.id, source.id)
                .await
                .expect("model Variants should load")
                .is_empty()
        );
    })
    .await;
}

#[tokio::test]
async fn repository_preview_rejects_duplicate_variant_identity() {
    let database = TestDatabase::new_sqlite_default("request-patch-preview-identity.sqlite").await;
    (async {
        let (_provider, source) = seed_provider(&database, 8521, 8531).await;
        RequestPatchVariantRepository::create(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                true,
                vec![body_set("/options/temperature", json!(0.2))],
            ),
        )
        .await
        .expect("existing suffix should be created");

        let preview = RequestPatchVariantRepository::preview(
            &database,
            &variant_input(
                source.id,
                None,
                Some("fast"),
                true,
                false,
                vec![body_set("/options/top_p", json!(0.8))],
            ),
            None,
        )
        .await
        .expect("duplicate identity should be reported as Preview data");
        assert!(!preview.valid);
        assert!(
            preview
                .failure_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("owner and suffix"))
        );
    })
    .await;
}
