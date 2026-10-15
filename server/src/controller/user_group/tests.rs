use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    config::ClientIdentityConfig,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        app_state::{AppState, create_test_app_state},
        auth::{CreateLoginUser, PasswordLoginResult},
    },
};

async fn send(
    state: &Arc<AppState>,
    method: Method,
    path: &str,
    access: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value, bool) {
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
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32_000))));
    let router = crate::controller::create_application_router(
        Arc::clone(state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(state));
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let no_store = response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|value| value == "no-store");
    let body = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    let value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, value, no_store)
}

async fn state() -> (TestDatabase, Arc<AppState>) {
    let database = TestDatabase::new_sqlite_default("user-group-controller.sqlite").await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            cyder_domain::credit::AccountCurrency::Usd,
        )
        .unwrap(),
    );
    let state = create_test_app_state(database.clone()).await;
    (database, state)
}

#[tokio::test]
async fn admin_routes_guard_group_commands_and_publish_new_user_membership() {
    let (database, state) = state().await;
    let admin = state
        .auth()
        .bootstrap_admin("a sufficiently long admin password 123")
        .await
        .unwrap();
    let access = admin.access_token;
    let path = "/api/admin/user-groups";
    let (status, _, _) = send(&state, Method::GET, path, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, _) = send(
        &state,
        Method::POST,
        path,
        Some(&access),
        Some(json!({"name":"operators","role":"admin"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, created, no_store) = send(
        &state,
        Method::POST,
        path,
        Some(&access),
        Some(json!({"name":"operators","rules":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert!(no_store);
    let group_id = created["data"]["state"]["id"].as_i64().unwrap();
    assert_eq!(created["data"]["state"]["default_action"], "DENY");
    let (status, page, _) = send(
        &state,
        Method::GET,
        &format!("{path}?limit=10&offset=0"),
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["data"]["total"], 1);
    let (status, detail, _) = send(
        &state,
        Method::GET,
        &format!("{path}/{group_id}"),
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["data"]["state"]["id"], group_id);

    let (status, duplicate, _) = send(
        &state,
        Method::POST,
        path,
        Some(&access),
        Some(json!({"name":"operators","rules":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{duplicate}");
    let (status, default, _) = send(
        &state,
        Method::PUT,
        "/api/admin/user-groups/default",
        Some(&access),
        Some(json!({"expected_revision":0,"group_id":group_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{default}");
    assert_eq!(default["data"]["revision"], 1);

    let issued = state
        .auth()
        .create_user(CreateLoginUser {
            username: "console_user".into(),
            nickname: "Console User".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let user_id = issued.user_id;
    let lease = state.user_model_access().trusted_lease().await.unwrap();
    assert!(!lease.access_state_id().to_string().is_empty());
    assert!(
        lease
            .snapshot()
            .members
            .iter()
            .any(|member| member.user_id == user_id && member.group_id == group_id)
    );
    drop(lease);
    let login = state
        .auth()
        .login_user_password(
            "127.0.0.1".parse().unwrap(),
            "console_user",
            issued.password.expose(),
        )
        .await
        .unwrap();
    let user_access = match login {
        PasswordLoginResult::Authenticated(tokens) => tokens.access_token,
        PasswordLoginResult::SecondFactorRequired(_) => panic!("ordinary User requires TOTP"),
    };
    let membership_path = format!("/api/admin/user/{user_id}/groups");
    let (status, membership, _) =
        send(&state, Method::GET, &membership_path, Some(&access), None).await;
    assert_eq!(status, StatusCode::OK, "{membership}");
    assert_eq!(membership["data"]["group_ids"], json!([group_id]));
    assert!(membership["data"].get("access_revision").is_none());

    let (status, _, _) = send(
        &state,
        Method::PATCH,
        &membership_path,
        Some(&user_access),
        Some(json!({"add_group_ids":[],"remove_group_ids":[group_id]})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, stale, _) = send(
        &state,
        Method::PATCH,
        &membership_path,
        Some(&access),
        Some(json!({"expected_access_revision":2,"group_ids":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{stale}");
    let (status, changed, _) = send(
        &state,
        Method::PATCH,
        &membership_path,
        Some(&access),
        Some(json!({"add_group_ids":[],"remove_group_ids":[group_id]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert!(changed["data"].get("access_revision").is_none());
    assert_eq!(changed["data"]["group_ids"], json!([]));

    let (status, _, _) = send(
        &state,
        Method::PUT,
        &membership_path,
        Some(&access),
        Some(json!({"group_ids":[group_id],"expected_access_revision":0})),
    )
    .await;
    assert!(matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::METHOD_NOT_ALLOWED
    ));
    let (status, _, _) = send(
        &state,
        Method::PUT,
        &format!("{path}/{group_id}"),
        Some(&access),
        Some(json!({"expected_revision":0,"name":"operators","default_action":"DENY","is_enabled":false,"rules":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, policy, _) = send(
        &state,
        Method::GET,
        "/api/admin/user-groups/default",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(policy["data"]["default_group_id"].is_null());
    let (status, stale_group, _) = send(
        &state,
        Method::PUT,
        &format!("{path}/{group_id}"),
        Some(&access),
        Some(json!({"expected_revision":0,"name":"operators","default_action":"DENY","is_enabled":true,"rules":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(stale_group["symbol"], "USER_GROUP_REVISION_CONFLICT");
    let (status, deleted, _) = send(
        &state,
        Method::DELETE,
        &format!("{path}/{group_id}"),
        Some(&access),
        Some(json!({"expected_revision":1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert!(!deleted["data"]["deleted_at"].is_null());
    let (status, page, _) = send(&state, Method::GET, path, Some(&access), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["data"]["total"], 0);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_group_write_failure_is_reported_and_remains_closed() {
    let (database, state) = state().await;
    let admin = state
        .auth()
        .bootstrap_admin("a sufficiently long admin password 123")
        .await
        .unwrap();
    let access = admin.access_token;
    state.user_model_access().fail_next_publication_for_test();
    let (status, body, _) = send(
        &state,
        Method::POST,
        "/api/admin/user-groups",
        Some(&access),
        Some(json!({"name":"committed-group","rules":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["symbol"], "RUNTIME_SYNC_FAILED");
    assert_eq!(body["committed"], true);
    let (status, unavailable, _) = send(
        &state,
        Method::GET,
        "/api/admin/user-groups/default",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unavailable}");
    assert!(
        matches!(
            state.user_model_access().trusted_lease().await,
            Err(crate::service::user_model_access::UserModelAccessError::Unavailable("stale"))
        ),
        "the current setting is readable while authorization stays closed"
    );
    let (status, no_retry, _) = send(
        &state,
        Method::POST,
        "/api/admin/user-groups",
        Some(&access),
        Some(json!({"name":"must-not-write","rules":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(no_retry["symbol"], "USER_MODEL_ACCESS_UNAVAILABLE");
    let recovered = state.user_group_admin().recover().await.unwrap();
    assert_eq!(
        state
            .user_model_access()
            .trusted_lease()
            .await
            .unwrap()
            .access_state_id(),
        recovered
    );
    let (status, _, _) = send(
        &state,
        Method::GET,
        "/api/admin/user-groups/default",
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    database.runtime().close_and_drain().await;
}
