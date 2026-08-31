use super::*;
use crate::TestDatabase;
use crate::provider::{NewProvider, NewUpstreamSource};
use cyder_domain::enums::{
    ModelKind, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
    UpstreamProfileType,
};
use cyder_domain::logical_model::CreateLogicalModelInput;
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};

fn provider_input(id: i64, key: &str) -> NewProvider {
    NewProvider {
        id,
        provider_key: key.to_string(),
        name: key.to_string(),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
        provider_api_key_mode: ProviderApiKeyMode::Queue,
    }
}

fn source_input(id: i64, provider_id: i64, is_default: bool) -> NewUpstreamSource {
    NewUpstreamSource {
        id,
        provider_id,
        profile_type: UpstreamProfileType::Openai,
        base_url: format!("https://example.com/{id}"),
        use_proxy: false,
        is_enabled: true,
        is_default,
        created_at: 1,
        updated_at: 1,
        ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
    }
}

async fn apply_source_config(
    database: &DatabaseRuntime,
    model_id: i64,
    config: &ModelSourceConfig,
) -> Result<ModelSourceConfig, ModelSourceConfigMutationError> {
    let preview =
        ModelSourceBindingRepository::preview_replace_for_model(database, model_id, config).await?;
    ModelSourceBindingRepository::apply_replace_for_model(
        database,
        model_id,
        config,
        preview.public_name_impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
}

async fn apply_source_delete(
    database: &DatabaseRuntime,
    source_id: i64,
    provider_id: i64,
) -> Result<cyder_domain::provider::UpstreamSource, crate::provider::SourceDeletionError> {
    let preview =
        crate::provider::UpstreamSourceRepository::preview_delete(database, source_id, provider_id)
            .await?;
    crate::provider::UpstreamSourceRepository::apply_delete(
        database,
        source_id,
        provider_id,
        preview.public_name_impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
}

#[tokio::test]
async fn repository_validates_and_atomically_replaces_model_sources() {
    let database = TestDatabase::new_sqlite_default("model-source-binding.sqlite").await;
    let runtime = database.runtime();
    crate::provider::ProviderRepository::create_optional(
        runtime.as_ref(),
        &provider_input(7001, "provider-a"),
        Some(&source_input(7101, 7001, true)),
    )
    .await
    .expect("provider should be created");
    let mut second_source = source_input(7102, 7001, false);
    second_source.profile_type = UpstreamProfileType::Anthropic;
    second_source.chat_completions_enabled = None;
    second_source.chat_completions_path_override = None;
    second_source.embeddings_enabled = None;
    second_source.embeddings_path_override = None;
    second_source.rerank_enabled = None;
    second_source.rerank_path_override = None;
    let second =
        crate::provider::UpstreamSourceRepository::create(runtime.as_ref(), &second_source)
            .await
            .expect("second source should be created");
    assert_eq!(second.id, 7102);

    let model = crate::model::ModelRepository::create_with_source_config(
        runtime.as_ref(),
        7001,
        "model-a",
        None,
        cyder_domain::enums::ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
        Some(&ModelSourceConfig::explicit(vec![
            ModelSourceBindingInput {
                source_id: 7102,
                is_default: true,
            },
        ])),
    )
    .await
    .expect("model with explicit source config should be created");
    assert_eq!(
        ModelSourceBindingRepository::get_config(runtime.as_ref(), model.id)
            .await
            .expect("config should load"),
        ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: 7102,
            is_default: true,
        }])
    );

    let invalid = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
        source_id: 7102,
        is_default: false,
    }]);
    apply_source_config(runtime.as_ref(), model.id, &invalid)
        .await
        .expect("valid replacement should succeed");
    assert!(
        !ModelSourceBindingRepository::list_all_by_model_id(runtime.as_ref(), model.id)
            .await
            .expect("all bindings should load")
            .first()
            .expect("one binding should remain")
            .is_default
    );

    let duplicate = ModelSourceConfig::explicit(vec![
        ModelSourceBindingInput {
            source_id: 7101,
            is_default: false,
        },
        ModelSourceBindingInput {
            source_id: 7101,
            is_default: true,
        },
    ]);
    assert!(matches!(
        ModelSourceBindingRepository::preview_replace_for_model(
            runtime.as_ref(),
            model.id,
            &duplicate,
        )
        .await,
        Err(ModelSourceConfigMutationError::Persistence(
            PersistenceError::ParamInvalid(_)
        ))
    ));
    assert_eq!(
        ModelSourceBindingRepository::list_all_by_model_id(runtime.as_ref(), model.id)
            .await
            .expect("rollback should preserve row")
            .len(),
        1
    );

    apply_source_config(
        runtime.as_ref(),
        model.id,
        &ModelSourceConfig::inherit_all(),
    )
    .await
    .expect("inherit mode should clear bindings");
    assert!(
        ModelSourceBindingRepository::list_all_by_model_id(runtime.as_ref(), model.id)
            .await
            .expect("bindings should load")
            .is_empty()
    );
}

#[tokio::test]
async fn disabled_sources_are_allowed_but_deleted_sources_are_not() {
    let database = TestDatabase::new_sqlite_default("model-source-disabled.sqlite").await;
    let runtime = database.runtime();
    crate::provider::ProviderRepository::create_optional(
        runtime.as_ref(),
        &provider_input(7201, "provider-b"),
        Some(&source_input(7201, 7201, true)),
    )
    .await
    .expect("provider should be created");
    crate::provider::UpstreamSourceRepository::update(
        runtime.as_ref(),
        7201,
        7201,
        &crate::provider::UpdateUpstreamSourceData {
            base_url: None,
            use_proxy: None,
            is_enabled: Some(false),
            is_default: Some(false),
            updated_at: 2,
            ..crate::provider::UpdateUpstreamSourceData::test_defaults()
        },
    )
    .await
    .expect("source should be disabled");

    let model = crate::model::ModelRepository::create_with_source_config(
        runtime.as_ref(),
        7201,
        "model-b",
        None,
        cyder_domain::enums::ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
        Some(&ModelSourceConfig::explicit(vec![
            ModelSourceBindingInput {
                source_id: 7201,
                is_default: true,
            },
        ])),
    )
    .await
    .expect("disabled source should remain bindable");
    apply_source_delete(runtime.as_ref(), 7201, 7201)
        .await
        .expect("source should be soft deleted");
    assert!(
        ModelSourceBindingRepository::get_config(runtime.as_ref(), model.id)
            .await
            .expect("visible config should load")
            .bindings
            .is_empty()
    );
    assert!(matches!(
        ModelSourceBindingRepository::preview_replace_for_model(
            runtime.as_ref(),
            model.id,
            &ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
                source_id: 7201,
                is_default: true,
            }])
        )
        .await,
        Err(ModelSourceConfigMutationError::Persistence(
            PersistenceError::ParamInvalid(_)
        ))
    ));
    assert!(
        ModelSourceBindingRepository::list_all_by_model_id(runtime.as_ref(), model.id)
            .await
            .expect("deleted Source bindings should load")
            .is_empty(),
        "Source deletion must remove every binding to the deleted Source"
    );
}

#[tokio::test]
async fn r53_source_config_and_source_delete_share_registry_preview_apply_contract() {
    let database = TestDatabase::new_sqlite_default("r53-model-source-public-names.sqlite").await;
    let runtime = database.runtime();
    crate::provider::ProviderRepository::create_optional(
        runtime.as_ref(),
        &provider_input(7301, "provider-r53"),
        Some(&source_input(7311, 7301, true)),
    )
    .await
    .unwrap();
    let mut second_source = source_input(7312, 7301, false);
    second_source.profile_type = UpstreamProfileType::Anthropic;
    second_source.chat_completions_enabled = None;
    second_source.chat_completions_path_override = None;
    second_source.embeddings_enabled = None;
    second_source.embeddings_path_override = None;
    second_source.rerank_enabled = None;
    second_source.rerank_path_override = None;
    crate::provider::UpstreamSourceRepository::create(runtime.as_ref(), &second_source)
        .await
        .unwrap();
    let model = crate::model::ModelRepository::create(
        runtime.as_ref(),
        7301,
        "physical-chat",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    crate::logical_model::LogicalModelRepository::create(
        runtime.as_ref(),
        CreateLogicalModelInput {
            name: "chat".to_string(),
            description: None,
            target_model_id: model.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    for (source_id, suffix) in [(7311, "fast"), (7312, "slow")] {
        crate::request_patch::RequestPatchVariantRepository::create(
            runtime.as_ref(),
            &RequestPatchVariantInput {
                source_id,
                model_id: None,
                suffix: Some(suffix.to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: format!("/options/{suffix}"),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!(true))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    }

    let explicit_first = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
        source_id: 7311,
        is_default: true,
    }]);
    assert!(matches!(
        ModelSourceBindingRepository::replace_for_model(
            runtime.as_ref(),
            model.id,
            &explicit_first,
        )
        .await,
        Err(ModelSourceConfigMutationError::PreviewRequired { .. })
    ));
    let stale_preview = ModelSourceBindingRepository::preview_replace_for_model(
        runtime.as_ref(),
        model.id,
        &explicit_first,
    )
    .await
    .unwrap();
    assert!(
        stale_preview
            .public_name_impact
            .removed_entries()
            .iter()
            .any(|entry| entry.public_name == "chat-slow")
    );
    database
        .execute_unbounded_fixture_batch(
            "UPDATE upstream_source SET updated_at=updated_at+1 WHERE id=7312;",
        )
        .await;
    assert!(matches!(
        ModelSourceBindingRepository::apply_replace_for_model(
            runtime.as_ref(),
            model.id,
            &explicit_first,
            stale_preview.public_name_impact.contract_version(),
            stale_preview.state_fingerprint,
        )
        .await,
        Err(ModelSourceConfigMutationError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::StateConflict { .. }
        ))
    ));
    assert_eq!(
        ModelSourceBindingRepository::get_config(runtime.as_ref(), model.id)
            .await
            .unwrap(),
        ModelSourceConfig::inherit_all()
    );
    apply_source_config(runtime.as_ref(), model.id, &explicit_first)
        .await
        .unwrap();

    let inherit_preview = ModelSourceBindingRepository::preview_replace_for_model(
        runtime.as_ref(),
        model.id,
        &ModelSourceConfig::inherit_all(),
    )
    .await
    .unwrap();
    assert!(
        inherit_preview
            .public_name_impact
            .added_entries()
            .iter()
            .any(|entry| entry.public_name == "chat-slow")
    );
    ModelSourceBindingRepository::apply_replace_for_model(
        runtime.as_ref(),
        model.id,
        &ModelSourceConfig::inherit_all(),
        inherit_preview.public_name_impact.contract_version(),
        inherit_preview.state_fingerprint,
    )
    .await
    .unwrap();
    let ordered = ModelSourceConfig::explicit(vec![
        ModelSourceBindingInput {
            source_id: 7311,
            is_default: true,
        },
        ModelSourceBindingInput {
            source_id: 7312,
            is_default: false,
        },
    ]);
    let reversed = ModelSourceConfig::explicit(vec![
        ModelSourceBindingInput {
            source_id: 7312,
            is_default: false,
        },
        ModelSourceBindingInput {
            source_id: 7311,
            is_default: true,
        },
    ]);
    let ordered_preview = ModelSourceBindingRepository::preview_replace_for_model(
        runtime.as_ref(),
        model.id,
        &ordered,
    )
    .await
    .unwrap();
    let reversed_preview = ModelSourceBindingRepository::preview_replace_for_model(
        runtime.as_ref(),
        model.id,
        &reversed,
    )
    .await
    .unwrap();
    assert_eq!(
        ordered_preview.state_fingerprint, reversed_preview.state_fingerprint,
        "binding input order must not change the canonical projection"
    );
    apply_source_config(runtime.as_ref(), model.id, &explicit_first)
        .await
        .unwrap();

    let other_model = crate::model::ModelRepository::create_with_source_config(
        runtime.as_ref(),
        7301,
        "physical-other",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
        Some(&ModelSourceConfig::explicit(vec![
            ModelSourceBindingInput {
                source_id: 7312,
                is_default: true,
            },
        ])),
    )
    .await
    .unwrap();
    crate::logical_model::LogicalModelRepository::create(
        runtime.as_ref(),
        CreateLogicalModelInput {
            name: "other".to_string(),
            description: None,
            target_model_id: other_model.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    crate::provider::UpstreamSourceRepository::update(
        runtime.as_ref(),
        7312,
        7301,
        &crate::provider::UpdateUpstreamSourceData {
            is_enabled: Some(false),
            is_default: Some(false),
            updated_at: 20,
            ..crate::provider::UpdateUpstreamSourceData::test_defaults()
        },
    )
    .await
    .unwrap();
    assert!(
        crate::logical_public_name::LogicalPublicNameRepository::report(runtime.as_ref())
            .await
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.public_name == "other-slow"),
        "disabled Source must remain declared"
    );
    assert!(matches!(
        crate::provider::UpstreamSourceRepository::delete(runtime.as_ref(), 7312, 7301).await,
        Err(crate::provider::SourceDeletionError::PreviewRequired { .. })
    ));
    let stale_delete =
        crate::provider::UpstreamSourceRepository::preview_delete(runtime.as_ref(), 7312, 7301)
            .await
            .unwrap();
    assert!(
        stale_delete
            .public_name_impact
            .removed_entries()
            .iter()
            .any(|entry| entry.public_name == "other-slow")
    );
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE model_source_binding SET updated_at=updated_at+1 WHERE model_id={};",
            other_model.id
        ))
        .await;
    assert!(matches!(
        crate::provider::UpstreamSourceRepository::apply_delete(
            runtime.as_ref(),
            7312,
            7301,
            stale_delete.public_name_impact.contract_version(),
            stale_delete.state_fingerprint,
        )
        .await,
        Err(crate::provider::SourceDeletionError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::StateConflict { .. }
        ))
    ));
    assert!(
        crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
            runtime.as_ref(),
            7312,
            7301,
        )
        .await
        .is_ok()
    );
    let rollback_preview =
        crate::provider::UpstreamSourceRepository::preview_delete(runtime.as_ref(), 7312, 7301)
            .await
            .unwrap();
    database
        .execute_sqlite_batch(
            "CREATE TRIGGER fail_r53_source_variant_delete
             BEFORE UPDATE ON request_patch_variant
             WHEN OLD.source_id = 7312
             BEGIN
                 SELECT RAISE(ABORT, 'injected Source deletion failure');
             END;",
        )
        .await
        .unwrap();
    assert!(matches!(
        crate::provider::UpstreamSourceRepository::apply_delete(
            runtime.as_ref(),
            7312,
            7301,
            rollback_preview.public_name_impact.contract_version(),
            rollback_preview.state_fingerprint,
        )
        .await,
        Err(crate::provider::SourceDeletionError::Persistence(
            PersistenceError::DatabaseFatal(_)
        ))
    ));
    assert!(
        crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
            runtime.as_ref(),
            7312,
            7301,
        )
        .await
        .is_ok(),
        "a dependent write failure must roll back the Source soft-delete"
    );
    database
        .execute_sqlite_batch("DROP TRIGGER fail_r53_source_variant_delete;")
        .await
        .unwrap();
    apply_source_delete(runtime.as_ref(), 7312, 7301)
        .await
        .unwrap();
    assert!(
        !crate::logical_public_name::LogicalPublicNameRepository::report(runtime.as_ref())
            .await
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.public_name == "other-slow")
    );
}
