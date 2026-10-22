#![cfg(unix)]

use std::{fs, net::SocketAddr, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, SaltString},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use cyder_api::{
    config::CONFIG, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver, service::app_state::AppState,
};
use cyder_database::{
    DatabaseIoConfig,
    runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    id::IdGenerator,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "database_refactor_phase2_http/artifact.rs"]
mod artifact;
#[path = "database_refactor_phase2_http/contracts.rs"]
mod contracts;
#[path = "pre1_user_console_http/credit.rs"]
mod credit;
#[path = "database_refactor_phase2_http/fx.rs"]
mod fx;
#[path = "database_refactor_phase2_http/records.rs"]
mod records;
#[path = "database_refactor_phase2_http/statistics.rs"]
mod statistics;
#[path = "database_refactor_phase2_http/upgrade.rs"]
mod upgrade;

const JWT_ROOT: &str = "R102_HTTP_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ADMIN_PASSWORD: &str = "a sufficiently long admin password 123";
const USER_PASSWORD: &str = "a sufficiently long user password 456";
// Both bounded statistics periods and detailed quantities can exceed 1 MiB.
const RESPONSE_LIMIT_BYTES: usize = 16 * 1024 * 1024;

fn request(method: Method, path: &str, access: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(access) = access {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
    }
    let body = match body {
        Some(body) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32_100))));
    request
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value, bool) {
    let path = request.uri().path().to_owned();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let no_store = response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|value| value == "no-store");
    let gzip = response
        .headers()
        .get(header::CONTENT_ENCODING)
        .is_some_and(|value| value == "gzip");
    let bytes = to_bytes(response.into_body(), RESPONSE_LIMIT_BYTES)
        .await
        .unwrap();
    let bytes = if gzip {
        use std::io::Read;
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_ref())
            .take((RESPONSE_LIMIT_BYTES + 1) as u64)
            .read_to_end(&mut decoded)
            .unwrap();
        assert!(decoded.len() <= RESPONSE_LIMIT_BYTES);
        decoded
    } else {
        bytes.to_vec()
    };
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status == StatusCode::OK {
        contracts::verify(&path, &body);
    }
    (status, body, no_store)
}

fn verifier(password: &str) -> String {
    let params = Params::new(65_536, 3, 4, Some(32)).unwrap();
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let salt = SaltString::encode_b64(b"selfconsole-salt").unwrap();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn native_users_and_personal_credit_http_are_exact_owned_and_read_only() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let config_dir = data.join("config");
    let db_dir = data.join("db");
    let artifacts = root.path().join("artifacts");
    for path in [&data, &config_dir, &db_dir] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = db_dir.join("user-console-http.sqlite");
    let config_path = config_dir.join("config.yaml");
    fs::write(&config_path, format!(
        "host: 127.0.0.1\nport: 29528\njwt_secret: {JWT_ROOT}\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",
        db_path.display(), artifacts.display(),
    )).unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).unwrap();
    unsafe {
        std::env::set_var("CYDER_DATA_DIR", &data);
        std::env::set_var("CYDER_CONFIG_PATH", &config_path);
    }
    let generator = Arc::new(IdGenerator::new(31));
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(Arc::clone(&generator))
            .is_ok(),
        "formal HTTP fixture owns its process ID generator"
    );
    let db_url = db_path.to_string_lossy().into_owned();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &db_url,
            Duration::from_secs(5),
            &generator,
        )
        .unwrap(),
    );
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
    let control = cyder_database::fx_rate::v2::FxRateRepositoryV2::control(&database)
        .await
        .unwrap();
    cyder_database::fx_rate::v2::FxRateRepositoryV2::toggle(
        &database,
        control.pair(),
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let state = Arc::new(AppState::new(Arc::clone(&database), generator).await);
    let router = create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));

    let (status, admin, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin}");
    let admin_access = admin["data"]["access_token"].as_str().unwrap().to_owned();
    let mut accounts = Vec::new();
    for (name, role) in [
        ("manager", cyder_domain::user::UserRole::Manager),
        ("ordinary", cyder_domain::user::UserRole::User),
        ("other_manager", cyder_domain::user::UserRole::Manager),
    ] {
        let now = chrono::Utc::now().timestamp_millis();
        let user = UserAuthRepository::create_user(
            &database,
            CreateAuthenticatedUserInput {
                username: name.into(),
                nickname: name.into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(100).unwrap(),
                password_verifier: verifier(USER_PASSWORD),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: now,
            },
        )
        .await
        .unwrap();
        if role == cyder_domain::user::UserRole::Manager {
            UserAuthRepository::change_user_role(
                &database,
                cyder_database::user_auth::UserSecurityMutationInput {
                    user_id: user.user_id,
                    expected: cyder_domain::user::ExpectedUserRevisions {
                        revision: 0,
                        credential_revision: 1,
                    },
                    new_epoch: uuid::Uuid::new_v4().to_string(),
                    now_ms: now,
                },
                role,
            )
            .await
            .unwrap();
        }
        let (status, login, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":USER_PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        assert_eq!(login["data"]["subject"]["role"], role.as_str());
        accounts.push((
            user.user_id,
            login["data"]["access_token"].as_str().unwrap().to_owned(),
        ));
    }
    let (manager_id, manager) = &accounts[0];
    let (user_id, user) = &accounts[1];
    credit::verify(&router, &database, &admin_access, manager, user, *user_id).await;
    let (status, details, no_store) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/admin/user/{user_id}"),
            Some(&admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{details}");
    assert!(no_store);
    let wallet = &details["data"]["wallet"];
    assert_eq!(wallet["user_id"], *user_id);
    assert!(wallet["available_amount_picos"].is_string());
    assert!(wallet["consumed_amount_picos"].is_string());
    assert_eq!(wallet.as_object().unwrap().len(), 7);
    assert!(details["data"]["has_password"].as_bool().unwrap());
    for actor in [manager.as_str(), user.as_str()] {
        assert_eq!(
            send(
                &router,
                request(
                    Method::GET,
                    &format!("/api/admin/user/{user_id}"),
                    Some(actor),
                    None
                )
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let (status, users, _) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/user?name=ordinary&limit=10&offset=0",
            Some(&admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{users}");
    assert_eq!(users["data"]["total"], 1);
    assert_eq!(users["data"]["items"][0]["id"], *user_id);
    let operation = uuid::Uuid::new_v4().to_string();
    let adjustment = json!({"operation_id":operation,"operation":"ADD","amount_micros":1,"reason":"isolated User HTTP amount contract"});
    let path = format!("/api/admin/user/{user_id}/wallet/adjustments");
    let (status, first, _) = send(
        &router,
        request(
            Method::POST,
            &path,
            Some(&admin_access),
            Some(adjustment.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"]["applied_delta_picos"], "1000000");
    let (status, retry, _) = send(
        &router,
        request(
            Method::POST,
            &path,
            Some(&admin_access),
            Some(adjustment.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{retry}");
    assert_eq!(retry["data"]["created"], false);
    assert_eq!(
        retry["data"]["resulting_available_amount_picos"],
        first["data"]["resulting_available_amount_picos"]
    );
    assert!(first["data"].get("applied_delta_micros").is_none());
    let invalid = json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":9_223_372_036_855_i64,"reason":"invalid safe micros"});
    assert_eq!(
        send(
            &router,
            request(Method::POST, &path, Some(&admin_access), Some(invalid))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &router,
            request(Method::POST, &path, Some(manager), Some(adjustment))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let key_id = database.id_generator().generate_id();
    let secret = format!("cyder-phase2-credit-{key_id}");
    cyder_database::user::UserKeyRepository::issue(
        &database,
        cyder_database::user::CreateUserKeyInput {
            user_id: *user_id,
            name: "own balance".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: chrono::Utc::now().timestamp_millis(),
        },
        &cyder_database::api_key::ApiKeyIssuance::new(key_id, &secret, None),
    )
    .await
    .unwrap();
    let (status, balance, no_store) = send(
        &router,
        request(Method::GET, "/ai/account/balance", Some(&secret), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{balance}");
    assert!(no_store);
    assert_eq!(balance.as_object().unwrap().len(), 2);
    assert_eq!(
        balance["balance_picos"],
        first["data"]["resulting_available_amount_picos"]
    );
    assert_eq!(balance["currency"], "USD");
    let manager =
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&database, *manager_id)
            .await
            .unwrap();
    assert_eq!(manager.amounts().available(), 100_000_000);
    fx::verify(&router, &database, &admin_access, *user_id, &state, &db_url).await;
    records::verify_admin(
        &router,
        &database,
        &admin_access,
        &accounts[0].1,
        user,
        *user_id,
        &db_url,
    )
    .await;
    statistics::verify(&router, &admin_access, &accounts[0].1, user, *user_id).await;
    state.shutdown_persistence().await;
    assert!(database.close_and_drain().await.completed);
    upgrade::verify(Arc::clone(database.id_generator())).await;
}
