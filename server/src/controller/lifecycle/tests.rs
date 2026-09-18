use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    config::ClientIdentityConfig,
    controller::{
        create_manager_router, logical_model::create_logical_model_router,
        model::create_model_controller_router, provider::create_provider_router,
    },
    ingress::client_identity::ClientIdentityResolver,
    service::{
        admin::AdminServices,
        app_state::{AppState, create_state_router, create_test_app_state},
        cache::{
            repository::{InjectedCacheOperation, SwitchableCacheRepository},
            types::CacheModelsCatalog,
        },
        catalog::CatalogService,
    },
};
use cyder_database::TestDatabase;
use cyder_domain::logical_model::lifecycle::LIFECYCLE_CONTRACT_VERSION;

async fn fixture(name: &str) -> (TestDatabase, Arc<AppState>) {
    let database = TestDatabase::new_sqlite_default(name).await;
    database
        .execute_unbounded_fixture_batch(
            "BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES
                (10, 10010, 'lifecycle-http', 'Lifecycle HTTP', 0, NULL, 1, 1),
                (30, 10030, 'model-delete-http', 'Model Delete HTTP', 0, NULL, 1, 1),
                (50, 10050, 'provider-delete-http', 'Provider Delete HTTP', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, created_at, channel_type,
                config_structure_version, config_json
             ) VALUES
                (10010, 10, 1, 'Lifecycle HTTP', TRUE, 'QUEUE', 1, 'OPENAI_COMPATIBLE', 1, json_object('base_url', 'https://lifecycle.example/v1', 'use_proxy', json('false'))),
                (10030, 30, 1, 'Model Delete HTTP', TRUE, 'QUEUE', 1, 'OPENAI_COMPATIBLE', 1, json_object('base_url', 'https://model-delete.example/v1', 'use_proxy', json('false'))),
                (10050, 50, 1, 'Provider Delete HTTP', TRUE, 'QUEUE', 1, 'OPENAI_COMPATIBLE', 1, json_object('base_url', 'https://provider-delete.example/v1', 'use_proxy', json('false')));
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES
                (20, 10, 10020, 'physical-a', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1),
                (21, 10, 10021, 'physical-b', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1),
                (31, 30, 10031, 'delete-model', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1),
                (51, 50, 10051, 'delete-provider-model', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES
                (10020, 20, 10, 1, 'physical-a', 'physical-a', TRUE, TRUE, 1),
                (10021, 21, 10, 1, 'physical-b', 'physical-b', TRUE, TRUE, 1),
                (10031, 31, 30, 1, 'delete-model', 'delete-model', TRUE, TRUE, 1),
                (10051, 51, 50, 1, 'delete-provider-model', 'delete-provider-model', TRUE, TRUE, 1);
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (40, 10040, 'PublicChat', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id, is_enabled, created_at
             ) VALUES (10040, 40, 1, 'PublicChat', 20, TRUE, 1);
             COMMIT;",
        )
        .await;
    let app_state = create_test_app_state(database.clone()).await;
    (database, app_state)
}

fn router(app_state: &Arc<AppState>) -> axum::Router {
    create_state_router()
        .merge(create_logical_model_router())
        .merge(create_model_controller_router())
        .merge(create_provider_router())
        .with_state(Arc::clone(app_state))
}

fn request(method: Method, uri: impl AsRef<str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri.as_ref());
    let body = match body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&value).unwrap())
        }
        None => Body::empty(),
    };
    builder.body(body).unwrap()
}

async fn send(
    app_state: &Arc<AppState>,
    method: Method,
    uri: impl AsRef<str>,
    body: Option<Value>,
) -> axum::response::Response {
    router(app_state)
        .oneshot(request(method, uri, body))
        .await
        .unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn lifecycle_routes_cover_quick_switch_and_three_deletion_families() {
    let (_database, app_state) = fixture("r52-lifecycle-controller-routes.sqlite").await;

    let created = send(
        &app_state,
        Method::POST,
        "/model/20/logical-model/quick-publish",
        Some(json!({"name": "QuickPublic"})),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    assert_eq!(created["data"]["outcome"], "CREATED");
    let quick_id = created["data"]["logical_model"]["id"].as_i64().unwrap();

    let unchanged = send(
        &app_state,
        Method::POST,
        "/model/20/logical-model/quick-publish",
        Some(json!({"name": "QuickPublic"})),
    )
    .await;
    assert_eq!(
        response_json(unchanged).await["data"]["outcome"],
        "UNCHANGED"
    );

    let switch_required = send(
        &app_state,
        Method::POST,
        "/model/21/logical-model/quick-publish",
        Some(json!({"name": "QuickPublic"})),
    )
    .await;
    let switch_required = response_json(switch_required).await;
    assert_eq!(
        switch_required["data"]["outcome"],
        "SWITCH_REQUIRES_CONFIRMATION"
    );
    assert_eq!(
        switch_required["data"]["preview"]["projection"]["target_transition"]["logical_model_id"],
        quick_id
    );
    assert_eq!(
        switch_required["data"]["preview"]["state_fingerprint"]
            .as_str()
            .unwrap()
            .len(),
        64
    );

    let switch_preview = send(
        &app_state,
        Method::POST,
        "/logical_model/40/target-switch/preview",
        Some(json!({"target_model_id": 21, "expected_revision": 0})),
    )
    .await;
    assert_eq!(switch_preview.status(), StatusCode::OK);
    let switch_preview = response_json(switch_preview).await;
    let switch_fingerprint = switch_preview["data"]["state_fingerprint"]
        .as_str()
        .unwrap();
    let switched = send(
        &app_state,
        Method::POST,
        "/logical_model/40/target-switch/apply",
        Some(json!({
            "target_model_id": 21,
            "expected_revision": 0,
            "contract_version": LIFECYCLE_CONTRACT_VERSION,
            "state_fingerprint": switch_fingerprint
        })),
    )
    .await;
    assert_eq!(switched.status(), StatusCode::OK);
    let switched = response_json(switched).await;
    assert_eq!(switched["data"]["changed"], true);
    assert_eq!(switched["data"]["logical_model"]["revision"], 1);

    for (root, id) in [("model", 31), ("provider", 50)] {
        let preview = send(
            &app_state,
            Method::POST,
            format!("/{root}/{id}/deletion/preview"),
            None,
        )
        .await;
        assert_eq!(preview.status(), StatusCode::OK);
        let preview = response_json(preview).await;
        assert_eq!(
            preview["data"]["requires_expanded_confirmation"], false,
            "a root without Logical/ACL/public-name impact should keep light confirmation"
        );
        let fingerprint = preview["data"]["state_fingerprint"].as_str().unwrap();
        let applied = send(
            &app_state,
            Method::POST,
            format!("/{root}/{id}/deletion/apply"),
            Some(json!({
                "contract_version": LIFECYCLE_CONTRACT_VERSION,
                "state_fingerprint": fingerprint
            })),
        )
        .await;
        assert_eq!(applied.status(), StatusCode::OK);
        assert_eq!(response_json(applied).await["data"]["changed"], true);
    }

    let logical_preview = send(
        &app_state,
        Method::POST,
        "/logical_model/40/deletion/preview",
        None,
    )
    .await;
    let logical_preview = response_json(logical_preview).await;
    assert_eq!(
        logical_preview["data"]["requires_expanded_confirmation"],
        true
    );
    let fingerprint = logical_preview["data"]["state_fingerprint"]
        .as_str()
        .unwrap();
    let deleted = send(
        &app_state,
        Method::POST,
        "/logical_model/40/deletion/apply",
        Some(json!({
            "contract_version": LIFECYCLE_CONTRACT_VERSION,
            "state_fingerprint": fingerprint
        })),
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(response_json(deleted).await["data"]["changed"], true);
}

#[tokio::test]
async fn lifecycle_routes_are_strict_and_root_delete_is_retired_without_writes() {
    let (database, app_state) = fixture("r52-lifecycle-controller-strict.sqlite").await;

    for uri in ["/logical_model/40", "/model/31", "/provider/50"] {
        let response = send(&app_state, Method::DELETE, uri, None).await;
        assert!(matches!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_FOUND
        ));
    }
    assert!(
        cyder_database::model::ModelRepository::get_by_id(&database, 31)
            .await
            .is_ok()
    );
    assert!(
        cyder_database::provider::ProviderRepository::get_by_id(&database, 50)
            .await
            .is_ok()
    );

    let unknown = send(
        &app_state,
        Method::POST,
        "/model/20/logical-model/quick-publish",
        Some(json!({"name": "Strict", "unknown": true})),
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response_json(unknown).await["code"], 1001);

    let invalid_id = send(&app_state, Method::POST, "/model/0/deletion/preview", None).await;
    assert_eq!(invalid_id.status(), StatusCode::BAD_REQUEST);

    let revision = send(
        &app_state,
        Method::POST,
        "/logical_model/40/target-switch/preview",
        Some(json!({"target_model_id": 21, "expected_revision": 9})),
    )
    .await;
    assert_eq!(revision.status(), StatusCode::CONFLICT);
    assert_eq!(response_json(revision).await["code"], 1211);

    let preview = send(
        &app_state,
        Method::POST,
        "/logical_model/40/deletion/preview",
        None,
    )
    .await;
    let preview = response_json(preview).await;
    let fingerprint = preview["data"]["state_fingerprint"].as_str().unwrap();
    database
        .execute_sqlite_batch("UPDATE logical_model SET updated_at = 2 WHERE id = 40;")
        .await
        .unwrap();
    let stale = send(
        &app_state,
        Method::POST,
        "/logical_model/40/deletion/apply",
        Some(json!({
            "contract_version": LIFECYCLE_CONTRACT_VERSION,
            "state_fingerprint": fingerprint
        })),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    let stale = response_json(stale).await;
    assert_eq!(stale["code"], 1213);
    assert_eq!(stale["symbol"], "LIFECYCLE_STATE_CONFLICT");
    assert_eq!(stale["reason"], "STATE_CHANGED");
    assert_eq!(stale["operation"], "DELETE_LOGICAL_MODEL");
    assert_eq!(stale["root"], json!({"type": "LOGICAL_MODEL", "id": 40}));
    assert!(stale.get("state_fingerprint").is_none());
    assert!(
        cyder_database::logical_model_lifecycle::LogicalModelLifecycleRepository::preview_delete_logical_model(
            database.runtime().as_ref(),
            40,
        )
        .await
        .is_ok(),
        "stale apply must not mutate the root"
    );

    let invalid_fingerprint = send(
        &app_state,
        Method::POST,
        "/logical_model/40/deletion/apply",
        Some(json!({
            "contract_version": LIFECYCLE_CONTRACT_VERSION,
            "state_fingerprint": "A".repeat(64)
        })),
    )
    .await;
    assert_eq!(invalid_fingerprint.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn lifecycle_routes_inherit_manager_auth_and_no_store() {
    let (_database, app_state) = fixture("r52-lifecycle-controller-auth.sqlite").await;
    for (uri, body) in [
        (
            "/manager/api/model/20/logical-model/quick-publish",
            json!({}),
        ),
        (
            "/manager/api/logical_model/40/target-switch/preview",
            json!({"target_model_id": 21, "expected_revision": 0}),
        ),
        (
            "/manager/api/provider/50/deletion/apply",
            json!({"contract_version": 1, "state_fingerprint": "0".repeat(64)}),
        ),
    ] {
        let mut request = request(Method::POST, uri, Some(body));
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_252))));
        let response = create_manager_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(Arc::clone(&app_state))
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
    }
}

#[tokio::test]
async fn lifecycle_committed_sync_failure_returns_1202_receipt_without_internal_text() {
    let (database, base) = fixture("r52-lifecycle-controller-1202.sqlite").await;
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(database.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    catalog.get_models_catalog().await.unwrap();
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
        Method::POST,
        "/model/20/logical-model/quick-publish",
        Some(json!({"name": "CommittedQuick"})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["code"], 1202);
    assert_eq!(body["symbol"], "RUNTIME_SYNC_FAILED");
    assert_eq!(body["committed"], true);
    assert_eq!(body["resource"]["type"], "LIFECYCLE");
    assert_eq!(body["resource"]["receipt"]["kind"], "QUICK_PUBLISH");
    assert!(body["resource"]["receipt"]["logical_model_id"].is_i64());
    assert_eq!(
        body["resource"]["failures"][0],
        json!({"component": "MODELS_CATALOG", "stage": "PUBLISH"})
    );
    let serialized = serde_json::to_string(&body).unwrap();
    assert!(!serialized.contains("injected"));
    assert!(!serialized.contains("cache failure"));
    assert!(
        app_state
            .admin()
            .logical_model
            .list(Default::default())
            .await
            .unwrap()
            .iter()
            .any(|detail| detail.logical_model.name == "CommittedQuick"),
        "1202 must not imply database rollback"
    );
}
