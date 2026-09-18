use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    task::Poll,
};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use cyder_database::TestDatabase;
use cyder_domain::auth::SECRET_GOVERNANCE_REAUTH_TTL_SEC;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    config::ClientIdentityConfig,
    controller::{create_application_router, create_manager_router},
    ingress::client_identity::ClientIdentityResolver,
    service::{
        admin::auth::ManagerAuthService,
        app_state::{
            AppState, create_test_app_state, create_test_app_state_with_secret_encryption_key,
        },
        secret_encryption::{SecretDomain, SensitiveSecret},
    },
    utils::auth::get_current_timestamp,
};

const PATHS: [(&str, &str); 5] = [
    ("GET", "/status"),
    ("POST", "/inspect"),
    ("POST", "/export"),
    ("POST", "/import/preview"),
    ("POST", "/import/apply"),
];

fn unread_body() -> Body {
    Body::from_stream(futures::stream::poll_fn(
        |_| -> Poll<Option<Result<Bytes, std::io::Error>>> {
            panic!("unavailable Portable routes must not poll a request body")
        },
    ))
}

fn request(method: &str, path: &str, token: Option<&str>, body: Body) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let mut request = builder
        .header(
            header::CONTENT_TYPE,
            "multipart/form-data; boundary=invalid",
        )
        .body(body)
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_200))));
    request
}

async fn send(app_state: &Arc<AppState>, request: Request<Body>) -> axum::response::Response {
    create_manager_router(
        Arc::clone(app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(app_state))
    .oneshot(request)
    .await
    .expect("Manager router should respond")
}

async fn response_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(
        &to_bytes(response.into_body(), 16 * 1024)
            .await
            .expect("bounded response should read"),
    )
    .expect("Manager response should be JSON")
}

async fn assert_unavailable(response: axum::response::Response) {
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(response.headers().get(header::RETRY_AFTER).is_none());
    assert!(
        response
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .is_some()
    );
    assert_eq!(
        response_json(response).await,
        json!({
            "code": 1563,
            "symbol": "PORTABLE_CONFIG_UNAVAILABLE",
            "msg": "Portable Config is unavailable during channel development; it will be rebuilt in R10.10.",
        }),
    );
}

fn business_counts(database: &TestDatabase) -> Vec<i64> {
    database.fixture_row_counts(&[
        "provider",
        "model",
        "api_key",
        "credit_account",
        "rate_card",
        "request_record",
        "usage_fact",
        "cost_fact",
        "manager_credential",
        "manager_auth_instance",
    ])
}

#[tokio::test]
async fn r101_all_portable_paths_reject_before_body_decryption_or_business_writes() {
    let database = TestDatabase::new_sqlite_default("r101-portable-unavailable.sqlite").await;
    let app_state = create_test_app_state_with_secret_encryption_key(
        database.clone(),
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
    )
    .await;
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable unavailable boundary password")
        .await
        .unwrap();
    let before = business_counts(&database);
    app_state.secret_encryption().reset_decrypt_call_count();

    for (method, path) in PATHS {
        assert_unavailable(
            send(
                &app_state,
                request(
                    method,
                    &format!("/manager/api/portable-config{path}"),
                    Some(&tokens.access_token),
                    unread_body(),
                ),
            )
            .await,
        )
        .await;
    }
    for body in [
        r#"{"passphrase":"wrong password"}"#,
        "{ malformed JSON",
        "CYDERPC1 malicious package and passphrase",
    ] {
        let mut input = request(
            "POST",
            "/manager/api/portable-config/export",
            Some(&tokens.access_token),
            Body::from(body),
        );
        input
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        assert_unavailable(send(&app_state, input).await).await;
    }
    for path in ["/ready", "/health"] {
        let response = create_application_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            "/",
        )
        .with_state(Arc::clone(&app_state))
        .oneshot(request("GET", path, None, Body::empty()))
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    app_state.flush_request_records().await;
    assert_eq!(business_counts(&database), before);
    assert_eq!(app_state.secret_encryption().decrypt_call_count(), 0);

    // The ordinary Secret domain remains usable; only Portable's crypto is gone.
    let secret = SensitiveSecret::new("test-only-shared-secret".to_string());
    let encrypted = app_state
        .secret_encryption()
        .encrypt_current(SecretDomain::DownstreamApiKey(42), &secret)
        .unwrap();
    let revealed = app_state
        .secret_encryption()
        .decrypt_current(SecretDomain::DownstreamApiKey(42), &encrypted)
        .unwrap();
    assert_eq!(revealed.expose(), secret.expose());
    assert!(
        app_state
            .secret_encryption()
            .decrypt_current(SecretDomain::ProviderApiKey(42), &encrypted)
            .is_err()
    );
}

#[tokio::test]
async fn r101_portable_unavailability_does_not_bypass_manager_authentication() {
    let database = TestDatabase::new_sqlite_default("r101-portable-auth.sqlite").await;
    let app_state = create_test_app_state(database).await;
    app_state
        .admin()
        .auth
        .bootstrap("portable access guard boundary password")
        .await
        .unwrap();

    for token in [None, Some("invalid-access-token")] {
        for (method, path) in PATHS {
            let response = send(
                &app_state,
                request(
                    method,
                    &format!("/manager/api/portable-config{path}"),
                    token,
                    unread_body(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_ne!(
                response_json(response).await["symbol"],
                "PORTABLE_CONFIG_UNAVAILABLE",
            );
        }
    }
}

#[tokio::test]
async fn r101_disabled_portable_never_requests_password_reauthentication() {
    let database = TestDatabase::new_sqlite_default("r101-portable-reauth.sqlite").await;
    let mut state = AppState::new_for_test(database).await;
    let now = Arc::new(AtomicI64::new(get_current_timestamp()));
    let clock = Arc::clone(&now);
    Arc::get_mut(state.admin_mut_for_test()).unwrap().auth = Arc::new(
        ManagerAuthService::new_for_test_with_secret_encryption(
            Arc::clone(state.database()),
            Arc::new(move || clock.load(Ordering::SeqCst)),
            Arc::clone(state.secret_encryption()),
        )
        .await,
    );
    let app_state = Arc::new(state);
    let tokens = app_state
        .admin()
        .auth
        .bootstrap("portable no password parsing boundary")
        .await
        .unwrap();
    now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
    for (method, path) in PATHS {
        assert_unavailable(
            send(
                &app_state,
                request(
                    method,
                    &format!("/manager/api/portable-config{path}"),
                    Some(&tokens.access_token),
                    unread_body(),
                ),
            )
            .await,
        )
        .await;
    }
}

#[tokio::test]
async fn r101_portable_unavailability_is_uniform_below_configured_base_paths() {
    for base_path in ["/ai", "/custom", "/"] {
        let database = TestDatabase::new_sqlite_default("r101-portable-base-path.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let tokens = app_state
            .admin()
            .auth
            .bootstrap("portable application base path password")
            .await
            .unwrap();
        let prefix = base_path.trim_end_matches('/');
        for (method, path) in PATHS {
            let response = create_application_router(
                Arc::clone(&app_state),
                Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
                base_path,
            )
            .with_state(Arc::clone(&app_state))
            .oneshot(request(
                method,
                &format!("{prefix}/manager/api/portable-config{path}"),
                Some(&tokens.access_token),
                unread_body(),
            ))
            .await
            .unwrap();
            assert_unavailable(response).await;
        }
    }
}

#[test]
fn r101_portable_openapi_describes_only_auth_and_unavailability_not_package_dtos() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-portable-config.openapi.yaml"
    ))
    .unwrap();
    assert_eq!(document["openapi"], "3.1.0");
    for (method, path) in PATHS {
        let path = format!("/ai/manager/api/portable-config{path}");
        let operation = &document["paths"][path][method.to_ascii_lowercase()];
        assert!(operation.is_mapping());
        assert!(operation["responses"]["503"].is_mapping());
        assert!(operation["responses"]["401"].is_mapping());
        assert!(operation.get("requestBody").is_none());
        assert_eq!(
            operation["security"][0]["ManagerBearer"]
                .as_sequence()
                .unwrap()
                .len(),
            0,
        );
    }
    let schemas = document["components"]["schemas"].as_mapping().unwrap();
    assert_eq!(schemas.len(), 1);
    assert_eq!(
        document["components"]["schemas"]["PortableConfigUnavailable"]["properties"]["symbol"]["const"],
        "PORTABLE_CONFIG_UNAVAILABLE",
    );
}
