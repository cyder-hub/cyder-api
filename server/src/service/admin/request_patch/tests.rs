use std::sync::Arc;

use super::RequestPatchAdminService;
use crate::database::TestDatabase;
use crate::database::provider::NewProvider;
use crate::database::provider::NewUpstreamSource;
use crate::database::request_patch::RequestPatchVariantRepository;
use crate::domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use crate::schema::enum_def::{
    ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
};
use crate::service::admin::mutation::AdminMutationRunner;
use crate::service::catalog::CatalogService;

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
async fn aggregate_mutations_invalidate_catalog_and_audit_without_rule_values() {
    let database = TestDatabase::new_sqlite_default("admin-request-patch-aggregate.sqlite").await;
    let runtime = database.runtime();
    (async {
        crate::database::provider::ProviderRepository::create(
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
        assert!(runner.drain_audit_events().is_empty());

        let created = service
            .create_source_variant(9102, variant_input(9102, "/options/temperature"))
            .await
            .expect("variant create should commit");
        let events = runner.drain_audit_events();
        let event = events
            .iter()
            .find(|event| event.event_name() == "manager.source_request_patch_variant_created")
            .expect("create should emit an audit event");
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
                .all(|field| { field.key() != "value_json" && field.key() != "target" })
        );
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
            runner.drain_audit_events().iter().any(|event| {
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
            runner.drain_audit_events().iter().any(|event| {
                event.event_name() == "manager.source_request_patch_variant_deleted"
            })
        );
    })
    .await;
}
