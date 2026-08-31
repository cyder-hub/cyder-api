use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::{
    config::ClientIdentityConfig,
    controller::create_manager_router,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        admin::AdminServices,
        app_state::create_test_app_state,
        cache::{
            repository::{InjectedCacheOperation, SwitchableCacheRepository},
            types::CacheModelsCatalog,
        },
        catalog::CatalogService,
    },
};
use cyder_database::{
    TestDatabase,
    provider::{NewProvider, NewUpstreamSource},
};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode, UpstreamProfileType};

async fn seed_target(database: &TestDatabase) -> i64 {
    let runtime = database.runtime();
    let provider_id = 87_001;
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: "controller-logical".to_string(),
            name: "Controller Logical".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: provider_id + 1,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://controller-logical.example/v1".to_string(),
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
    cyder_database::model::ModelRepository::create(
        &runtime,
        provider_id,
        "physical-controller",
        Some("upstream-controller"),
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap()
    .id
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn json_request(method: Method, uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

async fn send(app_state: &Arc<AppState>, request: Request<Body>) -> axum::response::Response {
    create_logical_model_router()
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .unwrap()
}

#[tokio::test]
async fn logical_manager_routes_cover_crud_filters_strict_dtos_and_conflicts() {
    let database = TestDatabase::new_sqlite_default("logical-controller-contract.sqlite").await;
    let target_model_id = seed_target(&database).await;
    let app_state = create_test_app_state(database.clone()).await;

    let rejected = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "RejectedLogical",
                "description": null,
                "target_model_id": target_model_id,
                "is_enabled": true,
                "unknown": true
            }),
        ),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response_json(rejected).await["code"], 1001);

    let missing_target = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "MissingTarget",
                "description": null,
                "target_model_id": 999999,
                "is_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(missing_target.status(), StatusCode::NOT_FOUND);
    assert_eq!(response_json(missing_target).await["code"], 1002);

    let created = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "ControllerLogical",
                "description": " operator alias ",
                "target_model_id": target_model_id,
                "is_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    let id = created["data"]["logical_model"]["id"].as_i64().unwrap();
    assert_eq!(
        created["data"]["logical_model"]["description"],
        "operator alias"
    );
    assert_eq!(
        created["data"]["target"]["provider"]["provider_key"],
        "controller-logical"
    );

    let duplicate = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "ControllerLogical",
                "description": null,
                "target_model_id": target_model_id,
                "is_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);
    let duplicate = response_json(duplicate).await;
    assert_eq!(duplicate["code"], 1210);
    assert_eq!(duplicate["symbol"], "LOGICAL_PUBLIC_NAME_CONFLICT");
    assert_eq!(duplicate["public_name"], "ControllerLogical");
    assert_eq!(duplicate["owners"][0]["logical_model_id"], id);

    let registry = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri("/logical_model/public-name-registry")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(registry.status(), StatusCode::OK);
    let registry = response_json(registry).await;
    assert_eq!(
        registry["data"]["families"][0]["base_name"],
        "ControllerLogical"
    );

    let listed = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/list?q=UPSTREAM&is_enabled=true&model_kind=CHAT&target_model_id={target_model_id}"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    assert_eq!(
        response_json(listed).await["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let invalid_query = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri("/logical_model/list?unknown=true")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(invalid_query.status(), StatusCode::BAD_REQUEST);

    let detail = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(detail.status(), StatusCode::OK);

    let missing_detail = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri("/logical_model/999999")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(missing_detail.status(), StatusCode::NOT_FOUND);

    let noop = send(
        &app_state,
        json_request(
            Method::PUT,
            &format!("/logical_model/{id}"),
            json!({
                "description": "operator alias",
                "is_enabled": true,
                "expected_revision": 0
            }),
        ),
    )
    .await;
    assert_eq!(noop.status(), StatusCode::OK);
    assert_eq!(
        response_json(noop).await["data"]["logical_model"]["revision"],
        0
    );

    let updated = send(
        &app_state,
        json_request(
            Method::PUT,
            &format!("/logical_model/{id}"),
            json!({
                "description": null,
                "is_enabled": false,
                "expected_revision": 0
            }),
        ),
    )
    .await;
    assert_eq!(updated.status(), StatusCode::OK);
    assert_eq!(
        response_json(updated).await["data"]["logical_model"]["revision"],
        1
    );

    let stale = send(
        &app_state,
        json_request(
            Method::PUT,
            &format!("/logical_model/{id}"),
            json!({
                "description": "stale update",
                "is_enabled": true,
                "expected_revision": 0
            }),
        ),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    let stale = response_json(stale).await;
    assert_eq!(stale["code"], 1211);
    assert_eq!(stale["symbol"], "LOGICAL_MODEL_REVISION_CONFLICT");
    assert_eq!(stale["logical_model_id"], id);
    assert_eq!(stale["expected_revision"], 0);
    assert_eq!(stale["actual_revision"], 1);

    let update_with_name = send(
        &app_state,
        json_request(
            Method::PUT,
            &format!("/logical_model/{id}"),
            json!({
                "name": "BypassRename",
                "description": null,
                "is_enabled": false,
                "expected_revision": 1
            }),
        ),
    )
    .await;
    assert_eq!(update_with_name.status(), StatusCode::BAD_REQUEST);

    let rename_preview = send(
        &app_state,
        json_request(
            Method::POST,
            &format!("/logical_model/{id}/rename/preview"),
            json!({"name": "ControllerRenamed", "expected_revision": 1}),
        ),
    )
    .await;
    assert_eq!(rename_preview.status(), StatusCode::OK);
    let rename_preview = response_json(rename_preview).await;
    assert_eq!(
        rename_preview["data"]["impact"]["operation"],
        "LOGICAL_RENAME"
    );
    let renamed = send(
        &app_state,
        json_request(
            Method::POST,
            &format!("/logical_model/{id}/rename/apply"),
            json!({
                "name": "ControllerRenamed",
                "expected_revision": 1,
                "contract_version": rename_preview["data"]["impact"]["contract_version"],
                "state_fingerprint": rename_preview["data"]["state_fingerprint"]
            }),
        ),
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let renamed = response_json(renamed).await;
    assert_eq!(
        renamed["data"]["logical_model"]["name"],
        "ControllerRenamed"
    );
    assert_eq!(renamed["data"]["logical_model"]["revision"], 2);

    for (method, path) in [
        (Method::DELETE, format!("/logical_model/{id}")),
        (Method::POST, format!("/logical_model/{id}/switch-target")),
        (Method::GET, format!("/logical_model/{id}/impact")),
        (Method::GET, format!("/logical_model/{id}/availability")),
        (Method::GET, format!("/logical_model/{id}/rename/preview")),
    ] {
        let response = send(
            &app_state,
            Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert!(matches!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_FOUND
        ));
    }
}

#[tokio::test]
async fn logical_manager_runtime_sync_503_reports_committed_resource_without_internal_error() {
    let database = TestDatabase::new_sqlite_default("logical-controller-503.sqlite").await;
    let target_model_id = seed_target(&database).await;
    let base = create_test_app_state(database.clone()).await;

    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(database.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    catalog.reload().await;
    let catalog = Arc::new(catalog);
    let admin = Arc::new(
        AdminServices::new(
            catalog,
            Arc::clone(base.secret_encryption()),
            Arc::clone(base.fx_rate()),
            base.cost_analysis_timezone(),
        )
        .await,
    );
    let mut configured = (*base).clone();
    *configured.admin_mut_for_test() = admin;
    let app_state = Arc::new(configured);

    cache.fail(InjectedCacheOperation::Set);
    let response = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "CommittedButClosed",
                "description": null,
                "target_model_id": target_model_id,
                "is_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["code"], 1202);
    assert_eq!(body["symbol"], "RUNTIME_SYNC_FAILED");
    assert_eq!(body["committed"], true);
    assert_eq!(body["resource"]["type"], "LOGICAL_MODEL");
    assert!(body["resource"]["id"].is_i64());
    assert_eq!(body["resource"]["revision"], 0);
    let serialized = serde_json::to_string(&body).unwrap();
    assert!(!serialized.contains("injected"));
    assert!(!serialized.contains("cache failure"));

    assert_eq!(
        app_state
            .admin()
            .logical_model
            .list(LogicalModelListFilter::default())
            .await
            .unwrap()
            .len(),
        1,
        "503 must not imply that the database mutation rolled back"
    );
}

#[tokio::test]
async fn logical_manager_routes_are_behind_existing_manager_access_auth() {
    let database = TestDatabase::new_sqlite_default("logical-controller-auth.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let mut request = Request::builder()
        .method(Method::GET)
        .uri("/manager/api/logical_model/list")
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_251))));
    let response = create_manager_router(
        Arc::clone(&app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(app_state)
    .oneshot(request)
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn r53_logical_suffix_manager_logical_model_openapi_matches_routes_strict_dtos_and_typed_errors() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-logical-model.openapi.yaml"
    ))
    .expect("manager Logical Model OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.7"));
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );
    for (path, method) in [
        ("/ai/manager/api/logical_model", "post"),
        ("/ai/manager/api/logical_model/list", "get"),
        ("/ai/manager/api/logical_model/public-name-registry", "get"),
        ("/ai/manager/api/logical_model/{id}", "get"),
        ("/ai/manager/api/logical_model/{id}", "put"),
        ("/ai/manager/api/logical_model/{id}/rename/preview", "post"),
        ("/ai/manager/api/logical_model/{id}/rename/apply", "post"),
        (
            "/ai/manager/api/model/{id}/logical-model/quick-publish",
            "post",
        ),
        (
            "/ai/manager/api/logical_model/{id}/target-switch/preview",
            "post",
        ),
        (
            "/ai/manager/api/logical_model/{id}/target-switch/apply",
            "post",
        ),
        (
            "/ai/manager/api/logical_model/{id}/deletion/preview",
            "post",
        ),
        ("/ai/manager/api/logical_model/{id}/deletion/apply", "post"),
    ] {
        assert!(document["paths"][path][method].is_mapping());
        assert!(document["paths"][path][method]["x-cyder-error-codes"].is_sequence());
    }
    for path in [
        "/ai/manager/api/logical_model/{id}/switch-target",
        "/ai/manager/api/logical_model/{id}/impact",
        "/ai/manager/api/logical_model/{id}/availability",
        "/ai/manager/api/model/{id}/logical-model",
    ] {
        assert!(
            document["paths"][path].is_null(),
            "future path leaked: {path}"
        );
    }
    assert!(document["paths"]["/ai/manager/api/logical_model/{id}"]["delete"].is_null());
    for schema in [
        "QuickPublishRequest",
        "TargetSwitchPreviewRequest",
        "TargetSwitchApplyRequest",
        "LifecycleApplyRequest",
        "LifecyclePreviewData",
        "LifecycleStateConflictError",
        "LogicalModelRenamePreviewRequest",
        "LogicalModelRenameApplyRequest",
        "LogicalPublicNameConflictError",
        "PublicNameStateConflictError",
        "PublicNamePreviewRequiredError",
    ] {
        assert_eq!(
            document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
            Some(false),
            "lifecycle schema {schema} must be strict"
        );
    }
    assert!(
        document["components"]["schemas"]["QuickPublishEnvelope"]["properties"]["data"]
            ["discriminator"]
            .is_mapping()
    );
    assert_eq!(
        document["components"]["schemas"]["LifecycleStateConflictError"]["properties"]["code"]["const"],
        1213
    );
    assert_eq!(
        document["components"]["schemas"]["CreateLogicalModelRequest"]["additionalProperties"]
            .as_bool(),
        Some(false)
    );
    assert_eq!(
        document["components"]["schemas"]["UpdateLogicalModelRequest"]["additionalProperties"]
            .as_bool(),
        Some(false)
    );
    assert!(
        document["components"]["schemas"]["UpdateLogicalModelRequest"]["properties"]["name"]
            .is_null()
    );
    assert_eq!(
        document["components"]["schemas"]["LifecycleApplyRequest"]["properties"]["contract_version"]
            ["const"],
        2
    );
    assert_eq!(
        document["components"]["schemas"]["LogicalPublicNameImpactV1"]["properties"]["contract_version"]
            ["const"],
        1
    );
    assert_eq!(
        document["components"]["schemas"]["LogicalPublicNameConflictError"]["properties"]["symbol"]
            ["const"],
        "LOGICAL_PUBLIC_NAME_CONFLICT"
    );
    assert_eq!(
        document["components"]["schemas"]["RuntimeSyncFailedError"]["properties"]
            ["committed"]["const"]
            .as_bool(),
        Some(true)
    );
}
