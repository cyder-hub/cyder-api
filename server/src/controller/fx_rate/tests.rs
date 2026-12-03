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
    for valid in ["1", "7250000000000", "9223372036854775807"] {
        assert!(parse_rate_picos(valid).is_ok())
    }
    for invalid in ["", "0", "01", "+1", "1.0", "9223372036854775808"] {
        assert!(parse_rate_picos(invalid).is_err())
    }
    assert_eq!(parse_fact_query(None).unwrap(), (None, 50));
    for query in [
        "limit=201",
        "limit=1&limit=2",
        "cursor_id=1",
        "cursor_effective_at=0",
        "unknown=1",
        "cursor_observed_at=1&cursor_id=1",
    ] {
        assert!(parse_fact_query(Some(query)).is_err(), "{query}")
    }
    assert!(parse_fact_query(Some("cursor_effective_at=0&cursor_id=1&limit=200")).is_ok());
    assert!(
        serde_json::from_value::<ManualFxRateRequest>(
            json!({"expected_revision":0,"rate_picos":"1"})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<AutomaticFxSourceRequest>(
            json!({"expected_revision":0,"enabled":false})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<ManualFxRateRequest>(
            json!({"expected_revision":0,"expected_fact_id":null,"rate_picos":"1"})
        )
        .is_ok()
    );
    assert!(validate_pair(-1, None).is_err());
    assert!(validate_pair(0, Some(0)).is_err());
}

#[tokio::test]
async fn committed_configuration_failure_returns_the_saved_consistent_pair() {
    for (revision, fact_id) in [(0, None), (7, Some(123))] {
        let pair = cyder_domain::fx::FxStatePair::try_new(revision, fact_id).unwrap();
        let response = FxRateHttpError::from(FxRateAdminError::CommittedSourceUnavailable { pair })
            .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = to_bytes(response.into_body(), 2048).await.unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["code"], 1527);
        assert_eq!(value["committed"], true);
        assert_eq!(value["symbol"], "FX_SOURCE_COMMITTED_FOLLOWUP_FAILED");
        assert_eq!(value["resource"]["revision"], revision);
        assert_eq!(
            value["resource"]["current_fact_id"],
            serde_json::to_value(fact_id).unwrap()
        );
    }
}

#[tokio::test]
async fn fx_rate_controller_manual_idempotency_cursor_and_negative_contracts_work() {
    let database =
        crate::service::admin::model::audit_tests::current_database("fx-controller.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let (status, empty) = send_direct(&app_state, Method::GET, "/fx-rates/status", None).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["data"]["health"], "NOT_REFRESHED");
    assert_eq!(empty["data"]["automatic_enabled"], true);
    let preset = empty["data"]["current_fact_id"].as_i64().unwrap();
    assert!(empty["data"]["last_success_at"].is_null());
    let (_, current) = send_direct(&app_state, Method::GET, "/fx-rates/current", None).await;
    assert_eq!(current["data"]["current"]["id"], preset);
    assert_eq!(current["data"]["current"]["source"], "PRESET");
    assert_eq!(current["data"]["current"]["rate_numerator"], "72691");
    assert_eq!(current["data"]["current"]["rate_denominator"], "10907");
    let manual = json!({"expected_revision":0,"expected_fact_id":preset,"rate_picos":"7250000000000","reason":"  private operator evidence  "});
    let (status, saved) = send_direct(
        &app_state,
        Method::POST,
        "/fx-rates/manual",
        Some(manual.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let first = saved["data"]["fact"]["id"].as_i64().unwrap();
    assert_eq!(saved["data"]["status"]["revision"], 1);
    assert_eq!(saved["data"]["status"]["current_fact_id"], first);
    assert_eq!(saved["data"]["status"]["automatic_enabled"], false);
    assert_eq!(saved["data"]["fact"]["rate_numerator"], "29");
    assert_eq!(saved["data"]["fact"]["rate_denominator"], "4");
    assert_eq!(
        saved["data"]["fact"]["manual_reason"],
        "private operator evidence"
    );
    assert!(saved["data"].get("facts").is_none());
    assert!(saved["data"]["fact"].get("observation_id").is_none());
    assert!(saved["data"]["fact"].get("derivation").is_none());
    let (status, retry) = send_direct(
        &app_state,
        Method::POST,
        "/fx-rates/manual",
        Some(manual.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retry["data"]["created"], false);
    assert_eq!(retry["data"]["changed"], false);
    assert_eq!(retry["data"]["fact"]["id"], first);
    let mut conflict = manual.clone();
    conflict["rate_picos"] = json!("8000000000000");
    let (status, error) =
        send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(conflict)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], 1524);
    let changed = json!({"expected_revision":1,"expected_fact_id":first,"rate_picos":"7250000000000","reason":"changed note"});
    let (status, second) =
        send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(changed)).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let second = second["data"]["fact"]["id"].as_i64().unwrap();
    assert_ne!(second, first);
    let mut back = manual.clone();
    back["expected_revision"] = json!(1);
    back["expected_fact_id"] = json!(second);
    let (status, third) =
        send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(back)).await;
    assert_eq!(status, StatusCode::OK, "{third}");
    let third = third["data"]["fact"]["id"].as_i64().unwrap();
    assert_ne!(third, first);
    let (status, page) =
        send_direct(&app_state, Method::GET, "/fx-rates/facts?limit=2", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["data"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["data"]["items"][0]["id"], third);
    let cursor = page["data"]["next_cursor_effective_at"].as_i64().unwrap();
    let id = page["data"]["next_cursor_id"].as_i64().unwrap();
    let (_, page2) = send_direct(
        &app_state,
        Method::GET,
        &format!("/fx-rates/facts?cursor_effective_at={cursor}&cursor_id={id}&limit=2"),
        None,
    )
    .await;
    assert_eq!(page2["data"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(page2["data"]["items"][0]["id"], first);
    assert_eq!(page2["data"]["items"][1]["id"], preset);
    assert_eq!(page2["data"]["items"][1]["source"], "PRESET");
    assert!(page2["data"]["next_cursor_id"].is_null());
    let (_, current) = send_direct(&app_state, Method::GET, "/fx-rates/current", None).await;
    assert_eq!(current["data"]["current"]["id"], third);
    assert_eq!(current["data"]["inverse"]["rate_numerator"], "4");
    assert_eq!(current["data"]["inverse"]["rate_denominator"], "29");
    assert!(current["data"].get("pairs").is_none());
    let (status, fact) = send_direct(
        &app_state,
        Method::GET,
        &format!("/fx-rates/facts/{first}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fact["data"]["id"], first);
    assert_eq!(fact["data"].as_object().unwrap().len(), 9);
    let (status, _) = send_direct(&app_state, Method::GET, "/fx-rates/facts/1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for uri in [
        "/fx-rates/facts?limit=201",
        "/fx-rates/facts?cursor_id=1",
        "/fx-rates/facts?cursor_effective_at=0&cursor_id=1",
    ] {
        let (status, _) = send_direct(&app_state, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}")
    }
    for field in [
        "operation_id",
        "base_currency",
        "quote_currency",
        "effective_at",
        "provider_date",
    ] {
        let mut invalid = manual.clone();
        invalid[field] = json!("retired");
        let (status, body) =
            send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(invalid)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}");
        assert_eq!(body["code"], 1522);
    }
    let (status, _) = send_direct(
        &app_state,
        Method::PUT,
        "/fx-rates/automatic-source",
        Some(json!({"expected_revision":0,"expected_fact_id":null,"enabled":true})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "stale pair must fail before any network fetch"
    );
    let (status, unchanged) = send_direct(
        &app_state,
        Method::PUT,
        "/fx-rates/automatic-source",
        Some(json!({"expected_revision":123,"expected_fact_id":1,"enabled":false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unchanged["data"]["outcome"], "UNCHANGED");
    assert_eq!(unchanged["data"]["status"]["revision"], 1);
    assert_eq!(unchanged["data"]["status"]["current_fact_id"], third);
    let (status, refresh) = send_direct(&app_state, Method::POST, "/fx-rates/refresh", None).await;
    assert_eq!(status, StatusCode::OK, "{refresh}");
    assert_eq!(refresh["data"]["outcome"], "DISABLED");
    assert!(refresh["data"]["status"]["last_attempt_at"].is_null());
    for (method, uri) in [
        (Method::DELETE, "/fx-rates/facts"),
        (Method::DELETE, "/fx-rates/manual"),
        (Method::PATCH, "/fx-rates/automatic-source"),
    ] {
        assert_eq!(
            send_direct(&app_state, method, uri, None).await.0,
            StatusCode::NOT_FOUND
        )
    }
    app_state.evidence_writer().close_and_drain().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn fx_manual_optional_unicode_reason_and_explicit_nullable_state_pair_are_enforced() {
    let database = crate::service::admin::model::audit_tests::current_database(
        "fx-controller-optional.sqlite",
    )
    .await;
    let app_state = create_test_app_state(database.clone()).await;
    let (_, initial) = send_direct(&app_state, Method::GET, "/fx-rates/status", None).await;
    let preset = initial["data"]["current_fact_id"].as_i64().unwrap();
    let (status, off) = send_direct(
        &app_state,
        Method::PUT,
        "/fx-rates/automatic-source",
        Some(json!({"expected_revision":0,"expected_fact_id":preset,"enabled":false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["data"]["outcome"], "DISABLED");
    assert_eq!(off["data"]["status"]["revision"], 1);
    for invalid in [
        json!({"expected_revision":1,"rate_picos":"1"}),
        json!({"expected_revision":1,"expected_fact_id":0,"rate_picos":"1"}),
        json!({"expected_revision":1,"expected_fact_id":null,"enabled":false,"provider":"CUSTOM"}),
    ] {
        let uri = if invalid.get("enabled").is_some() {
            "/fx-rates/automatic-source"
        } else {
            "/fx-rates/manual"
        };
        let method = if invalid.get("enabled").is_some() {
            Method::PUT
        } else {
            Method::POST
        };
        assert_eq!(
            send_direct(&app_state, method, uri, Some(invalid)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let base = json!({"expected_revision":1,"expected_fact_id":preset,"rate_picos":"1"});
    let (status, saved) = send_direct(
        &app_state,
        Method::POST,
        "/fx-rates/manual",
        Some(base.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(saved["data"]["fact"]["manual_reason"].is_null());
    let id = saved["data"]["fact"]["id"].as_i64().unwrap();
    assert_eq!(saved["data"]["status"]["revision"], 1);
    let mut blank = base.clone();
    blank["reason"] = json!("   ");
    let (_, retry) = send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(blank)).await;
    assert_eq!(retry["data"]["changed"], false);
    let mut full = base;
    full["expected_fact_id"] = json!(id);
    full["reason"] = json!("汇".repeat(500));
    let (status, valid) = send_direct(
        &app_state,
        Method::POST,
        "/fx-rates/manual",
        Some(full.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{valid}");
    assert_eq!(
        valid["data"]["fact"]["manual_reason"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        500
    );
    for reason in ["汇".repeat(501), "invalid\0note".into()] {
        full["expected_fact_id"] = valid["data"]["fact"]["id"].clone();
        full["reason"] = json!(reason);
        let (status, error) = send_direct(
            &app_state,
            Method::POST,
            "/fx-rates/manual",
            Some(full.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    }
    let (_, page) = send_direct(&app_state, Method::GET, "/fx-rates/facts", None).await;
    assert_eq!(page["data"]["items"].as_array().unwrap().len(), 3);
    app_state.evidence_writer().close_and_drain().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn manager_fx_route_enforces_auth_no_store_and_web_security() {
    let database =
        crate::service::admin::model::audit_tests::current_database("fx-manager-security.sqlite")
            .await;
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish_for_test(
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
    fn references_exist(root: &serde_yaml::Value, node: &serde_yaml::Value) {
        match node {
            serde_yaml::Value::Mapping(mapping) => {
                for (key, value) in mapping {
                    if key.as_str() == Some("$ref") {
                        let reference = value.as_str().unwrap();
                        let path = reference
                            .strip_prefix("#/")
                            .expect("FX contract uses local references");
                        let resolved = path.split('/').fold(root, |value, key| &value[key]);
                        assert!(
                            !resolved.is_null(),
                            "missing OpenAPI reference: {reference}"
                        );
                    }
                    references_exist(root, value);
                }
            }
            serde_yaml::Value::Sequence(values) => {
                for value in values {
                    references_exist(root, value);
                }
            }
            _ => {}
        }
    }
    references_exist(&document, &document);
    let manual = &document["components"]["schemas"]["ManualFxRateRequest"];
    assert_eq!(manual["properties"].as_mapping().unwrap().len(), 4);
    for field in ["expected_revision", "expected_fact_id", "rate_picos"] {
        assert!(
            manual["required"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some(field))
        );
    }
    assert_eq!(
        document["components"]["schemas"]["FxRateFact"]["properties"]
            .as_mapping()
            .unwrap()
            .len(),
        9
    );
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
            vec![1522, 1524],
        ),
        (
            "/api/admin/fx-rates/refresh",
            "post",
            "refreshFxRates",
            vec![1525],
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
    for schema in ["FxRateFact", "FxExactRatio", "FxCurrentRates"] {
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
        7
    );
    assert_eq!(
            document["components"]["schemas"]["ManualFxRateRequest"]["properties"]
                ["rate_picos"]["pattern"]
                .as_str(),
            Some("^[1-9][0-9]{0,18}$")
        );
}
