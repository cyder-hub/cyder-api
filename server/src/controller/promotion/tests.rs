use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    database::TestDatabase,
    service::app_state::{AppState, create_test_app_state},
};

use super::{create_promotion_router, parse_effective_query, parse_list_query};

async fn fixture(name: &str) -> (TestDatabase, Arc<AppState>) {
    let database = TestDatabase::new_sqlite_default(name).await;
    database
        .execute_sqlite_batch(
            "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES
                    (95101, 'promotion-provider', 'Promotion Provider', 'QUEUE', 1, 1, 1),
                    (95102, 'other-provider', 'Other Provider', 'QUEUE', 1, 1, 1);
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES
                    (95201, 95101, 'promotion-model', NULL, 'CHAT', 'INHERIT_ALL', 1, 1, 1),
                    (95202, 95102, 'other-model', NULL, 'CHAT', 'INHERIT_ALL', 1, 1, 1);",
        )
        .await
        .unwrap();
    let app_state = create_test_app_state(database.clone()).await;
    (database, app_state)
}

async fn send(
    app_state: &Arc<AppState>,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body
        .map(|body| Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap_or_else(Body::empty);
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .unwrap();
    let response = create_promotion_router()
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        panic!(
            "expected JSON response with status {status}, received {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, body)
}

fn create_request(target: Value, starts_at: Option<i64>, ends_at: Option<i64>) -> Value {
    json!({
        "name": "Operator promotion",
        "description": "controlled discount",
        "target": target,
        "multiplier": "0.8",
        "starts_at": starts_at,
        "ends_at": ends_at
    })
}

#[tokio::test]
async fn promotion_controller_lifecycle_list_and_effective_contract_are_operable() {
    let (database, app_state) = fixture("promotion-controller-lifecycle.sqlite").await;
    let now = chrono::Utc::now().timestamp_millis();
    let starts_at = now + 60_000;
    let ends_at = now + 180_000;
    let (status, created) = send(
        &app_state,
        Method::POST,
        "/promotion",
        Some(create_request(
            json!({"scope": "PROVIDER", "provider_id": 95101}),
            Some(starts_at),
            Some(ends_at),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected create: {created}");
    let promotion_id = created["data"]["id"].as_i64().unwrap();
    assert_eq!(created["data"]["multiplier"], "0.8");
    assert_eq!(created["data"]["starts_at"], starts_at);
    assert_eq!(created["data"]["phase"], "FUTURE");
    assert_eq!(created["data"]["capabilities"]["can_update"], true);
    assert_eq!(created["data"]["target_summary"]["scope"], "PROVIDER");
    assert_eq!(
        created["data"]["target_summary"]["provider_key"],
        "promotion-provider"
    );
    assert!(created["data"]["phase_evaluated_at"].as_i64().unwrap() >= now);

    let (status, updated) = send(
        &app_state,
        Method::PUT,
        &format!("/promotion/{promotion_id}"),
        Some(json!({
            "expected_revision": 0,
            "name": "Updated promotion",
            "description": null,
            "multiplier": "0.75",
            "starts_at": starts_at + 10_000,
            "ends_at": ends_at + 10_000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected update: {updated}");
    assert_eq!(updated["data"]["revision"], 1);
    assert_eq!(updated["data"]["multiplier"], "0.75");

    let (status, page) = send(
        &app_state,
        Method::GET,
        "/promotion/list?scope=PROVIDER&target_id=95101&phase=FUTURE&page=1&page_size=100",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected list: {page}");
    assert_eq!(page["data"]["page"], 1);
    assert_eq!(page["data"]["page_size"], 100);
    assert_eq!(page["data"]["total"], 1);
    assert_eq!(page["data"]["items"][0]["id"], promotion_id);

    let (status, cancelled) = send(
        &app_state,
        Method::POST,
        &format!("/promotion/{promotion_id}/cancel"),
        Some(json!({"expected_revision": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected cancel: {cancelled}");
    assert_eq!(cancelled["data"]["revision"], 2);
    assert_eq!(cancelled["data"]["phase"], "CANCELLED");
    assert_eq!(cancelled["data"]["capabilities"]["can_cancel"], false);

    let (status, provider_current) = send(
        &app_state,
        Method::POST,
        "/promotion",
        Some(create_request(
            json!({"scope": "PROVIDER", "provider_id": 95101}),
            None,
            None,
        )),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "unexpected provider current: {provider_current}"
    );
    let provider_promotion_id = provider_current["data"]["id"].as_i64().unwrap();
    let (status, model_current) = send(
        &app_state,
        Method::POST,
        "/promotion",
        Some(create_request(
            json!({"scope": "MODEL", "model_id": 95201}),
            None,
            None,
        )),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "unexpected model current: {model_current}"
    );
    let model_promotion_id = model_current["data"]["id"].as_i64().unwrap();
    let pricing_at = chrono::Utc::now().timestamp_millis();
    let (status, effective) = send(
        &app_state,
        Method::GET,
        &format!("/promotion/effective?provider_id=95101&model_id=95201&pricing_at={pricing_at}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected effective: {effective}");
    assert_eq!(effective["data"]["pricing_at"], pricing_at);
    assert_eq!(
        effective["data"]["provider_candidate"]["id"],
        provider_promotion_id
    );
    assert_eq!(
        effective["data"]["model_candidate"]["id"],
        model_promotion_id
    );
    assert_eq!(effective["data"]["winner_scope"], "MODEL");
    assert_eq!(effective["data"]["winner"]["id"], model_promotion_id);
    assert_eq!(
        effective["data"]["override_reason"],
        "MODEL_OVERRIDES_PROVIDER"
    );

    let (status, ordered) = send(
        &app_state,
        Method::GET,
        "/promotion/list?page=1&page_size=100",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ordered["data"]["total"], 3);
    assert_eq!(ordered["data"]["items"][0]["id"], model_promotion_id);
    assert_eq!(ordered["data"]["items"][1]["id"], provider_promotion_id);

    let (status, models) = send(
        &app_state,
        Method::GET,
        "/promotion/list?scope=MODEL&page=1&page_size=100",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(models["data"]["total"], 1);
    assert_eq!(models["data"]["items"][0]["id"], model_promotion_id);

    let (status, active) = send(
        &app_state,
        Method::GET,
        &format!("/promotion/list?active_at={pricing_at}&page=1&page_size=100"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(active["data"]["total"], 2);

    database
        .execute_sqlite_batch(format!(
            "UPDATE promotion SET starts_at = 1 WHERE id = {model_promotion_id};"
        ))
        .await
        .unwrap();
    let (status, terminated) = send(
        &app_state,
        Method::POST,
        &format!("/promotion/{model_promotion_id}/terminate"),
        Some(json!({"expected_revision": 0})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected terminate: {terminated}");
    assert_eq!(terminated["data"]["phase"], "HISTORICAL");
    assert!(terminated["data"]["terminated_at"].as_i64().is_some());
}

#[tokio::test]
async fn promotion_controller_maps_validation_not_found_revision_and_state_conflicts() {
    let (database, app_state) = fixture("promotion-controller-errors.sqlite").await;
    let now = chrono::Utc::now().timestamp_millis();
    let future = now + 120_000;
    for (method, uri, body, expected_status, expected_code) in [
        (
            Method::POST,
            "/promotion".to_string(),
            Some(json!({
                "name": "bad multiplier",
                "description": null,
                "target": {"scope": "PROVIDER", "provider_id": 95101},
                "multiplier": 0.8,
                "starts_at": future,
                "ends_at": null
            })),
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::POST,
            "/promotion".to_string(),
            Some(json!({
                "name": "unknown field",
                "description": null,
                "target": {"scope": "PROVIDER", "provider_id": 95101},
                "multiplier": "0.8",
                "starts_at": future,
                "ends_at": null,
                "manual_amount_override": 1
            })),
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::POST,
            "/promotion".to_string(),
            Some(create_request(
                json!({"scope": "SOURCE", "source_id": 1}),
                Some(future),
                None,
            )),
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::POST,
            "/promotion".to_string(),
            Some(create_request(
                json!({"scope": "PROVIDER", "provider_id": 95101}),
                Some(-1),
                None,
            )),
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::GET,
            "/promotion/list?scope=SOURCE".to_string(),
            None,
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::GET,
            "/promotion/list?active_at=-1".to_string(),
            None,
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::GET,
            "/promotion/list?page_size=101".to_string(),
            None,
            StatusCode::BAD_REQUEST,
            1510,
        ),
        (
            Method::GET,
            "/promotion/999999".to_string(),
            None,
            StatusCode::NOT_FOUND,
            1511,
        ),
        (
            Method::GET,
            format!("/promotion/effective?provider_id=95101&model_id=95202&pricing_at={now}"),
            None,
            StatusCode::BAD_REQUEST,
            1510,
        ),
    ] {
        let (status, response) = send(&app_state, method, &uri, body).await;
        assert_eq!(
            status, expected_status,
            "unexpected response for {uri}: {response}"
        );
        assert_eq!(response["code"], expected_code, "unexpected code for {uri}");
    }

    let (status, first) = send(
        &app_state,
        Method::POST,
        "/promotion",
        Some(create_request(
            json!({"scope": "PROVIDER", "provider_id": 95101}),
            Some(future),
            Some(future + 60_000),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected first create: {first}");
    let id = first["data"]["id"].as_i64().unwrap();

    let (status, overlap) = send(
        &app_state,
        Method::POST,
        "/promotion",
        Some(create_request(
            json!({"scope": "PROVIDER", "provider_id": 95101}),
            Some(future + 1),
            Some(future + 30_000),
        )),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unexpected overlap: {overlap}"
    );
    assert_eq!(overlap["code"], 1513);

    let (status, stale) = send(
        &app_state,
        Method::PUT,
        &format!("/promotion/{id}"),
        Some(json!({
            "expected_revision": 99,
            "name": "stale",
            "description": null,
            "multiplier": "0.7",
            "starts_at": future,
            "ends_at": future + 60_000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "unexpected stale: {stale}");
    assert_eq!(stale["code"], 1512);

    let (status, state) = send(
        &app_state,
        Method::POST,
        &format!("/promotion/{id}/terminate"),
        Some(json!({"expected_revision": 0})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unexpected state conflict: {state}"
    );
    assert_eq!(state["code"], 1513);

    let malformed = create_promotion_router()
        .with_state(Arc::clone(&app_state))
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/promotion")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    let malformed = to_bytes(malformed.into_body(), usize::MAX).await.unwrap();
    let malformed: Value = serde_json::from_slice(&malformed).unwrap();
    assert_eq!(malformed["code"], 1510);

    database
        .execute_sqlite_batch("ALTER TABLE promotion RENAME TO promotion_unavailable;")
        .await
        .unwrap();
    let (status, internal) = send(&app_state, Method::GET, "/promotion/list", None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(internal["code"], 1100);
    assert_eq!(internal["msg"], "Promotion operation failed");
    assert_eq!(internal.as_object().unwrap().len(), 2);
}

#[tokio::test]
async fn promotion_router_rejects_delete_bulk_and_source_scope_routes() {
    let (_database, app_state) = fixture("promotion-controller-negative-routes.sqlite").await;
    for (method, uri) in [
        (Method::DELETE, "/promotion/1"),
        (Method::POST, "/promotion/bulk"),
        (Method::GET, "/promotion/source/1"),
        (Method::POST, "/promotion/source/1"),
    ] {
        let request = Request::builder()
            .method(method.clone())
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let response = create_promotion_router()
            .with_state(Arc::clone(&app_state))
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
    }
}

#[test]
fn promotion_query_parsers_are_strict_and_complete() {
    assert!(parse_list_query(Some("scope=PROVIDER&target_id=1")).is_ok());
    assert!(parse_list_query(Some("scope=MODEL")).is_ok());
    assert!(parse_list_query(Some("target_id=1")).is_err());
    assert!(parse_list_query(Some("scope=MODEL&scope=MODEL")).is_err());
    assert!(parse_list_query(Some("unknown=1")).is_err());
    assert!(parse_effective_query(Some("provider_id=1&model_id=2&pricing_at=0")).is_ok());
    assert!(parse_effective_query(Some("provider_id=1&model_id=2")).is_err());
    assert!(parse_effective_query(Some("provider_id=1&model_id=2&pricing_at=0&x=1")).is_err());
}

#[test]
fn manager_promotion_openapi_matches_routes_dtos_and_error_contracts() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-promotion.openapi.yaml"
    ))
    .expect("manager Promotion OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.1"));
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );
    let expected_operations: [(&str, &str, &[u64]); 7] = [
        ("/ai/manager/api/promotion/list", "get", &[1510]),
        ("/ai/manager/api/promotion", "post", &[1510, 1511, 1513]),
        ("/ai/manager/api/promotion/{id}", "get", &[1510, 1511]),
        (
            "/ai/manager/api/promotion/{id}",
            "put",
            &[1510, 1511, 1512, 1513],
        ),
        (
            "/ai/manager/api/promotion/{id}/cancel",
            "post",
            &[1510, 1511, 1512, 1513],
        ),
        (
            "/ai/manager/api/promotion/{id}/terminate",
            "post",
            &[1510, 1511, 1512, 1513],
        ),
        ("/ai/manager/api/promotion/effective", "get", &[1510, 1511]),
    ];
    let operation_count = document["paths"]
        .as_mapping()
        .unwrap()
        .values()
        .map(|path| {
            path.as_mapping()
                .unwrap()
                .keys()
                .filter_map(serde_yaml::Value::as_str)
                .filter(|method| matches!(*method, "get" | "post" | "put" | "delete"))
                .count()
        })
        .sum::<usize>();
    assert_eq!(operation_count, expected_operations.len());

    for (path, method, expected_domain_codes) in expected_operations {
        let operation = &document["paths"][path][method];
        assert!(operation.is_mapping(), "missing {method} {path}");
        let codes = operation["x-cyder-error-codes"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_u64)
            .collect::<Vec<_>>();
        let domain_codes = codes
            .iter()
            .copied()
            .filter(|code| *code >= 1510)
            .collect::<Vec<_>>();
        assert_eq!(domain_codes, expected_domain_codes, "{method} {path}");
        assert!(codes.contains(&1431), "{method} {path} must document auth");
        for status in ["200", "401", "500", "503"] {
            assert!(operation["responses"][status].is_mapping());
        }
        let success_ref = operation["responses"]["200"]["$ref"].as_str().unwrap();
        let response_name = success_ref.rsplit('/').next().unwrap();
        assert_eq!(
            document["components"]["responses"][response_name]["headers"]["Cache-Control"]["$ref"]
                .as_str(),
            Some("#/components/headers/NoStore")
        );
    }
    assert_eq!(
        document["components"]["schemas"]["PromotionTarget"]["discriminator"]["propertyName"]
            .as_str(),
        Some("scope")
    );
    assert_eq!(
            document["components"]["schemas"]["PromotionTargetSummary"]["discriminator"]
                ["propertyName"]
                .as_str(),
            Some("scope")
        );
    assert_eq!(
        document["components"]["schemas"]["PromotionMultiplier"]["type"].as_str(),
        Some("string")
    );
    assert!(document["paths"]["/ai/manager/api/promotion/{id}"]["delete"].is_null());
    assert!(document["paths"]["/ai/manager/api/promotion/bulk"].is_null());
    assert!(document["paths"]["/ai/manager/api/promotion/source/{id}"].is_null());
}
