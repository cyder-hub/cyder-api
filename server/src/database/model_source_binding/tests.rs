use super::*;
use crate::database::TestDatabase;
use crate::database::provider::{NewProvider, NewUpstreamSource};
use crate::schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType};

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

#[tokio::test]
async fn repository_validates_and_atomically_replaces_model_sources() {
    let database = TestDatabase::new_sqlite_default("model-source-binding.sqlite").await;
    let runtime = database.runtime();
    crate::database::provider::ProviderRepository::create_optional(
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
    let second = crate::database::provider::UpstreamSourceRepository::create(
        runtime.as_ref(),
        &second_source,
    )
    .await
    .expect("second source should be created");
    assert_eq!(second.id, 7102);

    let model = crate::database::model::ModelRepository::create_with_source_config(
        runtime.as_ref(),
        7001,
        "model-a",
        None,
        crate::schema::enum_def::ModelKind::Chat,
        crate::schema::enum_def::BillingMode::Metered,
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
    ModelSourceBindingRepository::replace_for_model(runtime.as_ref(), model.id, &invalid)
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
        ModelSourceBindingRepository::replace_for_model(runtime.as_ref(), model.id, &duplicate)
            .await,
        Err(PersistenceError::ParamInvalid(_))
    ));
    assert_eq!(
        ModelSourceBindingRepository::list_all_by_model_id(runtime.as_ref(), model.id)
            .await
            .expect("rollback should preserve row")
            .len(),
        1
    );

    ModelSourceBindingRepository::replace_for_model(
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
    crate::database::provider::ProviderRepository::create_optional(
        runtime.as_ref(),
        &provider_input(7201, "provider-b"),
        Some(&source_input(7201, 7201, true)),
    )
    .await
    .expect("provider should be created");
    crate::database::provider::UpstreamSourceRepository::update(
        runtime.as_ref(),
        7201,
        7201,
        &crate::database::provider::UpdateUpstreamSourceData {
            base_url: None,
            use_proxy: None,
            is_enabled: Some(false),
            is_default: Some(false),
            updated_at: 2,
            ..crate::database::provider::UpdateUpstreamSourceData::test_defaults()
        },
    )
    .await
    .expect("source should be disabled");

    let model = crate::database::model::ModelRepository::create_with_source_config(
        runtime.as_ref(),
        7201,
        "model-b",
        None,
        crate::schema::enum_def::ModelKind::Chat,
        crate::schema::enum_def::BillingMode::Metered,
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
    crate::database::provider::UpstreamSourceRepository::delete(runtime.as_ref(), 7201, 7201)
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
        ModelSourceBindingRepository::replace_for_model(
            runtime.as_ref(),
            model.id,
            &ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
                source_id: 7201,
                is_default: true,
            }])
        )
        .await,
        Err(PersistenceError::ParamInvalid(_))
    ));
    assert_eq!(
        ModelSourceBindingRepository::list_all_by_model_id(runtime.as_ref(), model.id)
            .await
            .expect("hidden tombstone should remain")
            .len(),
        1
    );
}
