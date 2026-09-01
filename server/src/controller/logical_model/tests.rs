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
    api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload},
    provider::{NewProvider, NewUpstreamSource},
};
use cyder_domain::{
    api_key::ApiKeyAclRuleInput,
    credit::AccountCurrency,
    enums::{Action, BillingMode, ModelKind, ProviderApiKeyMode, RuleScope, UpstreamProfileType},
};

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

fn availability_key_payload(
    name: &str,
    logical_model_id: i64,
    is_enabled: bool,
    expires_at: Option<i64>,
    default_action: Action,
    rule_effect: Option<Action>,
) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
        description: Some("availability contract key".to_string()),
        default_action: Some(default_action),
        is_enabled: Some(is_enabled),
        expires_at,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: rule_effect.map(|effect| {
            vec![ApiKeyAclRuleInput {
                id: None,
                effect,
                scope: RuleScope::LogicalModel,
                provider_id: None,
                model_id: None,
                logical_model_id: Some(logical_model_id),
                priority: 1,
                is_enabled: Some(true),
                description: Some("availability logical rule".to_string()),
            }]
        }),
        credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(
            AccountCurrency::Cny,
        ),
    }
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
async fn r54_availability_route_returns_complete_family_cells_and_read_only_key_overlay() {
    let database = TestDatabase::new_sqlite_default("r54-availability-controller.sqlite").await;
    let target_model_id = seed_target(&database).await;
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO request_patch_variant (
                id, source_id, model_id, suffix, enabled, expose_in_models,
                deleted_at, created_at, updated_at
             ) VALUES (87003, 87002, NULL, 'fast', TRUE, TRUE, NULL, 1, 1);",
        )
        .await;
    let app_state = create_test_app_state(database.clone()).await;
    let created = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "AvailabilityChat",
                "description": null,
                "target_model_id": target_model_id,
                "is_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let logical_model_id = response_json(created).await["data"]["logical_model"]["id"]
        .as_i64()
        .unwrap();

    let response = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{logical_model_id}/availability"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let no_key = response_json(response).await;
    assert_eq!(no_key["code"], 0);
    assert!(no_key["data"]["evaluated_at"].as_i64().unwrap() > 0);
    assert_eq!(no_key["data"]["logical_model"]["id"], logical_model_id);
    assert_eq!(
        no_key["data"]["target"]["model"]["direct_access_enabled"],
        true
    );
    assert!(no_key["data"]["api_key"].is_null());
    let families = no_key["data"]["public_names"].as_array().unwrap();
    assert_eq!(families.len(), 2);
    assert_eq!(families[0]["public_name"], "AvailabilityChat");
    assert!(families[0]["suffix"].is_null());
    assert_eq!(families[1]["public_name"], "AvailabilityChat-fast");
    assert_eq!(families[1]["suffix"], "fast");
    let expected_cells = [
        ("OPENAI", "GENERATION"),
        ("RESPONSES", "GENERATION"),
        ("ANTHROPIC", "GENERATION"),
        ("GEMINI", "GENERATION"),
        ("GEMINI", "COUNT_TOKENS"),
    ];
    for family in families {
        let cells = family["cells"].as_array().unwrap();
        assert_eq!(cells.len(), expected_cells.len());
        for (cell, (protocol, operation)) in cells.iter().zip(expected_cells) {
            assert_eq!(cell["key"]["downstream_protocol"], protocol);
            assert_eq!(cell["key"]["operation"], operation);
            let trace = cell["trace"].as_array().unwrap();
            assert_eq!(trace.len(), 9);
            assert_eq!(trace[0]["stage"], "LOGICAL_MODEL_STATE");
            assert_eq!(trace[8]["stage"], "REQUEST_PATCH");
            assert!(cell["request_usable"].is_null());
        }
    }
    let suffix_count_tokens = &families[1]["cells"][4];
    assert_eq!(suffix_count_tokens["conclusion"], "NOT_APPLICABLE");
    assert!(suffix_count_tokens["primary_blocker"].is_null());
    assert_eq!(
        suffix_count_tokens["trace"][4]["reason_code"],
        "SUFFIX_OPERATION_NOT_APPLICABLE"
    );

    let disabled = app_state
        .admin()
        .api_key
        .create_api_key(availability_key_payload(
            "availability-disabled",
            logical_model_id,
            false,
            None,
            Action::Deny,
            Some(Action::Allow),
        ))
        .await
        .unwrap();
    let disabled_id = disabled.detail.id;
    let response = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?api_key_id={disabled_id}"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let keyed = response_json(response).await;
    assert_eq!(keyed["data"]["api_key"]["state"], "DISABLED");
    assert_eq!(keyed["data"]["api_key"]["acl"]["effect"], "ALLOW");
    assert_eq!(keyed["data"]["api_key"]["acl"]["origin"], "RULE");
    assert_eq!(
        keyed["data"]["api_key"]["acl"]["matched_rule"]["scope"],
        "LOGICAL_MODEL"
    );
    assert!(
        keyed["data"]["api_key"]["acl"]["matched_rule"]["id"]
            .as_i64()
            .unwrap()
            > 0
    );
    assert_eq!(
        keyed["data"]["public_names"][0]["cells"][0]["request_usable"],
        false
    );
    let serialized = serde_json::to_string(&keyed).unwrap();
    for forbidden in [
        "api_key_hash",
        "key_prefix",
        "key_last4",
        "base_url",
        "value_json",
    ] {
        assert!(!serialized.contains(forbidden), "leaked field {forbidden}");
    }

    let disabled_row = cyder_database::api_key::ApiKeyRepository::get_by_id(
        database.runtime().as_ref(),
        disabled_id,
    )
    .await
    .unwrap();
    let catalog = app_state.admin().logical_model.mutation_runner().catalog();
    let key_fence = catalog
        .begin_api_key_acl_mutation(disabled_id, &disabled_row.api_key_hash)
        .await;
    let key_mutating = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?api_key_id={disabled_id}"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(key_mutating.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response_json(key_mutating).await["code"], 1220);
    catalog
        .finish_api_key_acl_mutation_uncommitted(key_fence)
        .await
        .unwrap();

    let expired = app_state
        .admin()
        .api_key
        .create_api_key(availability_key_payload(
            "availability-expired",
            logical_model_id,
            true,
            None,
            Action::Allow,
            None,
        ))
        .await
        .unwrap();
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE api_key SET expires_at = created_at WHERE id = {};",
            expired.detail.id
        ))
        .await;
    app_state
        .admin()
        .logical_model
        .mutation_runner()
        .catalog()
        .invalidate_api_key_id(expired.detail.id)
        .await
        .unwrap();
    let response = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?api_key_id={}",
                expired.detail.id
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let expired_body = response_json(response).await;
    assert_eq!(expired_body["data"]["api_key"]["state"], "EXPIRED");
    assert_eq!(expired_body["data"]["api_key"]["acl"]["origin"], "DEFAULT");
    assert!(expired_body["data"]["api_key"]["acl"]["matched_rule"].is_null());

    let invalid = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?api_key_id=0"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let unknown_query = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?unknown=true"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(unknown_query.status(), StatusCode::BAD_REQUEST);

    app_state
        .admin()
        .api_key
        .delete_api_key(disabled_id)
        .await
        .unwrap();
    let deleted = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?api_key_id={disabled_id}"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NOT_FOUND);

    let missing = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/logical_model/{logical_model_id}/availability?api_key_id=999999"
            ))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn r54_availability_fails_closed_for_catalog_states_and_logs_safe_invariants() {
    let database = TestDatabase::new_sqlite_default("r54-availability-trust.sqlite").await;
    let target_model_id = seed_target(&database).await;
    let app_state = create_test_app_state(database.clone()).await;
    let created = send(
        &app_state,
        json_request(
            Method::POST,
            "/logical_model",
            json!({
                "name": "AvailabilityTrust",
                "description": null,
                "target_model_id": target_model_id,
                "is_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let logical_model_id = response_json(created).await["data"]["logical_model"]["id"]
        .as_i64()
        .unwrap();
    let catalog = app_state.admin().logical_model.mutation_runner().catalog();

    let fence = catalog.begin_models_catalog_mutation().await;
    let mutating = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{logical_model_id}/availability"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(mutating.status(), StatusCode::SERVICE_UNAVAILABLE);
    let mutating = response_json(mutating).await;
    assert_eq!(mutating["code"], 1220);
    assert_eq!(mutating["symbol"], "MODELS_CATALOG_UNAVAILABLE");
    catalog.finish_models_catalog_mutation_noop(fence).await;

    let mut corrupted = (*catalog.trusted_models_catalog_snapshot().await.unwrap()).clone();
    corrupted
        .logical_public_names
        .iter_mut()
        .find(|entry| entry.logical_model_id == logical_model_id)
        .unwrap()
        .base_name = "DifferentFamily".to_string();
    catalog
        .install_models_catalog_snapshot_for_test(corrupted)
        .await;
    let invariant = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{logical_model_id}/availability"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(invariant.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let invariant = response_json(invariant).await;
    assert_eq!(invariant["code"], 1221);
    assert_eq!(invariant["symbol"], "MODEL_AVAILABILITY_INVARIANT");
    let invariant_text = serde_json::to_string(&invariant).unwrap();
    for forbidden in ["api_key_hash", "base_url", "value_json", "DifferentFamily"] {
        assert!(!invariant_text.contains(forbidden));
    }

    catalog.reload().await;
    database
        .execute_unbounded_fixture_batch(
            "UPDATE provider SET is_enabled = FALSE, updated_at = 2 WHERE id = 87001;",
        )
        .await;
    catalog.reload().await;
    let configured_blocker = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{logical_model_id}/availability"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(configured_blocker.status(), StatusCode::OK);
    let configured_blocker = response_json(configured_blocker).await;
    assert_eq!(
        configured_blocker["data"]["public_names"][0]["cells"][0]["conclusion"],
        "BLOCKED"
    );
    assert_eq!(
        configured_blocker["data"]["public_names"][0]["cells"][0]["primary_blocker"]["reason_code"],
        "TARGET_PROVIDER_DISABLED"
    );

    let deleted_at = chrono::Utc::now().timestamp_millis();
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE logical_model SET deleted_at = {deleted_at}, updated_at = {deleted_at} \
             WHERE id = {logical_model_id};"
        ))
        .await;
    catalog.reload().await;
    let deleted = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{logical_model_id}/availability"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NOT_FOUND);

    catalog.invalidate_models_catalog().await.unwrap();
    let stale = send(
        &app_state,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/logical_model/{logical_model_id}/availability"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response_json(stale).await["code"], 1220);
    assert_eq!(catalog.models_catalog_trust_state_for_test().await, "stale");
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
fn r54_availability_manager_logical_model_openapi_matches_routes_strict_dtos_and_typed_errors() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-logical-model.openapi.yaml"
    ))
    .expect("manager Logical Model OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.8"));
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
        ("/ai/manager/api/logical_model/{id}/availability", "get"),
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
        "LogicalModelAvailabilityData",
        "AvailabilityCell",
        "AvailabilityStageDecision",
        "AvailabilityApiKeySnapshot",
        "AvailabilityAclSnapshot",
        "AvailabilitySelectedSource",
        "ModelsCatalogUnavailableError",
        "ModelAvailabilityInvariantError",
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
    let availability_path =
        &document["paths"]["/ai/manager/api/logical_model/{id}/availability"]["get"];
    assert_eq!(
        availability_path["parameters"][0]["name"].as_str(),
        Some("api_key_id")
    );
    assert_eq!(
        availability_path["parameters"][0]["schema"]["minimum"].as_i64(),
        Some(1)
    );
    assert_eq!(
        availability_path["responses"]["503"]["$ref"].as_str(),
        Some("#/components/responses/ModelsCatalogUnavailable")
    );
    assert_eq!(
        document["components"]["schemas"]["AvailabilityStage"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        vec![
            "LOGICAL_MODEL_STATE",
            "API_KEY_STATE",
            "LOGICAL_ACL",
            "TARGET_RESOLUTION",
            "OPERATION_CAPABILITY",
            "SOURCE_SELECTION",
            "UPSTREAM_OPERATION",
            "PROTOCOL_BRIDGE",
            "REQUEST_PATCH",
        ]
    );
    assert_eq!(
        document["components"]["schemas"]["AvailabilityReasonCode"]["enum"]
            .as_sequence()
            .unwrap()
            .len(),
        34
    );
    assert_eq!(
        document["components"]["schemas"]["AvailabilityCell"]["properties"]["trace"]["minItems"],
        9
    );
    assert_eq!(
        document["components"]["schemas"]["AvailabilityCell"]["properties"]["trace"]["maxItems"],
        9
    );
    assert_eq!(
        document["components"]["schemas"]["ModelsCatalogUnavailableError"]["properties"]["code"]["const"],
        1220
    );
    assert_eq!(
        document["components"]["schemas"]["ModelAvailabilityInvariantError"]["properties"]["code"]
            ["const"],
        1221
    );
}
