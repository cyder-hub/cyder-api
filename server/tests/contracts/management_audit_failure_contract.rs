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
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository, UserSecurityMutationInput},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    id::IdGenerator,
    user::{ExpectedUserRevisions, UserOperation, UserRole},
};
use serde_json::{Value, json};
use tower::ServiceExt;

const ADMIN_PASSWORD: &str = "a sufficiently long admin password 123";
const USER_PASSWORD: &str = "a sufficiently long user password 456";

fn request(method: Method, path: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(body) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32100))));
    request
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    assert!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .is_some_and(|v| v == "no-store")
    );
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn verifier() -> String {
    let params = Params::new(65_536, 3, 4, Some(32)).unwrap();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(
            USER_PASSWORD.as_bytes(),
            &SaltString::encode_b64(b"selfconsole-salt").unwrap(),
        )
        .unwrap()
        .to_string()
}

async fn approval(router: &Router, token: &str, password: &str, scope: &str) -> String {
    let (status, body) = send(
        router,
        request(
            Method::POST,
            "/api/auth/reauth",
            Some(token),
            Some(json!({"scope":scope,"method":"password","password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["data"]["approval_ticket"].as_str().unwrap().to_owned()
}

#[tokio::test]
#[ignore = "exact native contract child; independent CONFIG process"]
async fn logging_fault_preserves_production_grants_financial_atomicity_and_secret_release_child() {
    // Same production-router/config/database fixture shape as the User console
    // target. One process owns this configuration; no deployed database is used.
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let config_dir = data.join("config");
    let db_dir = data.join("db");
    let artifacts = root.path().join("artifacts");
    for path in [&data, &config_dir, &db_dir] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = db_dir.join("operation-audit-http.sqlite");
    let config = config_dir.join("config.yaml");
    fs::write(&config,format!(
        "host: 127.0.0.1\nport: 29528\njwt_secret: HTTP_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  downstream_mode: recoverable\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",
        db_path.display(),artifacts.display())).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    unsafe {
        std::env::set_var("CYDER_DATA_DIR", &data);
        std::env::set_var("CYDER_CONFIG_PATH", &config);
    }
    let generator = Arc::new(IdGenerator::new(31));
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(generator.clone()).is_ok()
    );
    let url = db_path.to_string_lossy().into_owned();
    drop(StartupDatabaseConnection::establish(&url, Duration::from_secs(5)).unwrap());
    let database = Arc::new(
        DatabaseRuntime::connect(&url, 2, DatabaseIoConfig::default(), generator.clone())
            .await
            .unwrap(),
    );
    execute(
        &url,
        "CREATE TRIGGER detached_http_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;",
    );
    use cyder_database::fx_rate::FxRateRepository as Fx;
    let fx = Fx::control(&database).await.unwrap();
    Fx::toggle(
        &database,
        fx.pair(),
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let state = Arc::new(AppState::new(database.clone(), generator).await);
    let router = create_application_router(
        state.clone(),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(state.clone());
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let admin = body["data"]["access_token"].as_str().unwrap().to_owned();
    let admin_id = body["data"]["subject"]["user_id"].as_i64().unwrap();
    let mut accounts = Vec::new();
    let verifier = verifier();
    for (name, role) in [
        ("audit_manager", UserRole::Manager),
        ("audit_user", UserRole::User),
    ] {
        let now = chrono::Utc::now().timestamp_millis();
        let created = UserAuthRepository::create_user(
            &database,
            CreateAuthenticatedUserInput {
                username: name.into(),
                nickname: name.into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: verifier.clone(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: now,
            },
        )
        .await
        .unwrap();
        if role == UserRole::Manager {
            UserAuthRepository::change_user_role(
                &database,
                UserSecurityMutationInput {
                    user_id: created.user_id,
                    expected: ExpectedUserRevisions {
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
        let (status, body) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":USER_PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["subject"]["role"], role.as_str());
        accounts.push((
            created.user_id,
            body["data"]["access_token"].as_str().unwrap().to_owned(),
        ));
    }
    let (manager_id, manager) = &accounts[0];
    let (user_id, user) = &accounts[1];
    state.take_operation_actors_for_test();
    let mut forged = request(
        Method::GET,
        &format!("/api/admin/provider/list?actor_user_id={admin_id}&role=admin"),
        Some(manager),
        Some(json!({"actor":{"user_id":admin_id,"role":"admin"},"user_id":admin_id})),
    );
    forged
        .headers_mut()
        .insert("x-cyder-actor", admin_id.to_string().parse().unwrap());
    forged
        .headers_mut()
        .insert("x-cyder-role", "admin".parse().unwrap());
    assert_eq!(send(&router, forged).await.0, StatusCode::OK);
    let observed = state.take_operation_actors_for_test();
    assert_eq!(observed.len(), 1);
    let frozen = observed[0].0.clone();
    assert_eq!(frozen.user_id(), *manager_id);
    assert_eq!(frozen.role(), UserRole::Manager);
    assert_eq!(frozen.identity().username().as_str(), "audit_manager");
    assert_eq!(observed[0].1, UserOperation::ProviderManagement);
    for (token, path) in [
        (Some(user.as_str()), "/api/admin/provider/list"),
        (None, "/api/admin/provider/list"),
        (Some(manager.as_str()), "/api/admin/user/defaults"),
    ] {
        let (status, _) = send(&router, request(Method::GET, path, token, None)).await;
        assert!(matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED
        ));
        assert!(state.take_operation_actors_for_test().is_empty());
    }
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                &format!("/api/admin/user/{admin_id}/keys"),
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(state.take_operation_actors_for_test().is_empty());
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                "/api/me/keys",
                Some(user),
                Some(json!({"name":"forged owner","user_id":manager_id,"actor":{"role":"admin"}}))
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, keys) = send(
        &router,
        request(Method::GET, "/api/me/keys", Some(user), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(keys["data"]["total"], 0);
    assert!(
        state.take_operation_actors_for_test().is_empty(),
        "ordinary self work is not management audit input"
    );

    // Tickets are verified by the existing production middleware, before a
    // successful actor can be handed to a handler. They cannot cross accounts,
    // scopes or expiry; expiry injection only changes this fixture's ticket.
    let foreign = approval(&router, &admin, ADMIN_PASSWORD, "secret_governance").await;
    let wrong = approval(&router, manager, USER_PASSWORD, "totp_manage").await;
    let expired = approval(&router, manager, USER_PASSWORD, "secret_governance").await;
    state.expire_operation_approval_for_test(uuid::Uuid::parse_str(&expired).unwrap());
    for ticket in [foreign, wrong, expired, uuid::Uuid::new_v4().to_string()] {
        let mut req = request(Method::GET, "/api/admin/provider/list", Some(manager), None);
        req.headers_mut()
            .insert("x-cyder-approval", ticket.parse().unwrap());
        assert_eq!(send(&router, req).await.0, StatusCode::FORBIDDEN);
        assert!(state.take_operation_actors_for_test().is_empty());
    }
    assert_eq!(
        send(
            &router,
            request(Method::GET, "/api/admin/user/defaults", Some(&admin), None)
        )
        .await
        .0,
        StatusCode::OK
    );
    let observed = state.take_operation_actors_for_test();
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].0.user_id(), admin_id);
    assert_eq!(observed[0].0.role(), UserRole::Admin);
    assert_eq!(observed[0].1, UserOperation::UserManagement);
    assert_eq!(count(&url, "operation_audit", "1=1"), 0);
    let provider_body = json!({"provider_key":"detached-http-provider","name":"Provider","is_enabled":true,"channel_type":"OPENAI","credential_selection_mode":"QUEUE","channel_config":{"channel_type":"OPENAI","config":{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}});
    let (status, created) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/provider",
            Some(manager),
            Some(provider_body.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let pid = created["data"]["id"].as_i64().unwrap();
    assert_eq!(count(&url, "provider", &format!("id={pid}")), 1);
    execute(
        &url,
        "CREATE TRIGGER detached_http_provider_fault BEFORE INSERT ON provider_version BEGIN SELECT RAISE(ABORT,'synthetic business failure'); END;",
    );
    let mut failed_body = provider_body.clone();
    failed_body["provider_key"] = json!("must-roll-back");
    failed_body["name"] = json!("Must roll back");
    let (status, _) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/provider",
            Some(manager),
            Some(failed_body),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(count(&url, "provider", "provider_key='must-roll-back'"), 0);
    execute(&url, "DROP TRIGGER detached_http_provider_fault;");
    let credential_path = format!("/api/admin/provider/{pid}/credentials");
    let secret = "synthetic-http-upstream-secret";
    let (status, credential) = send(
        &router,
        request(
            Method::POST,
            &credential_path,
            Some(manager),
            Some(json!({"api_key":secret,"description":null})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{credential}");
    let cid = credential["data"]["id"].as_i64().unwrap();
    let reveal_path = format!("{credential_path}/{cid}/reveal");
    assert_eq!(
        send(
            &router,
            request(Method::POST, &reveal_path, Some(manager), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &router,
            request(Method::POST, &reveal_path, Some(user), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let ticket = approval(&router, manager, USER_PASSWORD, "secret_governance").await;
    let mut reveal = request(Method::POST, &reveal_path, Some(manager), None);
    reveal
        .headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    let (status, revealed) = send(&router, reveal).await;
    assert_eq!(status, StatusCode::OK, "{revealed}");
    assert_eq!(revealed["data"]["api_key"], secret);
    let mut reused = request(Method::POST, &reveal_path, Some(manager), None);
    reused
        .headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    assert_eq!(send(&router, reused).await.0, StatusCode::FORBIDDEN);
    let (status, own) = send(
        &router,
        request(
            Method::POST,
            "/api/me/keys",
            Some(manager),
            Some(json!({"name":"session-owned"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    let kid = own["data"]["key"]["id"].as_i64().unwrap();
    let rotate = format!("/api/me/keys/{kid}/rotate");
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                &rotate,
                Some(user),
                Some(json!({"expected_revision":0}))
            )
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, rotated) = send(
        &router,
        request(
            Method::POST,
            &rotate,
            Some(manager),
            Some(json!({"expected_revision":0})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    let wallet = format!("/api/admin/user/{user_id}/wallet/adjustments");
    let adjustment = json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":10,"reason":"synthetic detachment check"});
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                &wallet,
                Some(manager),
                Some(adjustment.clone())
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &router,
            request(Method::POST, &wallet, Some(user), Some(adjustment.clone()))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, applied) = send(
        &router,
        request(
            Method::POST,
            &wallet,
            Some(&admin),
            Some(adjustment.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["data"]["created"], true);
    assert_eq!(applied["data"]["applied_delta_picos"], "10000000");
    let before = count(
        &url,
        "credit_transaction",
        &format!("user_id={user_id} AND adjustment_operation_id IS NOT NULL"),
    );
    let (status, repeated) = send(
        &router,
        request(
            Method::POST,
            &wallet,
            Some(&admin),
            Some(adjustment.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{repeated}");
    assert_eq!(repeated["data"]["created"], false);
    assert_eq!(
        count(
            &url,
            "credit_transaction",
            &format!("user_id={user_id} AND adjustment_operation_id IS NOT NULL")
        ),
        before
    );
    execute(
        &url,
        "CREATE TRIGGER detached_http_ledger_fault BEFORE INSERT ON credit_transaction BEGIN SELECT RAISE(ABORT,'synthetic ledger failure'); END;",
    );
    let mut failed_adjustment = adjustment;
    failed_adjustment["operation_id"] = json!(uuid::Uuid::new_v4().to_string());
    let (status, _) = send(
        &router,
        request(Method::POST, &wallet, Some(&admin), Some(failed_adjustment)),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        count(
            &url,
            "credit_transaction",
            &format!("user_id={user_id} AND adjustment_operation_id IS NOT NULL")
        ),
        before
    );
    assert_eq!(
        count(
            &url,
            "credit_adjustment_receipt",
            &format!("user_id={user_id}")
        ),
        1
    );
    execute(&url, "DROP TRIGGER detached_http_ledger_fault;");
    assert_eq!(
        cyder_database::user::UserRepository::get(&database, *user_id)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        10_000_000
    );

    assert_eq!(count(&url, "operation_audit", "1=1"), 0);
    state.take_operation_actors_for_test();
    let now = chrono::Utc::now().timestamp_millis();
    UserAuthRepository::change_user_role(
        &database,
        UserSecurityMutationInput {
            user_id: *manager_id,
            expected: ExpectedUserRevisions {
                revision: 1,
                credential_revision: 2,
            },
            new_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
        UserRole::User,
    )
    .await
    .unwrap();
    let (status, _) = send(
        &router,
        request(Method::GET, "/api/admin/provider/list", Some(manager), None),
    )
    .await;
    assert!(matches!(
        status,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ));
    let (status, _) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/operation-records",
            Some(manager),
            None,
        ),
    )
    .await;
    assert!(matches!(
        status,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ));
    assert!(state.take_operation_actors_for_test().is_empty());
    assert_eq!(
        frozen.role(),
        UserRole::Manager,
        "frozen occurrence identity is not rewritten by a later role change"
    );
    let (status, me) = send(&router, request(Method::GET, "/api/me", Some(user), None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["data"]["user_id"], *user_id);
    assert_eq!(count(&url, "operation_audit", "1=1"), 0);
    state.shutdown_persistence().await;
    database.close_and_drain().await;
}

fn execute(url: &str, sql: &str) {
    cyder_database::test_support::SqliteFixtureConnection::connect(url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
}
fn count(url: &str, table: &str, predicate: &str) -> i64 {
    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type=diesel::sql_types::Text)]
        value: String,
    }
    cyder_database::test_support::SqliteFixtureConnection::connect(url)
        .unwrap()
        .load::<Row>(&format!(
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table} WHERE {predicate}"
        ))
        .unwrap()[0]
        .value
        .parse()
        .unwrap()
}

#[test]
fn logging_fault_preserves_production_grants_financial_atomicity_and_secret_release() {
    crate::native_http::run_child(
        "management_audit_failure_contract::logging_fault_preserves_production_grants_financial_atomicity_and_secret_release_child",
    );
}
