use super::*;
use crate::TestDatabase;
use crate::model_source_binding::ModelSourceBindingRepository;
use crate::provider::{NewProvider, NewUpstreamSource};
use cyder_domain::enums::{ModelKind, ProviderApiKeyMode, UpstreamProfileType};
use cyder_domain::model::ModelSourceConfig;
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use serde_json::json;

async fn seed_source(database: &DatabaseRuntime, provider_id: i64, source_id: i64) {
    crate::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id: provider_id,
            provider_key: format!("patch-provider-{provider_id}"),
            name: format!("Patch Provider {provider_id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: source_id,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .expect("Source fixture should persist");
}

fn input(source_id: i64, suffix: Option<&str>, target: &str) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        source_id,
        model_id: None,
        suffix: suffix.map(str::to_string),
        enabled: true,
        expose_in_models: false,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: target.to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(json!(0.2))),
            description: None,
        }],
    }
}

#[tokio::test]
async fn terminal_variant_create_persists_version_and_ordinal_identity() {
    let database = TestDatabase::new_sqlite_default("patch-terminal-create.sqlite").await;
    seed_source(&database, 8101, 8111).await;
    let created = RequestPatchVariantRepository::create(
        &database,
        &input(8111, Some("fast"), "/options/temperature"),
    )
    .await
    .expect("Variant should persist");

    assert_eq!(
        created.variant.current_version_id,
        created.rules[0].version_id
    );
    assert_eq!(created.variant.current_suffix.as_deref(), Some("fast"));
    assert_eq!(created.variant.revision, 0);
    assert_eq!(created.rules[0].ordinal, 1);
    assert_eq!(created.rules[0].target, "/options/temperature");
}

#[tokio::test]
async fn terminal_replace_appends_version_and_preserves_root_identity() {
    let database = TestDatabase::new_sqlite_default("patch-terminal-replace.sqlite").await;
    seed_source(&database, 8201, 8211).await;
    let created = RequestPatchVariantRepository::create(
        &database,
        &input(8211, None, "/options/temperature"),
    )
    .await
    .unwrap();
    let replaced = RequestPatchVariantRepository::replace(
        &database,
        created.variant.id,
        &input(8211, None, "/options/top_p"),
    )
    .await
    .unwrap();

    assert_eq!(replaced.variant.id, created.variant.id);
    assert_eq!(replaced.variant.revision, created.variant.revision + 1);
    assert_ne!(
        replaced.variant.current_version_id,
        created.variant.current_version_id
    );
    assert_eq!(replaced.rules[0].ordinal, 1);
    assert_eq!(replaced.rules[0].target, "/options/top_p");
}

#[tokio::test]
async fn preview_reports_body_ancestor_conflict_without_writing() {
    let database = TestDatabase::new_sqlite_default("patch-terminal-preview.sqlite").await;
    seed_source(&database, 8301, 8311).await;
    RequestPatchVariantRepository::create(&database, &input(8311, Some("fast"), "/options"))
        .await
        .unwrap();
    let preview = RequestPatchVariantRepository::preview(
        &database,
        &input(8311, Some("fast"), "/options/temperature"),
        None,
    )
    .await
    .unwrap();
    assert!(!preview.valid);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(
        RequestPatchVariantRepository::list_by_source(&database, 8311)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn model_scoped_variant_requires_current_source_binding() {
    let database = TestDatabase::new_sqlite_default("patch-terminal-scope.sqlite").await;
    seed_source(&database, 8401, 8411).await;
    seed_source(&database, 8402, 8412).await;
    let model = crate::model::ModelRepository::create(
        &database,
        8401,
        "patch-model",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let mut cross_provider = input(8412, Some("fast"), "/options/temperature");
    cross_provider.model_id = Some(model.id);
    assert!(
        RequestPatchVariantRepository::create(&database, &cross_provider)
            .await
            .is_err()
    );
    assert!(
        RequestPatchVariantRepository::list_by_source(&database, 8412)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn model_source_reactivation_validates_the_candidate_binding() {
    let database = TestDatabase::new_sqlite_default("patch-terminal-reactivation.sqlite").await;
    seed_source(&database, 8501, 8511).await;
    let model = crate::model::ModelRepository::create(
        &database,
        8501,
        "patch-reactivation-model",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let mut model_patch = input(8511, None, "/options/temperature");
    model_patch.model_id = Some(model.id);
    RequestPatchVariantRepository::create(&database, &model_patch)
        .await
        .unwrap();
    let empty_config = ModelSourceConfig::explicit(Vec::new());
    let preview =
        ModelSourceBindingRepository::preview_replace_for_model(&database, model.id, &empty_config)
            .await
            .unwrap();
    ModelSourceBindingRepository::apply_replace_for_model(
        &database,
        model.id,
        &empty_config,
        preview.public_name_impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();

    RequestPatchVariantRepository::validate_model_source_reactivation(&database, model.id, &[8511])
        .await
        .expect("candidate Source binding should be validated as the post-change state");
}
