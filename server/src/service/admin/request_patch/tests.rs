use std::sync::Arc;

use super::RequestPatchAdminService;
use crate::service::admin::mutation::AdminMutationRunner;
use crate::service::catalog::CatalogService;
use cyder_database::TestDatabase;
use cyder_database::provider::NewProvider;
use cyder_database::provider::NewUpstreamSource;
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_domain::enums::{
    BillingMode, ModelKind, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
    UpstreamProfileType,
};
use cyder_domain::logical_model::CreateLogicalModelInput;
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};

fn variant_input(source_id: i64, target: &str) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        source_id,
        model_id: None,
        suffix: Some("fast".to_string()),
        enabled: true,
        expose_in_models: true,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: target.to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(0.2))),
            description: Some("operator temperature override".to_string()),
        }],
    }
}

#[tokio::test]
async fn aggregate_mutations_invalidate_catalog_and_mutation_event_without_rule_values() {
    let database = TestDatabase::new_sqlite_default("admin-request-patch-aggregate.sqlite").await;
    let runtime = database.runtime();
    (async {
        cyder_database::provider::ProviderRepository::create(
            &runtime,
            &NewProvider {
                id: 9101,
                provider_key: "request-patch-admin".to_string(),
                name: "Request Patch Admin".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: 9102,
                provider_id: 9101,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://request-patch-admin.example/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("provider should be seeded");
        let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = RequestPatchAdminService::new(Arc::clone(&runner));

        let preview_error = service
            .preview_source_variant(
                9102,
                RequestPatchVariantInput {
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Header,
                        target: "authorization".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(serde_json::json!("Bearer preview"))),
                        description: None,
                    }],
                    ..variant_input(9102, "/options/temperature")
                },
                None,
            )
            .await
            .expect_err("reserved targets must fail Preview without an override");
        assert!(format!("{preview_error:?}").contains("reserved"));
        assert!(
            RequestPatchVariantRepository::list_by_source(&runtime, 9102)
                .await
                .expect("preview should not write")
                .is_empty()
        );
        assert!(runner.drain_mutation_events().is_empty());

        let created = service
            .create_source_variant(9102, variant_input(9102, "/options/temperature"))
            .await
            .expect("variant create should commit");
        let events = runner.drain_mutation_events();
        let event = events
            .iter()
            .find(|event| event.event_name() == "manager.source_request_patch_variant_created")
            .expect("create should emit an event event");
        assert!(
            event
                .fields()
                .iter()
                .any(|field| { field.key() == "rule_count" && field.value() == "1" })
        );
        assert!(
            event
                .fields()
                .iter()
                .any(|field| { field.key() == "upstream_source_id" && field.value() == "9102" })
        );
        assert!(event.fields().iter().all(|field| {
            !matches!(
                field.key(),
                "source_id" | "value_json" | "target" | "description" | "message"
            )
        }));
        let catalog_snapshot = catalog
            .get_models_catalog()
            .await
            .expect("catalog should reload after invalidation");
        assert_eq!(catalog_snapshot.request_patch_variants.len(), 1);

        let updated = service
            .update_source_variant(
                9102,
                created.variant.id,
                variant_input(9102, "/options/top_p"),
            )
            .await
            .expect("variant update should commit");
        assert_eq!(updated.rules[0].target, "/options/top_p");
        assert!(
            runner.drain_mutation_events().iter().any(|event| {
                event.event_name() == "manager.source_request_patch_variant_updated"
            })
        );

        service
            .delete_source_variant(9102, created.variant.id)
            .await
            .expect("variant delete should commit");
        assert!(
            service
                .list_source_variants(9102)
                .await
                .expect("active variants should load")
                .is_empty()
        );
        assert!(
            runner.drain_mutation_events().iter().any(|event| {
                event.event_name() == "manager.source_request_patch_variant_deleted"
            })
        );
    })
    .await;
}

#[tokio::test]
async fn r53_destructive_suffix_mutations_use_admin_preview_apply_and_catalog_fence() {
    let database = TestDatabase::new_sqlite_default("r53-admin-request-patch-apply.sqlite").await;
    let runtime = database.runtime();
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: 9201,
            provider_key: "r53-request-patch-admin".to_string(),
            name: "R5.3 Request Patch Admin".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: 9202,
            provider_id: 9201,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://r53-request-patch-admin.example/v1".to_string(),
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
        9201,
        "physical-chat",
        None,
        ModelKind::Chat,
        BillingMode::Metered,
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
    let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = RequestPatchAdminService::new(Arc::clone(&runner));

    let created = service
        .create_source_variant(9202, variant_input(9202, "/options/temperature"))
        .await
        .unwrap();
    runner.drain_mutation_events();
    let mut rule_only = variant_input(9202, "/options/top_p");
    rule_only.expose_in_models = false;
    service
        .update_source_variant(9202, created.variant.id, rule_only)
        .await
        .expect("rule/expose-only Admin update should commit directly");
    assert_eq!(
        catalog
            .get_models_catalog()
            .await
            .unwrap()
            .request_patch_variants[0]
            .rules[0]
            .target,
        "/options/top_p"
    );

    let mut renamed = variant_input(9202, "/options/top_p");
    renamed.suffix = Some("slow".to_string());
    assert!(matches!(
        service
            .update_source_variant(9202, created.variant.id, renamed.clone())
            .await,
        Err(super::RequestPatchAdminError::Mutation(
            cyder_database::request_patch::RequestPatchMutationError::PreviewRequired { .. }
        ))
    ));
    let preview = service
        .preview_source_variant_public_name_mutation(9202, created.variant.id, renamed.clone())
        .await
        .unwrap();
    let applied = service
        .apply_source_variant_public_name_mutation(
            9202,
            created.variant.id,
            renamed,
            preview.impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(applied.variant.current_suffix.as_deref(), Some("slow"));
    assert!(
        runner
            .drain_mutation_events()
            .iter()
            .any(|event| { event.event_name() == "manager.source_request_patch_variant_updated" })
    );

    let preview = service
        .preview_source_variant_deletion(9202, created.variant.id)
        .await
        .unwrap();
    service
        .apply_source_variant_deletion(
            9202,
            created.variant.id,
            preview.impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert!(service.list_source_variants(9202).await.unwrap().is_empty());
    assert!(
        runner
            .drain_mutation_events()
            .iter()
            .any(|event| { event.event_name() == "manager.source_request_patch_variant_deleted" })
    );
}
