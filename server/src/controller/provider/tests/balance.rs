//! Exercise the real application authentication, operation gate and HTTP boundary.
use crate::{
    config::ClientIdentityConfig,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        app_state::AppState,
        auth::{CreateLoginUser, PasswordLoginResult},
        provider_balance::tests::{Fixture, Reply},
    },
};
use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use cyder_database::user_auth::UserSecurityMutationInput;
use cyder_domain::{
    channel::ChannelType,
    user::{ExpectedUserRevisions, UserRole},
};
use serde_json::{Value, json};
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use tower::ServiceExt;

async fn send(
    state: &Arc<AppState>,
    token: Option<&str>,
    body: Value,
    origin: &str,
    site: &str,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/api/admin/provider/balances/query")
        .header("content-type", "application/json")
        .header("origin", origin)
        .header("sec-fetch-site", site)
        .header("x-cyder-auth", "1");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let mut request = builder.body(Body::from(body.to_string())).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32000))));
    let response = crate::controller::create_application_router(
        state.clone(),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(state.clone())
    .oneshot(request)
    .await
    .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
async fn query(state: &Arc<AppState>, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    send(state, token, body, "http://127.0.0.1:29528", "same-origin").await
}
async fn login(fixture: &Fixture, role: UserRole, name: &str) -> String {
    let issued = fixture
        .state
        .auth()
        .create_user(CreateLoginUser {
            username: name.into(),
            nickname: name.into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    if role == UserRole::Manager {
        cyder_database::user_auth::UserAuthRepository::change_user_role(
            fixture.state.database(),
            UserSecurityMutationInput {
                user_id: issued.user_id,
                expected: ExpectedUserRevisions {
                    revision: 0,
                    credential_revision: 1,
                },
                new_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: chrono::Utc::now().timestamp_millis(),
            },
            role,
        )
        .await
        .unwrap();
    }
    match fixture
        .state
        .auth()
        .login_user_password("127.0.0.1".parse().unwrap(), name, issued.password.expose())
        .await
        .unwrap()
    {
        PasswordLoginResult::Authenticated(tokens) => tokens.access_token,
        _ => panic!("test identity has no TOTP"),
    }
}

#[tokio::test]
async fn ollama_cloud_balance_http_requires_operator_and_reports_two_pools() {
    let fixture = Fixture::new(
        HashMap::from([(
            "cloud-http-secret|/api/balance".into(),
            Reply::json(r#"{"included":{"balance_usd":4.25},"purchased":{"balance_usd":0}}"#),
        )]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let admin = fixture
        .state
        .auth()
        .bootstrap_admin("sufficiently long test admin password 123")
        .await
        .unwrap()
        .access_token;
    let manager = login(&fixture, UserRole::Manager, "cloud_manager").await;
    let user = login(&fixture, UserRole::User, "cloud_user").await;
    let (id, _) = fixture
        .seed(ChannelType::OllamaCloud, &["cloud-http-secret"], false)
        .await;
    for (token, status) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(user.as_str()), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            query(&fixture.state, token, json!({"provider_id":id}))
                .await
                .0,
            status
        );
    }
    assert_eq!(fixture.call_count(), 0);
    for token in [&admin, &manager] {
        let (status, value) = query(&fixture.state, Some(token), json!({"provider_id":id})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!value.to_string().contains("cloud-http-secret"));
        let item = &value["data"]["items"][0];
        assert_eq!(item["status"], "SUCCESS");
        let groups = item["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        let metrics = item["keys"][0]["metrics"].as_array().unwrap();
        assert_eq!(metrics.len(), 2);
        for (pool, remaining) in [
            ("ollama_cloud.included.USD", "4.25"),
            ("ollama_cloud.purchased.USD", "0"),
        ] {
            let metric = metrics
                .iter()
                .find(|metric| metric["metric_id"] == pool)
                .unwrap();
            assert_eq!(metric["data"]["currency"], "USD");
            assert_eq!(metric["data"]["remaining"], remaining);
            assert!(groups.iter().any(|group| group["metric"] == *metric));
        }
    }
    assert_eq!(fixture.call_count(), 2);
    fixture.close().await;
}

#[tokio::test]
async fn provider_balance_http_scope_contract_and_application_guards() {
    let fixture=Fixture::new(HashMap::from([("http-deep".into(),Reply::json(r#"{"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"0.0000000000000000000000000001"}]}"#))]),None,16,Duration::from_secs(5)).await;
    let admin = fixture
        .state
        .auth()
        .bootstrap_admin("sufficiently long test admin password 123")
        .await
        .unwrap()
        .access_token;
    let manager = login(&fixture, UserRole::Manager, "quota_manager").await;
    let user = login(&fixture, UserRole::User, "quota_user").await;
    let (id, _) = fixture
        .seed(ChannelType::Deepseek, &["http-deep"], false)
        .await;
    for (token, status) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(user.as_str()), StatusCode::FORBIDDEN),
        (Some("invalid"), StatusCode::UNAUTHORIZED),
    ] {
        assert_eq!(query(&fixture.state, token, json!({})).await.0, status);
    }
    for payload in [
        json!({"provider_id":0}),
        json!({"provider_id":-1}),
        json!({"provider_id":"1"}),
        json!({"provider_id":1.5}),
        json!({"provider_id":9223372036854775808_u64}),
        json!({"provider_id":id,"url":"https://forbidden.invalid"}),
    ] {
        assert_eq!(
            query(&fixture.state, Some(&admin), payload).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    for (origin, site) in [
        ("https://foreign.invalid", "same-origin"),
        ("http://127.0.0.1:29528", "cross-site"),
    ] {
        assert_eq!(
            send(&fixture.state, Some(&admin), json!({}), origin, site)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        query(&fixture.state, Some(&admin), json!({"provider_id":123}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fixture.call_count(), 0);
    for token in [&admin, &manager] {
        let (status, value) = query(&fixture.state, Some(token), json!({"provider_id":id})).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let item = &value["data"]["items"][0];
        assert_eq!(item["status"], "SUCCESS");
        assert_eq!(item["partial_count"], 0);
        assert_eq!(
            item["groups"][0]["metric"]["data"]["remaining"],
            "0.0000000000000000000000000001"
        );
        assert!(item.get("currency").is_none());
        assert!(item.get("balance").is_none());
        assert!(item["keys"][0].get("balance").is_none());
    }
    for body in [json!({}), json!({"provider_id":null})] {
        let (status, value) = query(&fixture.state, Some(&admin), body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["data"]["items"].as_array().unwrap().len(), 1);
    }
    assert_eq!(fixture.call_count(), 4);
    fixture.state.notify_external_shutdown();
    assert_eq!(
        query(&fixture.state, Some(&admin), json!({})).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fixture.call_count(), 4);
    fixture.close().await;
}

#[tokio::test]
async fn provider_balance_http_unavailable_and_deleted_targets_never_call_upstream() {
    let fixture = Fixture::new(HashMap::new(), None, 16, Duration::from_secs(5)).await;
    let token = fixture
        .state
        .auth()
        .bootstrap_admin("sufficiently long test admin password 123")
        .await
        .unwrap()
        .access_token;
    let (unsupported, _) = fixture
        .seed(ChannelType::Siliconflow, &["retired"], false)
        .await;
    let (empty, _) = fixture.seed(ChannelType::Deepseek, &[], false).await;
    let (disabled, _) = fixture
        .seed(ChannelType::Deepseek, &["disabled"], false)
        .await;
    let current = cyder_database::provider::ProviderVersionedRepository::get(
        fixture.state.database(),
        disabled,
    )
    .await
    .unwrap();
    let mut draft = cyder_domain::provider::ProviderVersionDraft {
        name: current.root.name.clone(),
        is_enabled: false,
        credential_selection_mode: current.current.credential_selection_mode.clone(),
        channel_type: current.current.channel_type,
        channel_config: current.current.channel_config.clone(),
    };
    draft.is_enabled = false;
    cyder_database::provider::ProviderVersionedRepository::update_provider(
        fixture.state.database(),
        disabled,
        current.root.revision,
        fixture.state.database().id_generator().generate_id(),
        chrono::Utc::now().timestamp_millis(),
        draft,
    )
    .await
    .unwrap();
    for (id, code) in [
        (unsupported, "UNSUPPORTED_CHANNEL"),
        (empty, "NO_ENABLED_CREDENTIALS"),
        (disabled, "PROVIDER_DISABLED"),
    ] {
        let (status, value) = query(&fixture.state, Some(&token), json!({"provider_id":id})).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let item = &value["data"]["items"][0];
        assert_eq!(item["status"], "FAILED");
        assert_eq!(item["error"]["code"], code);
        assert_eq!(item["keys"], json!([]));
    }
    cyder_database::provider::ProviderRepository::delete_with_dependents(
        fixture.state.database(),
        empty,
    )
    .await
    .unwrap();
    assert_eq!(
        query(&fixture.state, Some(&token), json!({"provider_id":empty}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fixture.call_count(), 0);
    fixture.close().await;
}
