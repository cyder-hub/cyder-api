#![cfg(unix)]

use std::{fs, net::SocketAddr, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, StatusCode, header},
    response::Response,
};
use cyder_api::{
    config::CONFIG, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver, service::app_state::AppState,
};
use cyder_database::{
    DatabaseIoConfig,
    api_key::{ApiKeyIssuance, generate_api_key_secret},
    runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
};
use cyder_domain::{enums::Action, id::IdGenerator};
use serde_json::{Value, json};
use tower::ServiceExt;

const ADMIN_PASSWORD: &str = "a sufficiently long admin password 123";

fn request(method: Method, path: &str, access: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(token) = access {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(value) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(value.to_string())
    } else {
        Body::empty()
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32100))));
    request
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value, bool) {
    let response: Response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let no_store = response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|value| value == "no-store");
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json, no_store)
}

#[tokio::test]
async fn production_user_login_routes_create_reset_and_admin_guard() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let config_dir = data.join("config");
    let db_dir = data.join("db");
    let artifacts = root.path().join("artifacts");
    for path in [&data, &config_dir, &db_dir] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = db_dir.join("user-login-http.sqlite");
    let config_path = config_dir.join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "host: 127.0.0.1\nport: 29528\njwt_secret: R102_HTTP_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",
            db_path.display(),
            artifacts.display(),
        ),
    )
    .unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).unwrap();
    // This integration target has one test and therefore owns its process env.
    unsafe {
        std::env::set_var("CYDER_DATA_DIR", &data);
        std::env::set_var("CYDER_CONFIG_PATH", &config_path);
    }
    let generator = Arc::new(IdGenerator::new(31));
    let db_url = db_path.to_string_lossy().into_owned();
    StartupDatabaseConnection::establish_with_id_generator(
        &db_url,
        Duration::from_secs(5),
        &generator,
    )
    .unwrap();
    let database = Arc::new(
        DatabaseRuntime::connect(
            &db_url,
            2,
            DatabaseIoConfig::default(),
            Arc::clone(&generator),
        )
        .await
        .unwrap(),
    );
    let app_state = Arc::new(AppState::new(Arc::clone(&database), generator).await);
    let resolver = Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity));
    let router = create_application_router(Arc::clone(&app_state), resolver)
        .with_state(Arc::clone(&app_state));
    let auth = "/api/auth";
    let admin = "/api/admin";

    let (status, bootstrapped, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/bootstrap"),
            None,
            Some(json!({"password": ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    let admin_access = bootstrapped["data"]["access_token"].as_str().unwrap();

    let (status, defaults, _) = send(
        &router,
        request(
            Method::GET,
            &format!("{admin}/user/defaults"),
            Some(admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(defaults["data"]["default_currency"], "USD");

    let (status, approval, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/reauth"),
            Some(admin_access),
            Some(json!({"scope":"user_create","method":"password","password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket = approval["data"]["approval_ticket"].as_str().unwrap();
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/"),
            Some(admin_access),
            Some(json!({"username":"http_user","nickname":"HTTP User","opening_balance_micros":0,"approval_ticket":ticket,"role":"admin"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let password_canary = "UNTRUSTED_CREATE_PASSWORD_CANARY";
    let (status, invalid, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/"),
            Some(admin_access),
            Some(json!({"username":"http_user","nickname":"HTTP User","opening_balance_micros":0,"approval_ticket":ticket,"password":password_canary})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!invalid.to_string().contains(password_canary));
    let (status, created, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/"),
            Some(admin_access),
            Some(json!({"username":"http_user","nickname":"HTTP User","opening_balance_micros":0,"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert_eq!(created["data"]["user"]["role"], "user");
    assert_eq!(created["data"]["user"]["has_password"], true);
    assert_eq!(created["data"]["user"]["credential_revision"], 1);
    assert_eq!(created["data"]["user"]["wallet"]["currency_code"], "USD");
    let user_id = created["data"]["user"]["id"].as_i64().unwrap();
    let password = created["data"]["password"].as_str().unwrap();
    let downstream_secret = generate_api_key_secret();
    let issuance = ApiKeyIssuance::new(
        database.id_generator().generate_id(),
        &downstream_secret,
        None,
    );
    UserKeyRepository::issue(
        &database,
        CreateUserKeyInput {
            user_id,
            name: "http-contract-key".into(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            acl_rules: Vec::new(),
            created_at: chrono::Utc::now().timestamp_millis(),
        },
        &issuance,
    )
    .await
    .unwrap();
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(&downstream_secret), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, fetched, _) = send(
        &router,
        request(
            Method::GET,
            &format!("{admin}/user/{user_id}"),
            Some(admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(fetched["data"].get("password").is_none());
    let (status, logged_in, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/login/password"),
            None,
            Some(json!({"username":"http_user","password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let user_access = logged_in["data"]["access_token"].as_str().unwrap();
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/ai/models", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(
        &router,
        request(
            Method::GET,
            &format!("{admin}/user/"),
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, me, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["data"]["username"], "http_user");

    let (status, approval, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/reauth"),
            Some(admin_access),
            Some(json!({"scope":"user_password_reset","method":"password","password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket = approval["data"]["approval_ticket"].as_str().unwrap();
    let (status, reset, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/{user_id}/password/reset"),
            Some(admin_access),
            Some(json!({"expected_credential_revision":1,"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert_eq!(reset["data"]["credential_revision"], 2);
    assert_ne!(reset["data"]["password"], password);
    let (status, approval, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/reauth"),
            Some(admin_access),
            Some(json!({"scope":"user_password_reset","method":"password","password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin_id = bootstrapped["data"]["subject"]["user_id"].as_i64().unwrap();
    let (status, rejected, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{admin}/user/{admin_id}/password/reset"),
            Some(admin_access),
            Some(json!({"expected_credential_revision":1,"approval_ticket":approval["data"]["approval_ticket"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(rejected.get("password").is_none());
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/login/password"),
            None,
            Some(json!({"username":"http_user","password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, new_login, _) = send(
        &router,
        request(
            Method::POST,
            &format!("{auth}/login/password"),
            None,
            Some(json!({"username":"http_user","password":reset["data"]["password"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let new_user_access = new_login["data"]["access_token"].as_str().unwrap();
    let (status, disabled, _) = send(
        &router,
        request(
            Method::PUT,
            &format!("{admin}/user/{user_id}"),
            Some(admin_access),
            Some(json!({
                "expected_revision": 0,
                "nickname": "HTTP User",
                "is_enabled": false,
                "rate_limit_rpm": null,
                "max_concurrent_requests": null
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disabled["data"]["is_enabled"], false);
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(new_user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
