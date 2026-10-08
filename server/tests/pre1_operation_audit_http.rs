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

#[path = "pre1_operation_audit/execution_http.rs"]
mod execution;
#[path = "pre1_operation_audit/key_wallet_http.rs"]
mod key_wallet;
#[path = "pre1_operation_audit/model_http.rs"]
mod model;
#[path = "pre1_operation_audit/pricing_http.rs"]
mod pricing;
#[path = "pre1_operation_audit/provider_http.rs"]
mod provider;
#[path = "pre1_operation_audit/read_http.rs"]
mod read;
#[path = "pre1_operation_audit/security_http.rs"]
mod security;
#[path = "pre1_operation_audit/sensitive_http.rs"]
mod sensitive;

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
async fn production_actor_binding_permissions_secondary_verification_and_stale_sessions() {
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
        "host: 127.0.0.1\nport: 29528\njwt_secret: R102_HTTP_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  downstream_mode: recoverable\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",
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
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &url,
            Duration::from_secs(5),
            &generator,
        )
        .unwrap(),
    );
    let database = Arc::new(
        DatabaseRuntime::connect(&url, 2, DatabaseIoConfig::default(), generator.clone())
            .await
            .unwrap(),
    );
    let fx = cyder_database::fx_rate::FxRateRepository::load_source_state(&database)
        .await
        .unwrap();
    cyder_database::fx_rate::FxRateRepository::configure_automatic_source(
        &database,
        fx.revision,
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let interrupted = cyder_domain::operation_audit::AuditedOperation::new(
        cyder_domain::operation_audit::OperationId::new(99901).unwrap(),
        cyder_domain::operation_audit::OperationActor::from_verified_identity(
            cyder_domain::user::UserIdentity::try_new(7, "previous_operator").unwrap(),
            UserRole::Admin,
        )
        .unwrap(),
        cyder_domain::operation_audit::OperationKind::CostReconcile,
        cyder_domain::operation_audit::OperationTarget::CostAnalysis {},
        cyder_domain::operation_audit::AuditSummary::Execution {},
        100,
        None,
        cyder_domain::operation_audit::OperationLinks::default(),
    )
    .unwrap();
    let started = cyder_domain::operation_audit::OperationStage::first(
        &interrupted,
        cyder_domain::operation_audit::OperationPhase::Started,
        cyder_domain::operation_audit::OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    cyder_database::operation_audit::OperationAuditRepository::record_stage(
        &database,
        interrupted,
        started,
    )
    .await
    .unwrap();
    let state = Arc::new(AppState::new(database.clone(), generator).await);
    let prior = provider::records(&url)
        .into_iter()
        .find(|(root, _)| root["id"] == 99901)
        .unwrap();
    assert_eq!(
        prior.1,
        ["STARTED", "UNKNOWN"],
        "ordinary startup never reexecutes an interrupted command"
    );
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
                now_sec: now / 1000,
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
                    now_sec: now / 1000,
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
    provider::contract(&router, &state, &database, &url, *manager_id, manager, user).await;
    model::contract(&router, &state, &database, &url, *manager_id, manager, user).await;
    pricing::contract(&router, &state, &database, &url, *manager_id, manager, user).await;
    security::contract(
        &router,
        &state,
        &database,
        &url,
        admin_id,
        &admin,
        *manager_id,
        manager,
        user,
    )
    .await;
    key_wallet::contract(&router, &state, &database, &url, &admin, manager, user).await;
    sensitive::contract(
        &router,
        &state,
        &database,
        &url,
        &artifacts,
        &admin,
        manager,
        user,
        accounts[1].0,
    )
    .await;
    Box::pin(execution::contract(
        &router,
        &state,
        &database,
        &url,
        &admin,
        manager,
        user,
        accounts[1].0,
    ))
    .await;
    Box::pin(read::contract(
        &router,
        &state,
        &url,
        &admin,
        *manager_id,
        manager,
        user,
    ))
    .await;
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
            now_sec: now / 1000,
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
    state.shutdown_persistence().await;
    database.close_and_drain().await;
}
