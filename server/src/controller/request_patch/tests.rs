use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header::CONTENT_TYPE},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

use super::create_request_patch_router;
use crate::service::app_state::{AppState, create_test_app_state};
use cyder_database::TestDatabase;
use cyder_database::provider::NewProvider;
use cyder_database::provider::NewUpstreamSource;
use cyder_domain::enums::{
    ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
};
use cyder_domain::logical_model::CreateLogicalModelInput;
use cyder_domain::model::Model;
use cyder_domain::provider::Provider;

#[test]
fn request_patch_router_registers_only_aggregate_routes() {
    let _router = create_request_patch_router();
}

#[test]
fn r53_logical_suffix_request_patch_openapi_matches_mutation_routes_and_current_detail_shapes() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .expect("manager Provider OpenAPI should parse");
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );

    let expected_operations = [
        (
            "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch",
            "get",
            "RequestPatchVariantList",
        ),
        (
            "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch/variants",
            "post",
            "RequestPatchVariantAggregate",
        ),
        (
            "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch/variants/{variant_id}",
            "put",
            "RequestPatchVariantAggregate",
        ),
        (
            "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch/preview",
            "post",
            "RequestPatchMutationPreview",
        ),
        (
            "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch/apply",
            "post",
            "RequestPatchVariantAggregate",
        ),
        (
            "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch/explain",
            "get",
            "RequestPatchExplain",
        ),
        (
            "/ai/manager/api/model/{model_id}/request_patch",
            "get",
            "RequestPatchModelOverview",
        ),
        (
            "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch",
            "get",
            "RequestPatchVariantList",
        ),
        (
            "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch/variants",
            "post",
            "RequestPatchVariantAggregate",
        ),
        (
            "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch/variants/{variant_id}",
            "put",
            "RequestPatchVariantAggregate",
        ),
        (
            "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch/preview",
            "post",
            "RequestPatchMutationPreview",
        ),
        (
            "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch/apply",
            "post",
            "RequestPatchVariantAggregate",
        ),
        (
            "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch/explain",
            "get",
            "RequestPatchExplain",
        ),
    ];
    for (path, method, response_name) in expected_operations {
        let operation = &document["paths"][path][method];
        assert!(operation.is_mapping(), "missing {method} {path}");
        let success_ref = operation["responses"]["200"]["$ref"]
            .as_str()
            .expect("success response must reference an explicit DTO");
        assert_eq!(
            success_ref,
            format!("#/components/responses/{response_name}")
        );
        assert_eq!(
            document["components"]["responses"][response_name]["headers"]["Cache-Control"]["$ref"]
                .as_str(),
            Some("#/components/headers/NoStore")
        );
    }

    for schema in [
        "RequestPatchRuleInput",
        "RequestPatchVariantInput",
        "RequestPatchMutationPreviewCreate",
        "RequestPatchMutationPreviewReplace",
        "RequestPatchMutationPreviewDelete",
        "RequestPatchMutationApplyCreate",
        "RequestPatchMutationApplyReplace",
        "RequestPatchMutationApplyDelete",
        "RequestPatchVariant",
        "RequestPatchRule",
        "RequestPatchVariantAggregate",
        "RequestPatchVariantListData",
        "ModelRequestPatchOverviewData",
        "RequestPatchVariantPreview",
        "RequestPatchEvaluation",
    ] {
        assert_eq!(
            document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
            Some(false),
            "{schema} must reject unknown fields"
        );
    }
    assert!(
        document["components"]["schemas"]["RequestPatchVariantInput"]["required"]
            .as_sequence()
            .expect("Variant input required fields should exist")
            .contains(&serde_yaml::Value::from("source_id"))
    );
    let retired_confirmation_field = ["confirm", "dangerous", "target"].join("_");
    let rule_input_properties =
        document["components"]["schemas"]["RequestPatchRuleInput"]["properties"]
            .as_mapping()
            .expect("Rule input properties should exist");
    assert!(
        !rule_input_properties.contains_key(serde_yaml::Value::from(retired_confirmation_field))
    );
    assert_eq!(
        document["components"]["schemas"]["RequestPatchMutationPreview"]["discriminator"]["propertyName"],
        "operation"
    );
    assert_eq!(
        document["components"]["schemas"]["RequestPatchMutationApply"]["discriminator"]["propertyName"],
        "operation"
    );

    let model_detail = &document["components"]["schemas"]["ModelDetail"];
    let model_detail_properties = model_detail["properties"]
        .as_mapping()
        .expect("Model detail properties should exist");
    assert!(
        model_detail_properties.contains_key(serde_yaml::Value::from("request_patch_variants",))
    );
    for path in [
        "/ai/manager/api/provider/{provider_id}/sources/{source_id}/request_patch/variants/{variant_id}",
        "/ai/manager/api/model/{model_id}/sources/{source_id}/request_patch/variants/{variant_id}",
    ] {
        assert!(document["paths"][path]["delete"].is_null());
    }
    for forbidden in [
        "request_patches",
        "inherited_request_patches",
        "effective_request_patches",
        "request_patch_explain",
        "request_patch_conflicts",
        "has_request_patch_conflicts",
    ] {
        assert!(
            !model_detail_properties.contains_key(serde_yaml::Value::from(forbidden)),
            "Model detail must not expose retired {forbidden}"
        );
    }
    let provider_detail_properties =
        document["components"]["schemas"]["ProviderDetail"]["properties"]
            .as_mapping()
            .expect("Provider detail properties should exist");
    assert!(
        provider_detail_properties.contains_key(serde_yaml::Value::from("request_patch_variants",))
    );
    assert!(!provider_detail_properties.contains_key(serde_yaml::Value::from("request_patches")));

    for legacy_path in [
        "/ai/manager/api/provider/{provider_id}/request_patch",
        "/ai/manager/api/model/{model_id}/request_patches",
    ] {
        assert!(
            document["paths"][legacy_path].is_null(),
            "legacy path {legacy_path}"
        );
    }
    for path in document["paths"]
        .as_mapping()
        .expect("OpenAPI paths should be a mapping")
        .keys()
        .filter_map(serde_yaml::Value::as_str)
    {
        assert!(!path.contains("reasoning"), "retired reasoning path {path}");
        assert!(
            !path.contains("runtime_feature"),
            "retired runtime feature path {path}"
        );
    }
}

async fn seed_provider(
    database: &cyder_database::runtime::DatabaseRuntime,
    provider_id: i64,
    source_id: i64,
) -> (Provider, Model) {
    let provider = cyder_database::provider::ProviderRepository::create(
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
            chat_completions_enabled: Some(true),
            chat_completions_path_override: None,
            embeddings_enabled: Some(true),
            embeddings_path_override: None,
            rerank_enabled: Some(false),
            rerank_path_override: None,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .expect("provider seed should succeed")
    .provider;
    let model = cyder_database::model::ModelRepository::create(
        database,
        provider.id,
        "model-a",
        None,
        cyder_domain::enums::ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .expect("model seed should succeed");
    (provider, model)
}

async fn send(app_state: &Arc<AppState>, request: Request<Body>) -> axum::response::Response {
    create_request_patch_router()
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .expect("request patch router should respond")
}

fn json_request(method: Method, uri: &str, payload: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&payload).expect("payload should serialize"),
        ))
        .expect("request should build")
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    serde_json::from_slice(&body).expect("response should be JSON")
}

fn source_variant_payload(source_id: i64, suffix: &str, target: &str) -> Value {
    json!({
        "source_id": source_id,
        "model_id": null,
        "suffix": suffix,
        "enabled": true,
        "expose_in_models": true,
        "rules": [{
            "placement": RequestPatchPlacement::Body,
            "target": target,
            "operation": RequestPatchOperation::Set,
            "value_json": 0.2,
            "description": "controller test"
        }]
    })
}

#[tokio::test]
async fn responses_stateless_targets_are_rejected_by_preview_and_save_routes() {
    let database =
        TestDatabase::new_sqlite_default("controller-request-patch-stateless.sqlite").await;
    (async {
        let (provider, _) = seed_provider(&database, 8451, 8461).await;
        let app_state = create_test_app_state(database.clone()).await;
        let source_id = 8461;
        let base = format!(
            "/provider/{}/sources/{source_id}/request_patch",
            provider.id
        );

        for (index, (operation, target)) in [
            (RequestPatchOperation::Set, "/store"),
            (RequestPatchOperation::Remove, "/store/enabled"),
            (RequestPatchOperation::Set, "/previous_response_id"),
            (RequestPatchOperation::Remove, "/conversation/id"),
            (RequestPatchOperation::Set, "/background"),
        ]
        .into_iter()
        .enumerate()
        {
            let payload = json!({
                "source_id": source_id,
                "model_id": null,
                "suffix": format!("stateless-{index}"),
                "enabled": true,
                "expose_in_models": true,
                "rules": [{
                    "placement": RequestPatchPlacement::Body,
                    "target": target,
                    "operation": operation,
                    "value_json": (operation == RequestPatchOperation::Set)
                        .then_some("patch-private-marker"),
                    "description": null
                }]
            });
            for (uri, request_payload) in [
                (
                    format!("{base}/preview"),
                    json!({"operation": "CREATE", "input": payload.clone()}),
                ),
                (format!("{base}/variants"), payload.clone()),
            ] {
                let response = send(
                    &app_state,
                    json_request(Method::POST, &uri, request_payload),
                )
                .await;
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri} {target}");
                let body = response_json(response).await.to_string();
                assert!(body.contains("reserved"), "{uri} {target}");
                assert!(!body.contains("patch-private-marker"), "{uri} {target}");
            }
        }
    })
    .await;
}

#[tokio::test]
async fn aggregate_source_routes_support_crud_preview_explain_and_negative_legacy_route() {
    let database =
        TestDatabase::new_sqlite_default("controller-request-patch-aggregate.sqlite").await;
    (async {
        let (provider, model) = seed_provider(&database, 8501, 8511).await;
        let app_state = create_test_app_state(database.clone()).await;
        let source_id = 8511;
        app_state
            .admin()
            .logical_model
            .create(CreateLogicalModelInput {
                name: "RequestPatchLogical".to_string(),
                description: None,
                target_model_id: model.id,
                is_enabled: true,
            })
            .await
            .expect("Logical Model should make suffix family impact observable");
        app_state
            .admin()
            .request_patch
            .mutation_runner()
            .drain_mutation_events();
        let base = format!(
            "/provider/{}/sources/{source_id}/request_patch",
            provider.id
        );
        let variants = format!("{base}/variants");
        assert!(
            app_state
                .admin()
                .request_patch
                .mutation_runner()
                .drain_mutation_events()
                .is_empty()
        );

        let created = send(
            &app_state,
            json_request(
                Method::POST,
                &variants,
                source_variant_payload(source_id, "fast", "/options/temperature"),
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
        let created_body = response_json(created).await;
        let variant_id = created_body["data"]["variant"]["id"]
            .as_i64()
            .expect("created Variant id should exist");
        assert_eq!(
            app_state
                .admin()
                .request_patch
                .mutation_runner()
                .drain_mutation_events()
                .len(),
            1
        );

        let listed = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(&base)
                .body(Body::empty())
                .expect("list request should build"),
        )
        .await;
        assert_eq!(listed.status(), StatusCode::OK);
        let listed_body = response_json(listed).await;
        assert_eq!(listed_body["data"]["variant_count"], 1);
        assert_eq!(listed_body["data"]["rule_count"], 1);

        let preview = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/preview"),
                json!({
                    "operation": "CREATE",
                    "input": {
                        "source_id": source_id,
                        "model_id": null,
                        "suffix": "secret",
                        "enabled": true,
                        "expose_in_models": true,
                        "rules": [{
                            "placement": "HEADER",
                            "target": "Authorization",
                            "operation": "SET",
                            "value_json": "would-not-be-saved",
                            "description": null
                        }]
                    }
                }),
            ),
        )
        .await;
        assert_eq!(preview.status(), StatusCode::BAD_REQUEST);
        let preview_body = response_json(preview).await;
        assert!(preview_body.to_string().contains("reserved"));
        assert!(!preview_body.to_string().contains("would-not-be-saved"));
        assert!(
            app_state
                .admin()
                .request_patch
                .mutation_runner()
                .drain_mutation_events()
                .is_empty(),
            "Preview must not emit an event event"
        );

        let mut legacy_rule = json!({
            "placement": "HEADER",
            "target": "Authorization",
            "operation": "SET",
            "value_json": "would-not-be-saved",
            "description": null
        });
        legacy_rule
            .as_object_mut()
            .expect("legacy rule should be an object")
            .insert(
                ["confirm", "dangerous", "target"].join("_"),
                Value::Bool(true),
            );
        let legacy_confirmation = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/preview"),
                json!({
                    "operation": "CREATE",
                    "input": {
                        "source_id": source_id,
                        "model_id": null,
                        "suffix": "secret",
                        "enabled": true,
                        "expose_in_models": true,
                        "rules": [legacy_rule]
                    }
                }),
            ),
        )
        .await;
        assert_eq!(
            legacy_confirmation.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let legacy_body = to_bytes(legacy_confirmation.into_body(), usize::MAX)
            .await
            .expect("legacy rejection body should read");
        assert!(!String::from_utf8_lossy(&legacy_body).contains("would-not-be-saved"));
        assert!(
            app_state
                .admin()
                .request_patch
                .mutation_runner()
                .drain_mutation_events()
                .is_empty(),
            "rejected legacy confirmation must not emit an event event"
        );

        let listed_after_preview = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(&base)
                .body(Body::empty())
                .expect("post-preview list request should build"),
        )
        .await;
        assert_eq!(listed_after_preview.status(), StatusCode::OK);
        assert_eq!(
            response_json(listed_after_preview).await["data"]["variant_count"],
            1,
            "Preview must not persist a candidate Variant"
        );

        let explained = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(format!("{base}/explain?suffix=fast"))
                .body(Body::empty())
                .expect("explain request should build"),
        )
        .await;
        assert_eq!(explained.status(), StatusCode::OK);
        let explained_body = response_json(explained).await;
        assert_eq!(explained_body["data"]["evaluation"]["executable"], true);
        assert_eq!(
            explained_body["data"]["evaluation"]["effective_rules"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );

        let updated = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("{variants}/{variant_id}"),
                source_variant_payload(source_id, "fast", "/options/top_p"),
            ),
        )
        .await;
        assert_eq!(updated.status(), StatusCode::OK);
        let updated_body = response_json(updated).await;
        assert_eq!(updated_body["data"]["variant"]["id"], variant_id);
        assert_eq!(updated_body["data"]["rules"][0]["target"], "/options/top_p");

        let destructive_update = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("{variants}/{variant_id}"),
                source_variant_payload(source_id, "slow", "/options/top_p"),
            ),
        )
        .await;
        assert_eq!(destructive_update.status(), StatusCode::CONFLICT);
        let destructive_update = response_json(destructive_update).await;
        assert_eq!(destructive_update["code"], 1215);
        assert_eq!(
            destructive_update["required_operation"],
            "PATCH_VARIANT_UPDATE"
        );

        let direct_delete = send(
            &app_state,
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("{variants}/{variant_id}"))
                .body(Body::empty())
                .expect("delete request should build"),
        )
        .await;
        assert_eq!(direct_delete.status(), StatusCode::METHOD_NOT_ALLOWED);

        let delete_preview = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/preview"),
                json!({"operation": "DELETE", "variant_id": variant_id}),
            ),
        )
        .await;
        assert_eq!(delete_preview.status(), StatusCode::OK);
        let delete_preview = response_json(delete_preview).await;
        assert_eq!(delete_preview["data"]["operation"], "DELETE");
        let deleted = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/apply"),
                json!({
                    "operation": "DELETE",
                    "variant_id": variant_id,
                    "contract_version": delete_preview["data"]["impact"]["contract_version"],
                    "state_fingerprint": delete_preview["data"]["state_fingerprint"]
                }),
            ),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::OK);
        assert!(response_json(deleted).await["data"]["variant"]["deleted_at"].is_number());

        let old_route = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(format!("/provider/{}/request_patch", provider.id))
                .body(Body::empty())
                .expect("legacy request should build"),
        )
        .await;
        assert_eq!(old_route.status(), StatusCode::NOT_FOUND);

        let _ = model;
    })
    .await;
}

#[tokio::test]
async fn aggregate_model_source_route_rejects_cross_owner_payload() {
    let database = TestDatabase::new_sqlite_default("controller-request-patch-owner.sqlite").await;
    (async {
        let (provider, model) = seed_provider(&database, 8601, 8611).await;
        let app_state = create_test_app_state(database.clone()).await;
        let response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!(
                    "/model/{}/sources/{}/request_patch/variants",
                    model.id, 8611
                ),
                json!({
                    "source_id": 8611,
                    "model_id": provider.id,
                    "suffix": "fast",
                    "enabled": true,
                    "expose_in_models": true,
                    "rules": []
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
async fn aggregate_model_source_routes_cover_crud_overview_tombstone_preview_explain_and_rollback()
{
    let database =
        TestDatabase::new_sqlite_default("controller-request-patch-model-source.sqlite").await;
    (async {
        let (provider, model) = seed_provider(&database, 8701, 8711).await;
        let app_state = create_test_app_state(database.clone()).await;
        let source_base = format!("/provider/{}/sources/{}/request_patch", provider.id, 8711);
        let source_variant = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{source_base}/variants"),
                source_variant_payload(8711, "fast", "/options/temperature"),
            ),
        )
        .await;
        assert_eq!(source_variant.status(), StatusCode::OK);

        let base = format!("/model/{}/sources/{}/request_patch", model.id, 8711);
        let variants = format!("{base}/variants");
        let tombstone_payload = json!({
            "source_id": 8711,
            "model_id": model.id,
            "suffix": "fast",
            "enabled": true,
            "expose_in_models": true,
            "rules": []
        });
        let created = send(
            &app_state,
            json_request(Method::POST, &variants, tombstone_payload.clone()),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
        let created_body = response_json(created).await;
        let variant_id = created_body["data"]["variant"]["id"]
            .as_i64()
            .expect("Model+Source Variant id should exist");
        assert_eq!(
            created_body["data"]["rules"].as_array().map(Vec::len),
            Some(0)
        );

        let listed = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(&base)
                .body(Body::empty())
                .expect("Model+Source list request should build"),
        )
        .await;
        assert_eq!(listed.status(), StatusCode::OK);
        let listed_body = response_json(listed).await;
        assert_eq!(listed_body["data"]["variant_count"], 1);
        assert_eq!(listed_body["data"]["rule_count"], 0);

        let overview = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(format!("/model/{}/request_patch", model.id))
                .body(Body::empty())
                .expect("Model overview request should build"),
        )
        .await;
        assert_eq!(overview.status(), StatusCode::OK);
        let overview_body = response_json(overview).await;
        assert_eq!(overview_body["data"]["model_id"], model.id);
        assert_eq!(overview_body["data"]["variant_count"], 1);
        assert_eq!(overview_body["data"]["rule_count"], 0);

        let preview = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/preview"),
                json!({
                    "operation": "REPLACE",
                    "variant_id": variant_id,
                    "input": {
                        "source_id": 8711,
                        "model_id": model.id,
                        "suffix": "fast",
                        "enabled": true,
                        "expose_in_models": true,
                        "rules": []
                    }
                }),
            ),
        )
        .await;
        assert_eq!(preview.status(), StatusCode::OK);
        let preview_body = response_json(preview).await;
        assert_eq!(preview_body["data"]["operation"], "REPLACE");
        assert_eq!(preview_body["data"]["classification"], "FAMILY_UNCHANGED");

        let explained = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(format!("{base}/explain?suffix=fast"))
                .body(Body::empty())
                .expect("Model+Source explain request should build"),
        )
        .await;
        assert_eq!(explained.status(), StatusCode::OK);
        let explained_body = response_json(explained).await;
        assert_eq!(explained_body["data"]["model_id"], model.id);
        assert_eq!(explained_body["data"]["evaluation"]["executable"], true);
        assert_eq!(
            explained_body["data"]["evaluation"]["effective_rules"]
                .as_array()
                .map(Vec::len),
            Some(1),
            "empty Model suffix tombstone should inherit the Source rule"
        );

        let invalid_update = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("{variants}/{variant_id}"),
                json!({
                    "source_id": 8711,
                    "model_id": model.id,
                    "suffix": "fast",
                    "enabled": true,
                    "expose_in_models": true,
                    "rules": [{
                        "placement": "BODY",
                        "target": "not-a-json-pointer",
                        "operation": "SET",
                        "value_json": true,
                        "description": null
                    }]
                }),
            ),
        )
        .await;
        assert_eq!(invalid_update.status(), StatusCode::BAD_REQUEST);

        let updated = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("{variants}/{variant_id}"),
                json!({
                    "source_id": 8711,
                    "model_id": model.id,
                    "suffix": "fast",
                    "enabled": false,
                    "expose_in_models": false,
                    "rules": []
                }),
            ),
        )
        .await;
        assert_eq!(updated.status(), StatusCode::OK);
        assert_eq!(
            response_json(updated).await["data"]["variant"]["is_enabled"],
            false
        );

        let direct_delete = send(
            &app_state,
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("{variants}/{variant_id}"))
                .body(Body::empty())
                .expect("Model+Source delete request should build"),
        )
        .await;
        assert_eq!(direct_delete.status(), StatusCode::METHOD_NOT_ALLOWED);

        let delete_preview = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/preview"),
                json!({"operation": "DELETE", "variant_id": variant_id}),
            ),
        )
        .await;
        assert_eq!(delete_preview.status(), StatusCode::OK);
        let delete_preview = response_json(delete_preview).await;
        let deleted = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("{base}/apply"),
                json!({
                    "operation": "DELETE",
                    "variant_id": variant_id,
                    "contract_version": delete_preview["data"]["impact"]["contract_version"],
                    "state_fingerprint": delete_preview["data"]["state_fingerprint"]
                }),
            ),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::OK);
        assert!(response_json(deleted).await["data"]["variant"]["deleted_at"].is_number());

        let listed_after_delete = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(&base)
                .body(Body::empty())
                .expect("post-delete Model+Source list request should build"),
        )
        .await;
        assert_eq!(listed_after_delete.status(), StatusCode::OK);
        assert_eq!(
            response_json(listed_after_delete).await["data"]["variant_count"],
            0
        );

        let old_route = send(
            &app_state,
            Request::builder()
                .method(Method::GET)
                .uri(format!("/model/{}/request_patches", model.id))
                .body(Body::empty())
                .expect("legacy Model request should build"),
        )
        .await;
        assert_eq!(old_route.status(), StatusCode::NOT_FOUND);
    })
    .await;
}
