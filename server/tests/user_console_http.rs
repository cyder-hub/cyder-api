#![cfg(unix)]

#[path = "user_console_http/history.rs"]
mod native_history;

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
    api_key::ApiKeyIssuance,
    runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    user_group::UserGroupRepository,
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    id::IdGenerator,
};
use diesel::{Connection, connection::SimpleConnection};
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "user_console_http/model_discovery.rs"]
mod model_discovery;
#[path = "user_console_http/price_simulation.rs"]
mod price_simulation;
#[path = "user_console_http/wallet_pricing.rs"]
mod wallet_pricing;

const ADMIN_PASSWORD: &str = "a sufficiently long admin password 123";
const USER_PASSWORD: &str = "a sufficiently long user password 456";
// A full day of five-minute home statistics buckets can exceed 64 KiB.
const RESPONSE_LIMIT_BYTES: usize = 1024 * 1024;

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
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let no_store = response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|value| value == "no-store");
    let bytes = to_bytes(response.into_body(), RESPONSE_LIMIT_BYTES)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        no_store,
    )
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
async fn self_account_routes_bind_to_live_session_and_reject_owner_input() {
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
        "host: 127.0.0.1\nport: 29528\njwt_secret: R102_HTTP_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",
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
    let mut seed = diesel::SqliteConnection::establish(&db_url).unwrap();
    let channel_config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap()
    .replace('\'', "''");
    seed.batch_execute(&format!("BEGIN;
        INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at)
        VALUES(1,2,'self-provider','Self Provider',0,1,1);
        INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
        VALUES(2,1,TRUE,'QUEUE',1,'OPENAI',{},'{}');
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
        VALUES(10,1,11,'self-chat',0,1,1);
        INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
        INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
        VALUES(11,10,1,'self-chat','SECRET_UPSTREAM_SELF_CHAT',TRUE,TRUE,1);
        INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
        VALUES(30,10,'CONVERSATION',31,0,1,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at)
        VALUES(31,30,10,'COST_ONLY',NULL,1);
        COMMIT;", cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION, channel_config)).unwrap();
    drop(seed);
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
    let admin_access = admin["data"]["access_token"].as_str().unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let user = UserAuthRepository::create_user(
        database.as_ref(),
        CreateAuthenticatedUserInput {
            username: "console_user".into(),
            nickname: "Console User".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: verifier(USER_PASSWORD),
            credential_epoch: "018fa7d8-6a00-7c9a-8f7e-111111111111".into(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    let downstream_secret = "cyder-console-downstream-secret";
    let id = database.id_generator().generate_id();
    let downstream_key = UserKeyRepository::issue(
        database.as_ref(),
        CreateUserKeyInput {
            user_id: user.user_id,
            name: "downstream".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(id, downstream_secret, None),
    )
    .await
    .unwrap();

    let (status, _, no_store) = send(&router, request(Method::GET, "/api/me", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(no_store);
    assert_eq!(
        send(
            &router,
            request(Method::GET, "/api/me", Some(downstream_secret), None)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED,
    );
    let (status, logged_in, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"console_user","password":USER_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{logged_in}");
    let user_access = logged_in["data"]["access_token"].as_str().unwrap();
    price_simulation::verify(&router, admin_access, user_access).await;
    model_discovery::verify(&router, admin_access, user_access).await;
    let (status, own, no_store) = send(
        &router,
        request(Method::GET, "/api/me", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert!(no_store);
    assert_eq!(own["data"]["user_id"], user.user_id);
    assert_eq!(own["data"]["role"], "user");
    let (status, models, no_store) = send(
        &router,
        request(Method::GET, "/api/me/models", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert!(no_store);
    assert_eq!(models["data"]["total"], 0);
    assert_eq!(models["data"]["providers"], json!([]));
    let (status, overview, no_store) = send(
        &router,
        request(Method::GET, "/api/me/overview", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    assert!(no_store);
    assert_eq!(overview["data"]["balance_picos"], "0");
    assert_eq!(overview["data"]["currency"], "USD");
    assert_eq!(overview["data"]["key_count"], 1);
    assert_eq!(overview["data"]["key_status"]["active"], 1);
    assert_eq!(overview["data"]["key_status"]["expiring"], 0);
    assert_eq!(
        overview["data"]["key_status"]["next_expires_at"],
        Value::Null
    );
    assert_eq!(overview["data"]["credit_plan"], Value::Null);
    assert_eq!(overview["data"]["max_keys_per_user"], 5);
    assert_eq!(overview["data"]["visible_model_count"], 0);
    assert_eq!(overview["data"]["browser_origin"], Value::Null);
    assert!(!overview.to_string().contains("secret_encryption"));
    let (status, changes, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/credit-account/changes",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changes}");
    assert!(no_store);
    assert_eq!(changes["data"]["items"], json!([]));
    assert_eq!(changes["data"]["next_cursor"], Value::Null);
    assert_eq!(changes["data"]["limit"], 50);
    for query in [
        "user_id=1",
        "limit=0",
        "limit=101",
        "cursor=v1:100:1:2",
        "cursor=c1:100:1:2",
        "cursor=f1:100:101:2",
    ] {
        let path = format!("/api/me/credit-account/changes?{query}");
        let (status, body, no_store) = send(
            &router,
            request(Method::GET, &path, Some(user_access), None),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert!(no_store);
    }
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                "/api/me/credit-account/changes",
                Some(user_access),
                Some(json!({}))
            )
        )
        .await
        .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    for path in [
        "/api/me/overview",
        "/api/me/statistics/home",
        "/api/me/credit-account/changes",
    ] {
        assert_eq!(
            send(&router, request(Method::GET, path, None, None))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    for path in [
        "/api/me/overview?user_id=1",
        "/api/me/statistics/home?user_id=1",
    ] {
        assert_eq!(
            send(&router, request(Method::GET, path, Some(user_access), None))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        send(&router, request(Method::GET, "/api/me/models", None, None))
            .await
            .0,
        StatusCode::UNAUTHORIZED,
    );
    for path in [
        "/api/me/models?user_id=1",
        "/api/me/models?provider_ids=-1",
        "/api/me/models?billing=INVALID",
        "/api/me/models?limit=101",
        "/api/me/models/99/prices?user_id=1",
    ] {
        let (status, _, no_store) =
            send(&router, request(Method::GET, path, Some(user_access), None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert!(no_store);
    }
    let (status, missing_price, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/models/99/prices",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing_price}");
    assert!(no_store);
    let (status, _, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me?user_id=999999",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(no_store);
    for field in ["wallet", "api_key", "credential_epoch", "session_id"] {
        assert!(own["data"].get(field).is_none());
    }
    let (status, admin_own, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(admin_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin_own}");
    assert_ne!(admin_own["data"]["user_id"], own["data"]["user_id"]);
    assert_eq!(admin_own["data"]["role"], "admin");
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/admin/user-key-policy",
                Some(user_access),
                None
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN,
    );
    let (status, _, no_store) = send(
        &router,
        request(
            Method::POST,
            "/api/me/password",
            Some(user_access),
            Some(json!({
                "current_password":USER_PASSWORD,
                "new_password":"another sufficiently long password 789",
                "user_id":admin_own["data"]["user_id"],
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(no_store);
    assert_eq!(
        send(
            &router,
            request(Method::GET, "/api/me", Some(user_access), None)
        )
        .await
        .0,
        StatusCode::OK,
    );

    let (status, initial_keys, no_store) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{initial_keys}");
    assert!(no_store);
    assert_eq!(initial_keys["data"]["total"], 1);
    assert_eq!(initial_keys["data"]["max_keys_per_user"], 5);
    assert_eq!(initial_keys["data"]["can_create"], true);
    assert_eq!(initial_keys["data"]["items"][0]["status"], "ACTIVE");
    assert_eq!(initial_keys["data"]["items"][0]["created_at"], now);
    assert_eq!(
        send(&router, request(Method::GET, "/api/me/keys", None, None),)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert!(initial_keys.to_string().contains("downstream"));
    assert!(!initial_keys.to_string().contains(downstream_secret));
    assert!(initial_keys["data"]["items"][0].get("user_id").is_none());
    let (status, admin_keys, _) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(admin_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin_keys}");
    assert_eq!(admin_keys["data"]["total"], 0);
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/me/keys?user_id=1",
                Some(user_access),
                None
            ),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for forbidden in [
        json!({"name":"bad","user_id":admin_own["data"]["user_id"]}),
        json!({"name":"bad","owner":admin_own["data"]["user_id"]}),
        json!({"name":"bad","role":"admin"}),
        json!({"name":"bad","api_key":"custom-secret"}),
        json!({"name":"bad","is_enabled":false}),
        json!({"name":"bad","acl_rules":[]}),
        json!({"name":"bad","expires_at":now-1}),
    ] {
        let (status, rejected, no_store) = send(
            &router,
            request(
                Method::POST,
                "/api/me/keys",
                Some(user_access),
                Some(forbidden),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");
        assert!(no_store);
        assert!(rejected.get("api_key").is_none());
    }
    let (status, issued, no_store) = send(
        &router,
        request(
            Method::POST,
            "/api/me/keys",
            Some(user_access),
            Some(json!({"name":"self-created","description":"self managed"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    assert!(no_store);
    let self_key_id = issued["data"]["key"]["id"].as_i64().unwrap();
    let self_secret = issued["data"]["api_key"].as_str().unwrap().to_owned();
    assert!(self_secret.starts_with("cyder-"));
    assert_eq!(issued["data"]["key"]["status"], "ACTIVE");
    assert_eq!(issued["data"]["key"]["is_enabled"], true);
    assert!(issued["data"]["key"]["expires_at"].is_null());
    assert!(issued["data"]["key"].get("user_id").is_none());
    assert!(
        UserKeyRepository::get_by_hash(
            database.as_ref(),
            &cyder_domain::api_key::hash_api_key(&self_secret)
        )
        .await
        .unwrap()
        .is_some()
    );
    assert!(
        UserGroupRepository::membership(database.as_ref(), user.user_id)
            .await
            .unwrap()
            .group_ids
            .is_empty()
    );
    let (status, listed, _) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["data"]["total"], 2);
    assert!(!listed.to_string().contains(&self_secret));
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                &format!("/api/me/keys/{self_key_id}/rotate"),
                Some(user_access),
                Some(json!({"expected_revision":0,"api_key":"client-chosen"})),
            ),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, rotated, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("/api/me/keys/{self_key_id}/rotate"),
            Some(user_access),
            Some(json!({"expected_revision":0})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    assert!(no_store);
    let rotated_secret = rotated["data"]["api_key"].as_str().unwrap().to_owned();
    assert_ne!(rotated_secret, self_secret);
    assert_eq!(rotated["data"]["key"]["revision"], 1);
    assert_eq!(
        rotated["data"]["key"]["created_at"],
        issued["data"]["key"]["created_at"]
    );
    assert!(
        UserKeyRepository::get_by_hash(
            database.as_ref(),
            &cyder_domain::api_key::hash_api_key(&self_secret)
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        UserKeyRepository::get_by_hash(
            database.as_ref(),
            &cyder_domain::api_key::hash_api_key(&rotated_secret)
        )
        .await
        .unwrap()
        .is_some()
    );

    let other = UserAuthRepository::create_user(
        database.as_ref(),
        CreateAuthenticatedUserInput {
            username: "other_console_user".into(),
            nickname: "Other Console User".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: verifier(USER_PASSWORD),
            credential_epoch: "018fa7d8-6a00-7c9a-8f7e-222222222222".into(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    let other_key_id = database.id_generator().generate_id();
    let other_key = UserKeyRepository::issue(
        database.as_ref(),
        CreateUserKeyInput {
            user_id: other.user_id,
            name: "other-user-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(other_key_id, "cyder-other-user-secret", None),
    )
    .await
    .unwrap();
    for path in [
        format!("/api/me/keys/{other_key_id}/rotate"),
        format!("/api/me/keys/{other_key_id}/revoke"),
        "/api/me/keys/999999999999999/revoke".to_owned(),
    ] {
        let (status, missing, no_store) = send(
            &router,
            request(
                Method::POST,
                &path,
                Some(user_access),
                Some(json!({"expected_revision":0})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
        assert_eq!(missing["code"], 1424);
        assert!(no_store);
    }
    assert_eq!(
        UserKeyRepository::get_for_user(database.as_ref(), other.user_id, other_key_id)
            .await
            .unwrap()
            .revision,
        0
    );

    for index in 0..3 {
        let (status, created, _) = send(
            &router,
            request(
                Method::POST,
                "/api/me/keys",
                Some(user_access),
                Some(json!({"name":format!("self-extra-{index}")})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
    }
    let (status, full, _) = send(
        &router,
        request(
            Method::GET,
            "/api/me/keys?limit=2&offset=0",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert_eq!(full["data"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(full["data"]["total"], 5);
    assert_eq!(full["data"]["can_create"], false);
    assert_eq!(full["data"]["items"][0]["can_rotate"], true);
    let (status, excess, no_store) = send(
        &router,
        request(
            Method::POST,
            "/api/me/keys",
            Some(user_access),
            Some(json!({"name":"sixth"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{excess}");
    assert_eq!(excess["symbol"], "SELF_KEY_LIMIT");
    assert!(!excess.to_string().contains("cyder-"));
    assert!(no_store);
    let (status, policy, _) = send(
        &router,
        request(
            Method::PUT,
            "/api/admin/user-key-policy",
            Some(admin_access),
            Some(json!({"expected_revision":0,"max_keys_per_user":4})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{policy}");
    let (status, lowered, _) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{lowered}");
    assert_eq!(lowered["data"]["max_keys_per_user"], 4);
    assert_eq!(lowered["data"]["items"][0]["can_rotate"], false);
    let (status, blocked_rotation, _) = send(
        &router,
        request(
            Method::POST,
            &format!("/api/me/keys/{self_key_id}/rotate"),
            Some(user_access),
            Some(json!({"expected_revision":1})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked_rotation}");
    assert_eq!(blocked_rotation["symbol"], "SELF_KEY_LIMIT");
    let (status, revoked, no_store) = send(
        &router,
        request(
            Method::POST,
            &format!("/api/me/keys/{self_key_id}/revoke"),
            Some(user_access),
            Some(json!({"expected_revision":1})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert!(no_store);
    assert!(revoked["data"].is_null());
    assert!(!revoked.to_string().contains(&rotated_secret));
    let (status, after_revoke, _) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after_revoke}");
    assert_eq!(after_revoke["data"]["total"], 4);
    assert_eq!(after_revoke["data"]["can_create"], false);
    assert_eq!(after_revoke["data"]["items"][0]["can_rotate"], true);
    assert!(!after_revoke.to_string().contains(&rotated_secret));
    assert!(
        UserKeyRepository::get_by_hash(
            database.as_ref(),
            &cyder_domain::api_key::hash_api_key(&rotated_secret)
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                &format!("/api/me/keys/{self_key_id}/revoke"),
                Some(user_access),
                Some(json!({"expected_revision":1}))
            ),
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let (status, group, _) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/user-groups",
            Some(admin_access),
            Some(json!({"name":"self model readers","default_action":"ALLOW","rules":[]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{group}");
    let group_id = group["data"]["state"]["id"].as_i64().unwrap();
    let (status, membership, _) = send(
        &router,
        request(
            Method::PATCH,
            &format!("/api/admin/user/{}/groups", user.user_id),
            Some(admin_access),
            Some(json!({"add_group_ids":[group_id],"remove_group_ids":[]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{membership}");
    let (status, visible_models, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/models?provider_ids=1&limit=1",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{visible_models}");
    assert!(no_store);
    assert_eq!(visible_models["data"]["total"], 1);
    assert_eq!(visible_models["data"]["items"][0]["billing"], "FREE");
    let (paid_status, paid, _) = send(
        &router,
        request(
            Method::GET,
            "/api/me/models?billing=PAID&provider_ids=1&limit=1",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(paid_status, StatusCode::OK, "{paid}");
    assert_eq!(
        paid["data"]["total"], 0,
        "a missing card does not establish a paid valuation"
    );
    assert_eq!(
        visible_models["data"]["items"][0]["direct_name"],
        "self-provider/self-chat"
    );
    assert_eq!(
        visible_models["data"]["items"][0]["direct_names"],
        json!(["self-provider/self-chat"])
    );
    assert_eq!(
        visible_models["data"]["items"][0]["scenes"][0]["status"],
        "FREE"
    );
    assert_eq!(visible_models["data"]["providers"][0]["id"], 1);
    let (status, visible_overview, _) = send(
        &router,
        request(Method::GET, "/api/me/overview", Some(user_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{visible_overview}");
    assert_eq!(visible_overview["data"]["visible_model_count"], 1);
    assert_eq!(visible_overview["data"]["visible_provider_count"], 1);
    assert!(
        !visible_models
            .to_string()
            .contains("SECRET_UPSTREAM_SELF_CHAT")
    );
    let (status, prices, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/models/10/prices",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prices}");
    assert!(no_store);
    assert_eq!(prices["data"]["model_id"], 10);
    assert_eq!(prices["data"]["scenes"][0]["status"], "FREE");
    assert!(!prices.to_string().contains("SECRET_UPSTREAM_SELF_CHAT"));
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/me/models?only_logical=true",
                Some(user_access),
                None
            )
        )
        .await
        .1["data"]["total"],
        0,
    );
    let (status, admin_models, _) = send(
        &router,
        request(Method::GET, "/api/me/models", Some(admin_access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin_models}");
    assert_eq!(admin_models["data"]["total"], 0);
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/me/models/10/prices",
                Some(admin_access),
                None
            )
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
    );
    native_history::insert(
        database.as_ref(),
        &db_url,
        now,
        [
            (
                user.user_id,
                downstream_key.id,
                downstream_key.credential_id,
            ),
            (other.user_id, other_key.id, other_key.credential_id),
        ],
    )
    .await;
    UserKeyRepository::revoke(database.as_ref(), downstream_key.id, 0, now + 1)
        .await
        .unwrap();
    let (status, membership, _) = send(
        &router,
        request(
            Method::PATCH,
            &format!("/api/admin/user/{}/groups", user.user_id),
            Some(admin_access),
            Some(json!({"add_group_ids":[],"remove_group_ids":[group_id]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{membership}");
    assert_eq!(
        send(
            &router,
            request(Method::GET, "/api/me/models", Some(user_access), None)
        )
        .await
        .1["data"]["total"],
        0
    );
    let (status, own_records, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/request-records",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own_records}");
    assert!(no_store);
    assert_eq!(own_records["data"]["total"], 1);
    let (status, home, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/statistics/home",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert!(no_store);
    assert_eq!(home["data"]["lifetime"]["request_count"], 1);
    assert!(home["data"]["performance"]["average_ttft_ms"].is_null());
    assert!(home["data"]["performance"]["average_duration_ms"].is_null());
    assert!(home["data"]["performance"]["output_tokens_per_second"].is_null());
    assert!(home["data"].get("previous").is_some());
    assert!(home["data"].get("previous_range").is_some());
    assert_eq!(home["data"]["lifetime"]["error_count"], 1);
    assert_eq!(home["data"]["lifetime"]["wallet_currency"], "USD");
    assert_eq!(
        home["data"]["lifetime"]["wallet_debit_state"],
        "KNOWN_LOWER_BOUND"
    );
    assert_eq!(home["data"]["lifetime"]["wallet_debit_known"], "0");
    assert_eq!(home["data"]["lifetime"]["wallet_debit_unknown_count"], 0);
    // A saved zero lower bound is distinct from the still-unknown complete usage.
    assert_eq!(home["data"]["lifetime"]["input_tokens_known"], "0");
    assert_eq!(home["data"]["lifetime"]["input_tokens_unknown_samples"], 1);
    assert!(home["data"]["projection"].get("pending_count").is_none());
    assert!(!home.to_string().contains("other-private"));
    let (status, admin_home, _) = send(
        &router,
        request(
            Method::GET,
            "/api/me/statistics/home",
            Some(admin_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin_home}");
    assert_eq!(admin_home["data"]["lifetime"]["request_count"], 0);
    assert_eq!(
        own_records["data"]["items"][0]["request_id"],
        "00000000-0000-0000-0000-000000008001"
    );
    assert_eq!(own_records["data"]["items"][0]["key_name"], "downstream");
    assert_eq!(
        own_records["data"]["items"][0]["physical_model_name"],
        "historical-physical"
    );
    assert_eq!(
        own_records["data"]["items"][0]["error"]["category"],
        "UPSTREAM"
    );
    assert_eq!(
        own_records["data"]["items"][0]["error"]["actions"],
        json!(["CONTACT_ADMIN"])
    );
    assert_eq!(
        own_records["data"]["items"][0]["consumption"]["state"],
        "UNSETTLED"
    );
    assert_eq!(
        own_records["data"]["items"][0]["consumption"]["amount"],
        "0"
    );
    assert_eq!(
        own_records["data"]["items"][0]["consumption"]["settlement_status"],
        "UNSETTLED"
    );
    let (status, usage, _) = send(
        &router,
        request(
            Method::POST,
            "/api/me/statistics/usage",
            Some(user_access),
            Some(json!({"preset":"LAST_SEVEN_DAYS"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{usage}");
    assert_eq!(usage["data"]["totals"]["wallet"]["known_debit_picos"], "0");
    assert_eq!(usage["data"]["totals"]["wallet"]["unknown_requests"], "0");
    assert_eq!(usage["data"]["totals"]["wallet"]["partial_requests"], "1");
    for forbidden in [
        "SECRET_",
        "other-private",
        "upstream_model_name",
        "diagnostics",
        "user_id",
        "cost_attribution",
    ] {
        assert!(
            !own_records.to_string().contains(forbidden),
            "leaked {forbidden}"
        );
    }
    let (status, options, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/request-records/filters",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert!(no_store);
    assert_eq!(options["data"]["total"], 1);
    assert_eq!(options["data"]["items"][0]["name"], "historical-physical");
    let (status, detail, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/request-records/00000000-0000-0000-0000-000000008001",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(no_store);
    assert_eq!(detail["data"]["summary"]["key_name"], "downstream");
    assert_eq!(detail["data"]["record_format_version"], 23);
    assert_eq!(detail["data"]["billing"]["pricing"]["status"], "UNRATED");
    assert_eq!(
        detail["data"]["billing"]["usage"].as_array().unwrap().len(),
        2
    );
    assert!(
        detail["data"]["billing"]["usage"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("quantity").is_none() && row.get("unknown_reason").is_some())
    );
    assert!(!detail.to_string().contains("SECRET_"));
    let (status, missing, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/request-records/00000000-0000-0000-0000-000000008002",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    assert!(no_store);
    let (status, absent, no_store) = send(
        &router,
        request(
            Method::GET,
            "/api/me/request-records/00000000-0000-0000-0000-000000009999",
            Some(user_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{absent}");
    assert_eq!(absent, missing);
    assert!(no_store);
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/me/request-records",
                Some(admin_access),
                None
            )
        )
        .await
        .1["data"]["total"],
        0
    );
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/me/request-records?status=SUCCESS",
                Some(user_access),
                None
            )
        )
        .await
        .1["data"]["total"],
        0
    );
    for path in [
        "/api/me/request-records?user_id=1",
        "/api/me/request-records?provider_id=1",
        "/api/me/request-records?api_key_id=0",
        "/api/me/request-records?cursor=invalid",
        "/api/me/request-records/filters?user_id=1",
        "/api/me/request-records/00000000-0000-0000-0000-000000008001?owner=1",
    ] {
        let (status, _, no_store) =
            send(&router, request(Method::GET, path, Some(user_access), None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert!(no_store);
    }
    wallet_pricing::verify(
        &router,
        database.as_ref(),
        &db_url,
        user_access,
        user.user_id,
        (downstream_key.id, downstream_key.credential_id),
    )
    .await;
}
