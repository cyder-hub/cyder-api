use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
    response::IntoResponse,
};
use serde_json::{Value, json};
use tower::ServiceExt;

use {
    crate::config::{ClientIdentityConfig, SecretEncryptionConfig},
    crate::controller::create_manager_router,
    crate::ingress::client_identity::{
        ClientIdentity, ClientIdentityResolver, ClientIdentitySource,
    },
    crate::service::{
        admin::AdminServices,
        admin::auth::{ManagerAuthService, totp::generate_manager_totp_code},
        app_state::AppState,
        secret_encryption::{SecretEncryptionService, SensitiveSecret},
    },
    crate::utils::auth::{
        AccessGuardError, decode_access_token, generate_token_jti, get_current_timestamp,
        issue_access_token,
    },
    cyder_database::{
        TestDatabase,
        manager_auth::{
            ManagerAuthInstance, ManagerCredential, ManagerTotpRecoveryCode, NewManagerCredential,
        },
    },
    cyder_domain::auth::{MANAGER_ID, SECRET_GOVERNANCE_REAUTH_TTL_SEC},
};

use super::{
    AUTH_BODY_LIMIT_BYTES, AccessHttpError, BootstrapHttpError, LoginHttpError, LogoutHttpError,
    MANAGER_TOTP_CODE_HEADER, ManagerTotpHttpError, RotatePasswordHttpError, create_auth_router,
    deleted_mediator_cookie_value_for, mediator_cookie_policy_for, mediator_cookie_value_for,
};

const INITIAL_PASSWORD: &str = "correct horse battery staple";
const ROTATED_PASSWORD: &str = "correct horse battery staple rotated";
const TEST_SECRET_ENCRYPTION_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

struct EnrolledHttpManager {
    access_token: String,
    cookie: String,
    manual_secret: String,
    recovery_codes: Vec<String>,
}

use crate::service::app_state::create_test_app_state_for_historical_manager_auth as create_test_app_state;

async fn send(app_state: &Arc<AppState>, request: Request<Body>) -> axum::response::Response {
    send_from(
        app_state,
        request,
        SocketAddr::from(([127, 0, 0, 1], 31_000)),
    )
    .await
}

async fn send_from(
    app_state: &Arc<AppState>,
    mut request: Request<Body>,
    peer_addr: SocketAddr,
) -> axum::response::Response {
    request.extensions_mut().insert(ClientIdentity {
        client_ip: peer_addr.ip(),
        peer_addr,
        source: ClientIdentitySource::TcpPeer,
        trusted_proxy_hops: 0,
    });
    create_auth_router(Arc::clone(app_state))
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .expect("auth router should respond")
}

async fn send_manager(
    app_state: &Arc<AppState>,
    request: Request<Body>,
) -> axum::response::Response {
    send_manager_with_resolver(
        app_state,
        request,
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        SocketAddr::from(([127, 0, 0, 1], 31_000)),
    )
    .await
}

async fn send_manager_with_resolver(
    app_state: &Arc<AppState>,
    mut request: Request<Body>,
    resolver: Arc<ClientIdentityResolver>,
    peer_addr: SocketAddr,
) -> axum::response::Response {
    request.extensions_mut().insert(ConnectInfo(peer_addr));
    create_manager_router(Arc::clone(app_state), resolver)
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .expect("manager router should respond")
}

fn json_request(method: Method, uri: &str, payload: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-manager-auth", "1")
        .body(Body::from(
            serde_json::to_vec(&payload).expect("payload should serialize"),
        ))
        .expect("request should build")
}

fn empty_request(method: Method, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-manager-auth", "1")
        .body(Body::from("{}"))
        .expect("request should build")
}

fn auth_request(method: Method, uri: &str, token: &str, payload: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-manager-auth", "1")
        .body(Body::from(
            serde_json::to_vec(&payload).expect("payload should serialize"),
        ))
        .expect("request should build")
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    serde_json::from_slice(&body).expect("response should be json")
}

fn assert_no_store(response: &axum::response::Response) {
    assert_eq!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
}

fn access_token(body: &Value) -> String {
    assert!(
        body["data"].get("refresh_token").is_none(),
        "browser JSON must never contain a refresh token"
    );
    body["data"]["access_token"]
        .as_str()
        .expect("access token should exist")
        .to_string()
}

fn mediator_cookie(response: &axum::response::Response) -> String {
    response
        .headers()
        .get(header::SET_COOKIE)
        .expect("mediator Set-Cookie should exist")
        .to_str()
        .expect("Set-Cookie should be text")
        .split(';')
        .next()
        .expect("cookie pair should exist")
        .to_string()
}

fn cookie_request(
    method: Method,
    uri: &str,
    cookie: &str,
    access_token: Option<&str>,
    payload: Value,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-manager-auth", "1")
        .header(header::COOKIE, cookie);
    if let Some(access_token) = access_token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {access_token}"));
    }
    builder
        .body(Body::from(
            serde_json::to_vec(&payload).expect("payload should serialize"),
        ))
        .expect("cookie request should build")
}

fn with_totp_header(mut request: Request<Body>, code: &str) -> Request<Body> {
    request.headers_mut().insert(
        MANAGER_TOTP_CODE_HEADER,
        code.parse().expect("test TOTP header should be valid"),
    );
    request
}

fn manager_command_request(
    method: Method,
    uri: &str,
    access_token: &str,
    payload: Option<Value>,
    totp_code: Option<&str>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {access_token}"));
    let body = if let Some(payload) = payload {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&payload).expect("payload should serialize"))
    } else {
        Body::empty()
    };
    if let Some(totp_code) = totp_code {
        builder = builder.header(MANAGER_TOTP_CODE_HEADER, totp_code);
    }
    builder
        .body(body)
        .expect("manager command request should build")
}

fn totp_code_at(manual_secret: &str, timestamp: i64) -> String {
    generate_manager_totp_code(&SensitiveSecret::new(manual_secret.to_string()), timestamp)
        .expect("test TOTP code should generate")
        .to_string()
}

async fn create_totp_test_app_state(
    test_db_context: TestDatabase,
) -> (Arc<AppState>, Arc<AtomicI64>) {
    let mut app_state = AppState::new_for_test(
        TestDatabase::new_sqlite_default("historical-totp-current-services.sqlite").await,
    )
    .await;
    let now = Arc::new(AtomicI64::new(get_current_timestamp()));
    let config: SecretEncryptionConfig = serde_yaml::from_str(&format!(
        "downstream_mode: recoverable\nencryption_key: '{TEST_SECRET_ENCRYPTION_KEY}'\n"
    ))
    .expect("test secret encryption config should parse");
    let secret_encryption = Arc::new(SecretEncryptionService::from_config(&config));
    *app_state.admin_mut_for_test() = Arc::new(
        AdminServices::new(
            Arc::clone(&app_state.catalog()),
            Arc::clone(&secret_encryption),
            Arc::clone(&app_state.fx_rate()),
            app_state.cost_analysis_timezone(),
        )
        .await,
    );
    let service_now = Arc::clone(&now);
    Arc::get_mut(app_state.admin_mut_for_test())
        .expect("fresh test AdminServices should be uniquely owned")
        .auth = Arc::new(
        ManagerAuthService::new_for_test_with_secret_encryption(
            test_db_context.runtime(),
            Arc::new(move || service_now.load(Ordering::SeqCst)),
            Arc::clone(&secret_encryption),
        )
        .await,
    );
    *app_state.secret_encryption_mut_for_test() = secret_encryption;
    let app_state = Arc::new(app_state);
    app_state.catalog().clear_cache().await;
    app_state.catalog().reload().await;
    (app_state, now)
}

async fn restart_with_corrupt_totp(
    app_state: &Arc<AppState>,
    now: &Arc<AtomicI64>,
) -> Arc<AppState> {
    ManagerCredential::corrupt_totp_ciphertext_for_test(app_state.admin().auth.database())
        .await
        .expect("TOTP corruption should succeed");

    let mut restarted = (**app_state).clone();
    let mut admin = AdminServices::new(
        Arc::clone(&restarted.catalog()),
        Arc::clone(&restarted.secret_encryption()),
        Arc::clone(&restarted.fx_rate()),
        restarted.cost_analysis_timezone(),
    )
    .await;
    let service_now = Arc::clone(now);
    admin.auth = Arc::new(
        ManagerAuthService::new_for_test_with_secret_encryption(
            app_state.admin().auth.database_runtime_for_test(),
            Arc::new(move || service_now.load(Ordering::SeqCst)),
            Arc::clone(&restarted.secret_encryption()),
        )
        .await,
    );
    *restarted.admin_mut_for_test() = Arc::new(admin);
    Arc::new(restarted)
}

async fn enroll_totp_over_http(
    app_state: &Arc<AppState>,
    confirmation_timestamp: i64,
) -> EnrolledHttpManager {
    let bootstrap = send(
        app_state,
        json_request(
            Method::POST,
            "/auth/bootstrap",
            json!({ "password": INITIAL_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(bootstrap.status(), StatusCode::OK);
    let bootstrap_cookie = mediator_cookie(&bootstrap);
    let bootstrap_body = response_json(bootstrap).await;
    assert_eq!(bootstrap_body["data"]["totp_state"], "disabled");
    let bootstrap_access = access_token(&bootstrap_body);

    let start = send(
        app_state,
        cookie_request(
            Method::POST,
            "/auth/totp/enroll/start",
            &bootstrap_cookie,
            Some(&bootstrap_access),
            json!({ "current_password": INITIAL_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(start.status(), StatusCode::OK);
    assert!(
        start.headers().get(header::SET_COOKIE).is_none(),
        "enrollment start must not mutate the browser session"
    );
    let start = response_json(start).await;
    let setup_challenge = start["data"]["setup_challenge"]
        .as_str()
        .expect("setup challenge should exist");
    let manual_secret = start["data"]["manual_secret"]
        .as_str()
        .expect("manual secret should exist")
        .to_string();
    assert!(
        start["data"]["otpauth_uri"]
            .as_str()
            .is_some_and(|uri| uri.contains(&manual_secret))
    );
    assert_eq!(start["data"]["expires_in"], 600);

    let confirm = send(
        app_state,
        cookie_request(
            Method::POST,
            "/auth/totp/enroll/confirm",
            &bootstrap_cookie,
            Some(&bootstrap_access),
            json!({
                "setup_challenge": setup_challenge,
                "totp_code": totp_code_at(&manual_secret, confirmation_timestamp),
            }),
        ),
    )
    .await;
    assert_eq!(confirm.status(), StatusCode::OK);
    let cookie = mediator_cookie(&confirm);
    let body = response_json(confirm).await;
    assert_eq!(body["data"]["totp_state"], "enabled");
    let recovery_codes = body["data"]["recovery_codes"]
        .as_array()
        .expect("enrollment should return recovery codes")
        .iter()
        .map(|value| {
            value
                .as_str()
                .expect("recovery code should be text")
                .to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(recovery_codes.len(), 10);
    EnrolledHttpManager {
        access_token: access_token(&body),
        cookie,
        manual_secret,
        recovery_codes,
    }
}

async fn assert_error(response: axum::response::Response, status: StatusCode, code: u64) {
    assert_eq!(response.status(), status);
    let body = response_json(response).await;
    assert_eq!(body["code"].as_u64(), Some(code));
}

mod bootstrap_access;
mod boundary;
mod contract;
mod governance;
mod totp;
#[path = "../../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_transition;
