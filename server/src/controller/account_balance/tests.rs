use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use serde_json::Value;
use tower::ServiceExt;

use super::*;
use crate::{
    config::ClientIdentityConfig,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        admin::user::{CreateUserKeyRequest, CreateUserRequest, UserKeyIssued, UserView},
        app_state::create_test_app_state,
    },
};
use cyder_database::TestDatabase;
use cyder_domain::{credit::AccountCurrency, enums::Action};

#[path = "../../../../crates/database/tests/fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[path = "../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

async fn candidate_state(file_name: &str) -> (TestDatabase, Arc<AppState>) {
    let database = TestDatabase::new_sqlite_default(file_name).await;
    baseline::seed(&database).await;
    assert!(transition::apply(&database, false).unwrap());
    let state = create_test_app_state(database.clone()).await;
    (database, state)
}

async fn create_key(
    state: &Arc<AppState>,
    username: &str,
    is_enabled: bool,
    expires_at: Option<i64>,
) -> (UserView, UserKeyIssued) {
    let user = state
        .admin()
        .user
        .create_user(CreateUserRequest {
            username: username.into(),
            nickname: username.into(),
            currency_code: AccountCurrency::Cny,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let key = state
        .admin()
        .user
        .issue_key(
            user.id,
            CreateUserKeyRequest {
                name: format!("{username}_key"),
                description: None,
                default_action: Action::Allow,
                is_enabled,
                expires_at,
                acl_rules: vec![],
            },
        )
        .await
        .unwrap();
    (user, key)
}

fn request(path: &str, authorization: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(authorization) = authorization {
        builder = builder.header(header::AUTHORIZATION, authorization);
    }
    builder.body(Body::empty()).unwrap()
}

async fn body_bytes(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

async fn body_json(response: Response) -> Value {
    serde_json::from_slice(&body_bytes(response).await).unwrap()
}

async fn send_direct(app_state: &Arc<AppState>, request: Request<Body>) -> Response {
    create_account_balance_router()
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .unwrap()
}

async fn send_application(app_state: &Arc<AppState>, mut request: Request<Body>) -> Response {
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            31_280,
        ))));
    crate::controller::create_application_router(
        Arc::clone(app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(app_state))
    .oneshot(request)
    .await
    .unwrap()
}

#[tokio::test]
async fn exact_json_number_and_bearer_error_contract_are_no_store() {
    let (database, app_state) = candidate_state("account-balance-http-exact.sqlite").await;
    let (user, key) = create_key(&app_state, "http_exact", true, None).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE credit_balance_projection
                SET revision = revision + 1,
                    available_amount_picos = 29050000000001,
                    updated_at = updated_at + 1
              WHERE credit_account_id = {}",
            user.wallet.account_id
        ))
        .await
        .unwrap();

    let response = send_direct(
        &app_state,
        request("/account/balance", Some(&format!("Bearer {}", key.api_key))),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_bytes(response).await,
        br#"{"balance":"29.050000000001","balance_number":29.050000000001,"currency":"CNY"}"#
    );

    for authorization in [
        None,
        Some("Basic abc"),
        Some("Bearer"),
        Some("Bearer invalid"),
        Some("Bearer cyder-unknown"),
    ] {
        let response = send_direct(&app_state, request("/account/balance", authorization)).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Bearer");
        assert_eq!(
            body_json(response).await["error"]["code"],
            "INVALID_API_KEY"
        );
    }

    let with_query = send_direct(
        &app_state,
        request(
            "/account/balance?account_id=1",
            Some(&format!("Bearer {}", key.api_key)),
        ),
    )
    .await;
    assert_eq!(with_query.status(), StatusCode::BAD_REQUEST);
    assert_eq!(with_query.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(with_query).await["error"]["code"],
        "INVALID_REQUEST"
    );

    for method in [Method::POST, Method::OPTIONS] {
        let response = send_direct(
            &app_state,
            Request::builder()
                .method(method)
                .uri("/account/balance")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(
            response
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
    }
}

#[test]
fn response_number_preserves_zero_negative_twelve_digits_and_integer_boundaries() {
    for (balance, expected) in [
        (
            "0",
            r#"{"balance":"0","balance_number":0,"currency":"USD"}"#,
        ),
        (
            "-0.000000000001",
            r#"{"balance":"-0.000000000001","balance_number":-0.000000000001,"currency":"USD"}"#,
        ),
        (
            "9223372.036854775807",
            r#"{"balance":"9223372.036854775807","balance_number":9223372.036854775807,"currency":"USD"}"#,
        ),
        (
            "-9223372.036854775808",
            r#"{"balance":"-9223372.036854775808","balance_number":-9223372.036854775808,"currency":"USD"}"#,
        ),
    ] {
        let response = AccountBalanceResponse::try_from(AccountBalanceView {
            balance: balance.to_string(),
            currency: AccountCurrency::Usd,
        })
        .unwrap();
        assert_eq!(serde_json::to_string(&response).unwrap(), expected);
    }
}

#[tokio::test]
async fn application_balance_route_exists_only_at_the_fixed_ai_root() {
    let (_database, app_state) = candidate_state("account-balance-http-routes.sqlite").await;
    let (_, key) = create_key(&app_state, "http_routes", true, None).await;
    let authorization = format!("Bearer {}", key.api_key);

    let response = send_application(
        &app_state,
        request("/ai/account/balance", Some(&authorization)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");

    for path in ["/gateway/account/balance", "/account/balance"] {
        let response = send_application(&app_state, request(path, Some(&authorization))).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "route {path}");
    }

    for path in [
        "/ai/openai/account/balance",
        "/ai/responses/account/balance",
        "/ai/anthropic/account/balance",
        "/ai/gemini/account/balance",
    ] {
        let response = send_application(&app_state, request(path, Some(&authorization))).await;
        assert_ne!(
            response.status(),
            StatusCode::OK,
            "no protocol alias may exist at {path}"
        );
        assert!(
            body_json(response).await.get("balance").is_none(),
            "protocol-family handling must not produce the account-balance contract"
        );
    }
}

#[tokio::test]
async fn disabled_expired_account_and_service_failures_map_to_public_codes() {
    let (database, app_state) = candidate_state("account-balance-http-errors.sqlite").await;
    let (_, disabled) = create_key(&app_state, "http_disabled", false, Some(1)).await;
    let (_, expired) = create_key(&app_state, "http_expired", true, Some(1)).await;
    let (unavailable_user, unavailable) =
        create_key(&app_state, "http_unavailable", true, None).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "DELETE FROM credit_balance_projection WHERE credit_account_id = {}",
            unavailable_user.wallet.account_id
        ))
        .await
        .unwrap();

    for (secret, status, code) in [
        (
            disabled.api_key.as_str(),
            StatusCode::FORBIDDEN,
            "API_KEY_DISABLED",
        ),
        (
            expired.api_key.as_str(),
            StatusCode::FORBIDDEN,
            "API_KEY_EXPIRED",
        ),
        (
            unavailable.api_key.as_str(),
            StatusCode::SERVICE_UNAVAILABLE,
            "ACCOUNT_UNAVAILABLE",
        ),
    ] {
        let response = send_direct(
            &app_state,
            request("/account/balance", Some(&format!("Bearer {secret}"))),
        )
        .await;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(body_json(response).await["error"]["code"], code);
    }
}

#[test]
fn openapi_pins_the_independent_path_exact_number_and_public_errors() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/account-balance.openapi.yaml"
    ))
    .unwrap();
    let path = &document["paths"]["/ai/account/balance"]["get"];
    assert!(path.is_mapping());
    assert_eq!(
        path["security"][0]["DownstreamApiKey"]
            .as_sequence()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        document["components"]["schemas"]["AccountBalance"]["properties"]["balance_number"]["type"],
        "number"
    );
    for code in [
        "INVALID_API_KEY",
        "API_KEY_DISABLED",
        "API_KEY_EXPIRED",
        "ACCOUNT_UNAVAILABLE",
        "SERVICE_UNAVAILABLE",
    ] {
        assert!(
            document["components"]["schemas"]["AccountBalanceErrorCode"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|value| value == code),
            "missing {code}"
        );
    }
}
