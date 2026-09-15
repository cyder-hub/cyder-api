use axum::{
    body::{Body, to_bytes},
    http::{Method, Request},
};
use serde_json::json;
use tower::ServiceExt;

use super::*;
use {
    crate::service::app_state::create_test_app_state,
    cyder_database::{
        TestDatabase,
        api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
    },
    cyder_domain::enums::Action,
};

async fn send_direct(
    app_state: &Arc<AppState>,
    method: Method,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = if let Some(body) = body {
        builder = builder.header("content-type", "application/json");
        Body::from(serde_json::to_vec(&body).unwrap())
    } else {
        Body::empty()
    };
    let response = create_credit_account_router()
        .with_state(Arc::clone(app_state))
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, body)
}

fn key_payload() -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: "credit-controller".to_string(),
        description: None,
        default_action: Some(Action::Allow),
        is_enabled: Some(true),
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: None,
        credit_account: CreateApiKeyCreditAccountPayload {
            currency_code: AccountCurrency::Cny,
            opening_balance_micros: 0,
            replenishment_plan: RequiredNullable(None),
        },
    }
}

#[test]
fn credit_command_and_cursor_parsers_are_strict() {
    assert!(parse_operation_id("018f4f52-b6a1-7b5d-b5a1-010203040511").is_ok());
    assert!(parse_operation_id("018F4F52-B6A1-7B5D-B5A1-010203040511").is_err());
    assert_eq!(parse_transaction_query(None).unwrap(), (None, 50));
    assert!(parse_transaction_query(Some("limit=200")).is_ok());
    assert!(parse_transaction_query(Some("limit=201")).is_err());
    assert!(parse_transaction_query(Some("cursor_id=1")).is_err());
    assert!(parse_transaction_query(Some("x=1")).is_err());

    assert!(
        serde_json::from_value::<ExpectedRevisionRequest>(json!({
            "expected_revision": 1
        }))
        .is_ok()
    );
    assert!(
        serde_json::from_value::<ExpectedRevisionRequest>(json!({
            "expected_revision": 1,
            "extra": true
        }))
        .is_err()
    );
}

#[tokio::test]
async fn credit_controller_adjustment_plan_currency_cursor_and_errors_work() {
    let database = TestDatabase::new_sqlite_default("r76-credit-controller.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(key_payload())
        .await
        .unwrap();
    let account_id = created.detail.credit_account.id;

    let (status, body) = send_direct(
        &app_state,
        Method::GET,
        &format!("/credit-accounts/{account_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["available_amount_micros"], 0);
    assert_eq!(body["data"]["in_flight_count"], 0);
    assert!(
        body["data"]["replenishment_timezone"]
            .as_str()
            .is_some_and(|timezone| !timezone.is_empty())
    );

    let (status, consumption) = send_direct(
        &app_state,
        Method::POST,
        "/credit-accounts/consumption/query",
        Some(json!({
            "range": { "start_time": 1, "end_time": 86_400_001 },
            "timezone": "UTC",
            "interval": "DAY",
            "api_key_ids": [created.detail.id]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{consumption}");
    assert_eq!(consumption["data"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(consumption["data"]["items"][0]["amount_picos"], "0");
    assert_eq!(consumption["data"]["items"][0]["debit_request_count"], 0);
    assert_eq!(
        consumption["data"]["items"][0]["trend"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let (status, invalid_consumption) = send_direct(
        &app_state,
        Method::POST,
        "/credit-accounts/consumption/query",
        Some(json!({
            "range": { "start_time": 1, "end_time": 2 },
            "interval": "DAY",
            "api_key_ids": [created.detail.id, created.detail.id]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_consumption}");
    assert_eq!(invalid_consumption["code"], 1527);

    let operation_id = "018f4f52-b6a1-7b5d-b5a1-010203040711";
    let adjustment = json!({
        "operation_id": operation_id,
        "operation": "DEDUCT",
        "amount_micros": 7,
        "reason": " controlled negative balance "
    });
    let (status, adjusted) = send_direct(
        &app_state,
        Method::POST,
        &format!("/credit-accounts/{account_id}/adjustments"),
        Some(adjustment.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{adjusted}");
    assert_eq!(adjusted["data"]["created"], true);
    assert_eq!(adjusted["data"]["receipt"]["operation_id"], operation_id);
    assert_eq!(adjusted["data"]["receipt"]["applied_delta_micros"], -7);
    assert_eq!(
        adjusted["data"]["receipt"]["resulting_available_amount_micros"],
        -7
    );
    assert_eq!(adjusted["data"]["account"]["available_amount_micros"], -7);
    let (status, replay) = send_direct(
        &app_state,
        Method::POST,
        &format!("/credit-accounts/{account_id}/adjustments"),
        Some(adjustment),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["data"]["created"], false);

    let (status, page) = send_direct(
        &app_state,
        Method::GET,
        &format!("/credit-accounts/{account_id}/transactions?limit=1"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["data"]["items"][0]["amount_micros"], -7);
    assert_eq!(
        page["data"]["items"][0]["manager_operation_id"],
        operation_id
    );
    assert_eq!(
        page["data"]["items"][0]["reason"],
        "controlled negative balance"
    );
    assert!(page["data"]["items"][0]["request_id"].is_null());

    let (status, invalid) = send_direct(
        &app_state,
        Method::POST,
        &format!("/credit-accounts/{account_id}/adjustments"),
        Some(json!({
            "operation_id": operation_id,
            "operation": "ADD",
            "amount_micros": 1,
            "reason": "x",
            "unknown": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    assert_eq!(invalid["code"], 1527);

    let (status, plan) = send_direct(
        &app_state,
        Method::PUT,
        &format!("/credit-accounts/{account_id}/replenishment-plan"),
        Some(json!({
            "expected_revision": 0,
            "mode": "TOP_UP_TO",
            "interval": "DAILY",
            "grant_amount_micros": null,
            "cap_amount_micros": null,
            "target_amount_micros": 50
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["data"]["replenishment_plan"]["revision"], 1);
    assert!(plan["data"]["replenishment_plan"]["version_id"].is_i64());
    assert_eq!(plan["data"]["replenishment_plan"]["version_no"], 1);
    assert_eq!(plan["data"]["replenishment_plan"]["schema_version"], 1);

    let (status, conflict) = send_direct(
        &app_state,
        Method::PUT,
        &format!("/credit-accounts/{account_id}/currency"),
        Some(json!({ "expected_revision": 0, "currency_code": "USD" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["code"], 1529);

    let (status, disabled) = send_direct(
        &app_state,
        Method::DELETE,
        &format!("/credit-accounts/{account_id}/replenishment-plan"),
        Some(json!({ "expected_revision": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["data"]["replenishment_plan"]["enabled"], false);
}

#[test]
fn credit_account_openapi_matches_routes_strict_dtos_errors_and_no_store() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-credit-account.openapi.yaml"
    ))
    .expect("credit account OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );
    for (path, method) in [
        ("/ai/manager/api/credit-accounts/consumption/query", "post"),
        ("/ai/manager/api/credit-accounts/{id}", "get"),
        ("/ai/manager/api/credit-accounts/{id}/transactions", "get"),
        ("/ai/manager/api/credit-accounts/{id}/adjustments", "post"),
        ("/ai/manager/api/credit-accounts/{id}/currency", "put"),
        (
            "/ai/manager/api/credit-accounts/{id}/replenishment-plan",
            "put",
        ),
        (
            "/ai/manager/api/credit-accounts/{id}/replenishment-plan",
            "delete",
        ),
    ] {
        let operation = &document["paths"][path][method];
        assert!(operation.is_mapping(), "missing {method} {path}");
        assert!(operation["x-cyder-error-codes"].is_sequence());
        let response_ref = operation["responses"]["200"]["$ref"]
            .as_str()
            .expect("success response ref");
        let response_name = response_ref
            .strip_prefix("#/components/responses/")
            .expect("local response ref");
        assert_eq!(
            document["components"]["responses"][response_name]["headers"]["Cache-Control"]["$ref"]
                .as_str(),
            Some("#/components/headers/NoStore")
        );
    }
    assert_eq!(
        document["components"]["schemas"]["ExpectedRevisionRequest"]["additionalProperties"]
            .as_bool(),
        Some(false)
    );
    for schema in [
        "CreditConsumptionQueryRequest",
        "CreditConsumptionTimeRange",
        "CreditConsumptionCoverage",
        "CreditConsumptionTrendPoint",
        "CreditConsumptionAccount",
        "CreditConsumptionQueryResponse",
    ] {
        assert_eq!(
            document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
            Some(false),
            "schema {schema} should be closed",
        );
    }
    assert_eq!(
        document["components"]["schemas"]["CreditAdjustmentRequest"]["properties"]["amount_micros"]
            ["maximum"]
            .as_i64(),
        Some(cyder_domain::credit::MAX_MANAGER_AMOUNT_MICROS)
    );
    let detail_required =
        document["components"]["schemas"]["CreditAccountDetail"]["allOf"][1]["required"]
            .as_sequence()
            .expect("credit account detail required fields");
    assert!(
        detail_required
            .iter()
            .any(|field| { field.as_str() == Some("replenishment_timezone") })
    );
    let transaction_required = document["components"]["schemas"]["CreditTransaction"]["required"]
        .as_sequence()
        .expect("credit transaction required fields");
    assert!(
        transaction_required
            .iter()
            .any(|field| { field.as_str() == Some("request_id") })
    );
    assert!(
        transaction_required
            .iter()
            .any(|field| { field.as_str() == Some("manager_operation_id") })
    );
    let codes = document["components"]["schemas"]["ManagerError"]["properties"]["code"]["enum"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_u64)
        .collect::<Vec<_>>();
    for code in [1527, 1528, 1529, 1530, 1531] {
        assert!(codes.contains(&code));
    }
}
