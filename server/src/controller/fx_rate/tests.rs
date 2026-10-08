use std::net::SocketAddr;

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::{
    config::ClientIdentityConfig,
    ingress::{
        client_identity::ClientIdentityResolver,
        web_security::{MANAGER_CONTENT_SECURITY_POLICY, MANAGER_PERMISSIONS_POLICY},
    },
    service::app_state::create_test_app_state,
};
use cyder_database::TestDatabase;

async fn send_direct(
    app_state: &Arc<AppState>,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = if let Some(value) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&value).unwrap())
    } else {
        Body::empty()
    };
    let response = create_fx_rate_router()
        .layer(axum::Extension(
            crate::service::admin::model::audit_tests::actor(
                cyder_domain::user::UserOperation::PricingManagement,
            ),
        ))
        .with_state(Arc::clone(app_state))
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, body)
}

#[test]
fn manual_and_fact_query_parsers_are_strict() {
    assert!(parse_canonical_operation_id("018f4f52-b6a1-7b5d-b5a1-010203040511").is_ok());
    assert!(parse_canonical_operation_id("018F4F52-B6A1-7B5D-B5A1-010203040511").is_err());
    for valid in ["1", "7250000000000", "9223372036854775807"] {
        assert!(parse_rate_picos(valid).is_ok(), "{valid}");
    }
    for invalid in ["", "0", "01", "+1", "1.0", "9223372036854775808"] {
        assert!(parse_rate_picos(invalid).is_err(), "{invalid}");
    }
    assert_eq!(parse_fact_query(None).unwrap(), (None, 50));
    assert!(parse_fact_query(Some("limit=200")).is_ok());
    assert!(parse_fact_query(Some("limit=201")).is_err());
    assert!(parse_fact_query(Some("limit=1&limit=2")).is_err());
    assert!(parse_fact_query(Some("cursor_id=1")).is_err());
    assert!(parse_fact_query(Some("unknown=1")).is_err());
}

#[tokio::test]
async fn fx_rate_controller_manual_idempotency_cursor_and_negative_contracts_work() {
    let database =
        crate::service::admin::model::audit_tests::current_database("r76-fx-controller.sqlite")
            .await;
    let app_state = create_test_app_state(database.clone()).await;

    let (status, body) = send_direct(&app_state, Method::GET, "/fx-rates/status", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["health"], "MISSING");

    let operation_id = "018f4f52-b6a1-7b5d-b5a1-010203040511";
    let manual = json!({
        "operation_id": operation_id,
        "base_currency": "usd",
        "quote_currency": "cny",
        "rate_picos": "7250000000000",
        "reason": "  operator evidence  "
    });
    let (status, created) = send_direct(
        &app_state,
        Method::POST,
        "/fx-rates/manual",
        Some(manual.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["data"]["created"], true);
    assert_eq!(created["data"]["status"]["health"], "MANUAL_OVERRIDE");
    assert_eq!(
        created["data"]["facts"][0]["manual_reason"],
        "operator evidence"
    );
    let (status, current_rates) =
        send_direct(&app_state, Method::GET, "/fx-rates/current", None).await;
    assert_eq!(status, StatusCode::OK, "{current_rates}");
    assert_eq!(current_rates["data"]["pairs"].as_array().unwrap().len(), 4);
    let cny = &current_rates["data"]["pairs"][0];
    assert_eq!(cny["base_currency"], "USD");
    assert_eq!(cny["quote_currency"], "CNY");
    assert_eq!(cny["status"], "AVAILABLE");
    assert_eq!(cny["current"]["rate_numerator"], "29");
    assert_eq!(cny["current"]["rate_denominator"], "4");
    assert_eq!(cny["history"].as_array().unwrap().len(), 1);
    assert_eq!(current_rates["data"]["pairs"][1]["status"], "MISSING");
    let direct_fact_id = created["data"]["facts"][0]["id"].as_i64().unwrap();
    let (status, direct_fact) = send_direct(
        &app_state,
        Method::GET,
        &format!("/fx-rates/facts/{direct_fact_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{direct_fact}");
    assert_eq!(direct_fact["data"]["id"], direct_fact_id);
    let (status, missing_fact) =
        send_direct(&app_state, Method::GET, "/fx-rates/facts/1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing_fact}");
    assert_eq!(missing_fact["code"], 1002);
    let observation_id = created["data"]["observation_id"].clone();

    let (status, replay) = send_direct(
        &app_state,
        Method::POST,
        "/fx-rates/manual",
        Some(manual.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["data"]["created"], false);
    assert_eq!(replay["data"]["observation_id"], observation_id);

    let mut conflict = manual.clone();
    conflict["rate_picos"] = json!("8000000000000");
    let (status, body) =
        send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(conflict)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], 1524);

    let mut unknown = manual;
    unknown["unknown"] = json!(true);
    let (status, body) =
        send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(unknown)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 1522);

    let (status, facts) =
        send_direct(&app_state, Method::GET, "/fx-rates/facts?limit=1", None).await;
    assert_eq!(status, StatusCode::OK, "{facts}");
    assert_eq!(facts["data"]["items"].as_array().unwrap().len(), 1);
    let cursor_observed_at = facts["data"]["next_cursor_observed_at"].as_i64().unwrap();
    let cursor_id = facts["data"]["next_cursor_id"].as_i64().unwrap();
    let (status, second_page) = send_direct(
        &app_state,
        Method::GET,
        &format!(
            "/fx-rates/facts?limit=1&cursor_observed_at={cursor_observed_at}&cursor_id={cursor_id}"
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second_page}");
    assert_ne!(
        second_page["data"]["items"][0]["id"],
        facts["data"]["items"][0]["id"]
    );
    let (status, body) = send_direct(
        &app_state,
        Method::GET,
        "/fx-rates/facts?cursor_observed_at=1&cursor_id=9223372036854775807",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 1523);

    let revision = replay["data"]["status"]["source_state"]["revision"]
        .as_i64()
        .unwrap();
    let (status, body) = send_direct(
        &app_state,
        Method::PUT,
        "/fx-rates/automatic-source",
        Some(json!({
            "expected_revision": revision,
            "enabled": false,
            "provider": "CUSTOM"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 1522);
    let (status, disabled) = send_direct(
        &app_state,
        Method::PUT,
        "/fx-rates/automatic-source",
        Some(json!({
            "expected_revision": revision,
            "enabled": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["data"]["outcome"], "DISABLED");
    let (status, body) = send_direct(
        &app_state,
        Method::PUT,
        "/fx-rates/automatic-source",
        Some(json!({
            "expected_revision": revision + 1,
            "enabled": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], 1524);
    let (status, refresh) = send_direct(&app_state, Method::POST, "/fx-rates/refresh", None).await;
    assert_eq!(status, StatusCode::OK, "{refresh}");
    assert_eq!(refresh["data"]["outcome"], "DISABLED");

    for (method, uri) in [
        (Method::DELETE, "/fx-rates/facts"),
        (Method::DELETE, "/fx-rates/manual"),
        (Method::PATCH, "/fx-rates/automatic-source"),
    ] {
        let (status, _) = send_direct(&app_state, method, uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn manager_fx_route_enforces_auth_no_store_and_web_security() {
    let database = crate::service::admin::model::audit_tests::current_database(
        "r76-fx-manager-security.sqlite",
    )
    .await;
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(
            database.database_url(),
            std::time::Duration::from_secs(5),
        )
        .unwrap(),
    );
    let app_state = create_test_app_state(database.clone()).await;
    let tokens = app_state
        .auth()
        .bootstrap_admin("manager FX security password")
        .await
        .unwrap();
    let send = |token: Option<String>| {
        let app_state = Arc::clone(&app_state);
        async move {
            let mut builder = Request::builder()
                .method(Method::GET)
                .uri("/api/admin/fx-rates/status");
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let mut request = builder.body(Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_260))));
            super::super::create_application_router(
                Arc::clone(&app_state),
                Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            )
            .with_state(app_state)
            .oneshot(request)
            .await
            .unwrap()
        }
    };
    let unauthorized = send(None).await;
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(unauthorized.headers()[header::CACHE_CONTROL], "no-store");
    let authorized = send(Some(tokens.access_token)).await;
    assert_eq!(authorized.status(), StatusCode::OK);
    assert_eq!(authorized.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        authorized.headers()["content-security-policy"],
        MANAGER_CONTENT_SECURITY_POLICY
    );
    assert_eq!(
        authorized.headers()["permissions-policy"],
        MANAGER_PERMISSIONS_POLICY
    );
}

#[test]
fn manager_fx_openapi_matches_routes_dtos_and_error_registry() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-fx-rate.openapi.yaml"
    ))
    .expect("manager FX OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.1"));
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );
    let expected = [
        (
            "/api/admin/fx-rates/status",
            "get",
            "getFxRateStatus",
            vec![],
        ),
        (
            "/api/admin/fx-rates/current",
            "get",
            "getCurrentFxRates",
            vec![],
        ),
        (
            "/api/admin/fx-rates/facts",
            "get",
            "listFxRateFacts",
            vec![1522, 1523],
        ),
        (
            "/api/admin/fx-rates/facts/{id}",
            "get",
            "getFxRateFact",
            vec![1522],
        ),
        (
            "/api/admin/fx-rates/manual",
            "post",
            "recordManualFxRate",
            vec![1522, 1524],
        ),
        (
            "/api/admin/fx-rates/automatic-source",
            "put",
            "configureAutomaticFxSource",
            vec![1522, 1524, 1525],
        ),
        (
            "/api/admin/fx-rates/refresh",
            "post",
            "refreshFxRates",
            vec![1524, 1525],
        ),
    ];
    assert_eq!(
        document["paths"].as_mapping().unwrap().len(),
        expected.len()
    );
    for (path, method, operation_id, domain_codes) in expected {
        let operation = &document["paths"][path][method];
        assert_eq!(operation["operationId"].as_str(), Some(operation_id));
        let codes = operation["x-cyder-error-codes"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_u64)
            .collect::<Vec<_>>();
        for access_code in [1410, 1411, 1414] {
            assert!(codes.contains(&access_code));
        }
        assert!(codes.contains(&1100));
        assert!(codes.contains(&1526));
        assert_eq!(
            codes
                .iter()
                .copied()
                .filter(|code| (1522..=1525).contains(code))
                .collect::<Vec<_>>(),
            domain_codes
        );
        for status in ["200", "401", "500", "503"] {
            assert!(
                operation["responses"][status].is_mapping(),
                "{method} {path} {status}"
            );
        }
    }
    for request in ["ManualFxRateRequest", "AutomaticFxSourceRequest"] {
        assert_eq!(
            document["components"]["schemas"][request]["additionalProperties"].as_bool(),
            Some(false)
        );
    }
    for schema in ["FxCurrentRatePoint", "FxCurrentPair", "FxCurrentRates"] {
        assert_eq!(
            document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
            Some(false),
            "schema {schema} should be closed",
        );
    }
    assert_eq!(
        document["components"]["schemas"]["FxSourceHealth"]["enum"]
            .as_sequence()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(
            document["components"]["schemas"]["ManualFxRateRequest"]["properties"]
                ["rate_picos"]["pattern"]
                .as_str(),
            Some("^[1-9][0-9]{0,18}$")
        );
}
