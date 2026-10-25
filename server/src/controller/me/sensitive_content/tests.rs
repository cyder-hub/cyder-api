use super::*;
use crate::{
    ingress::client_identity::{ClientIdentity, ClientIdentitySource},
    service::{
        app_state::create_test_app_state_with_secret_encryption_key,
        auth::{CreateLoginUser, PasswordLoginResult},
    },
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use cyder_database::{TestDatabase, sensitive_content::SensitivePolicyRepository};
use cyder_domain::{
    credit::AccountCurrency,
    sensitive_content::{ExactRuleDraft, Replacement, RuleAction},
};
use serde_json::Value;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};
use tower::ServiceExt;

const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const PATH: &str = "/me/sensitive-content";
const PREVIEW: &str = "/me/sensitive-content/preview";

async fn fixture(name: &str) -> (TestDatabase, Arc<AppState>, String) {
    let database = TestDatabase::new_sqlite_default(name).await;
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(), Duration::from_secs(5), database.runtime().id_generator().as_ref(), AccountCurrency::Usd,
    ).unwrap());
    let state = create_test_app_state_with_secret_encryption_key(database.clone(), KEY).await;
    let admin = state
        .auth()
        .bootstrap_admin("a sufficiently long synthetic password 123")
        .await
        .unwrap();
    (database, state, admin.access_token)
}
fn draft(original: &str) -> PolicyDraft {
    PolicyDraft {
        exact_rules: vec![ExactRuleDraft {
            id: None,
            enabled: true,
            action: RuleAction::Replace,
            original: original.into(),
            replacement: Replacement::default(),
        }],
        ..PolicyDraft::default()
    }
}
fn request(
    method: axum::http::Method,
    path: &str,
    token: Option<&str>,
    value: Option<Value>,
) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(value) = value {
        request = request.header(header::CONTENT_TYPE, "application/json");
        Body::from(value.to_string())
    } else {
        Body::empty()
    };
    let mut request = request.body(body).unwrap();
    request.extensions_mut().insert(ClientIdentity {
        peer_addr: SocketAddr::from(([127, 0, 0, 1], 32100)),
        client_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        source: ClientIdentitySource::TcpPeer,
        trusted_proxy_hops: 0,
    });
    request
}
async fn send(state: &Arc<AppState>, request: Request<Body>) -> (StatusCode, Value) {
    let response = crate::controller::me::create_me_router(Arc::clone(state))
        .with_state(Arc::clone(state))
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
fn padded_request(
    method: axum::http::Method,
    path: &str,
    token: &str,
    value: Value,
    bytes: usize,
) -> Request<Body> {
    let mut body = value.to_string();
    assert!(body.len() <= bytes);
    body.extend(std::iter::repeat_n(' ', bytes - body.len()));
    let mut request = request(method, path, Some(token), Some(value));
    *request.body_mut() = Body::from(body);
    request
}

#[tokio::test]
async fn sensitive_content_self_routes_expose_plaintext_cas_warnings_and_reject_owner_selection() {
    use axum::http::Method;
    let (db, state, token) = fixture("sensitive-self-api.sqlite").await;
    let user_id = state.auth().me(&token).await.unwrap().user_id;
    let (status, initial) = send(&state, request(Method::GET, PATH, Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(initial["data"]["revision"], 0);
    assert_eq!(initial["data"]["catalog"].as_array().unwrap().len(), 7);
    assert_eq!(initial["data"]["limits"]["exact_rules"], 100);
    assert!(
        SensitivePolicyRepository::load(&db.runtime(), user_id)
            .await
            .unwrap()
            .is_none()
    );
    let mut policy = PolicyDraft::default();
    for i in 0..32 {
        policy.exact_rules.push(ExactRuleDraft {
            original: format!("synthetic-{i:03}-{}", "a".repeat(150))
                .as_str()
                .into(),
            ..draft("unused-value").exact_rules.remove(0)
        });
    }
    policy.exact_rules.push(ExactRuleDraft {
        original: "秘密".into(),
        replacement: Replacement::Custom {
            text: "公开".into(),
        },
        ..draft("unused-value").exact_rules.remove(0)
    });
    let body = json!({"expected_revision":0,"draft_policy":policy});
    assert!(body.to_string().len() > 4096);
    let (status, saved) = send(
        &state,
        request(Method::PUT, PATH, Some(&token), Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["data"]["revision"], 1);
    assert!(!saved["data"]["warnings"].as_array().unwrap().is_empty());
    let entries = saved["data"]["policy"]["exact_rules"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|r| r["original"] == "秘密" && r["final_target"] == "公开")
    );
    assert!(
        entries
            .iter()
            .all(|r| r["id"].as_str().unwrap().len() == 36)
    );
    let (status, conflict) = send(
        &state,
        request(Method::PUT, PATH, Some(&token), Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["symbol"], "SENSITIVE_CONTENT_REVISION_CONFLICT");
    let (_, read_back) = send(&state, request(Method::GET, PATH, Some(&token), None)).await;
    assert_eq!(read_back["data"]["policy"], saved["data"]["policy"]);
    assert_eq!(
        read_back["data"]["warnings"].as_array().unwrap().len(),
        saved["data"]["warnings"].as_array().unwrap().len()
    );
    assert_eq!(
        send(
            &state,
            request(
                Method::PUT,
                PATH,
                Some(&token),
                Some(json!({
                    "expected_revision":-1,"draft_policy":PolicyDraft::default()
                }))
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut owner = body;
    owner["user_id"] = json!(user_id);
    owner["expected_revision"] = json!(1);
    assert_eq!(
        send(
            &state,
            request(Method::PUT, PATH, Some(&token), Some(owner))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for (method, path, body) in [
        (Method::GET, "/me/sensitive-content?user_id=1", None),
        (
            Method::POST,
            "/me/sensitive-content/preview?owner=1",
            Some(json!({"text":"synthetic","draft_policy":PolicyDraft::default()})),
        ),
    ] {
        assert_eq!(
            send(&state, request(method, path, Some(&token), body))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let issued = state
        .auth()
        .create_user(CreateLoginUser {
            username: "sensitive_other_user".into(),
            nickname: "Other".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(other) = state
        .auth()
        .login_user_password(
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)),
            "sensitive_other_user",
            issued.password.expose(),
        )
        .await
        .unwrap()
    else {
        panic!("ordinary User logs in without TOTP")
    };
    let (status, other_policy) = send(
        &state,
        request(Method::GET, PATH, Some(&other.access_token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(other_policy["data"]["revision"], 0);
    assert!(
        other_policy["data"]["policy"]["exact_rules"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        send(
            &state,
            request(
                Method::PUT,
                PATH,
                Some(&other.access_token),
                Some(json!({"expected_revision":0,"draft_policy":draft("other-user-secret")}))
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, admin_again) = send(&state, request(Method::GET, PATH, Some(&token), None)).await;
    assert_eq!(admin_again["data"]["policy"], saved["data"]["policy"]);
    let now = chrono::Utc::now();
    cyder_database::user_auth::UserAuthRepository::disable_user(
        &db.runtime(),
        issued.user_id,
        0,
        uuid::Uuid::new_v4().to_string(),
        now.timestamp_millis(),
    )
    .await
    .unwrap();
    for (method, path, body) in [
        (Method::GET, PATH, None),
        (
            Method::PUT,
            PATH,
            Some(json!({"expected_revision":1,"draft_policy":PolicyDraft::default()})),
        ),
        (
            Method::POST,
            PREVIEW,
            Some(json!({"text":"synthetic","draft_policy":PolicyDraft::default()})),
        ),
    ] {
        assert_eq!(
            send(
                &state,
                request(method, path, Some(&other.access_token), body)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn sensitive_content_browser_boundary_and_live_sessions_apply_to_each_route() {
    use axum::http::Method;
    let (_, state, token) = fixture("sensitive-browser-api.sqlite").await;
    for (method, path, body) in [
        (Method::GET, PATH, None),
        (
            Method::PUT,
            PATH,
            Some(json!({"expected_revision":0,"draft_policy":draft("browser-secret")})),
        ),
        (
            Method::POST,
            PREVIEW,
            Some(json!({"text":"browser-secret","draft_policy":draft("browser-secret")})),
        ),
    ] {
        assert_eq!(
            send(&state, request(method.clone(), path, None, body.clone()))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(
                &state,
                request(method, path, Some("cyder-downstream-key"), body)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }
    for header in [header::ORIGIN.as_str(), "sec-fetch-site", "x-cyder-auth"] {
        for (method, path, value) in [
            (
                Method::PUT,
                PATH,
                json!({"expected_revision":0,"draft_policy":draft("browser-secret")}),
            ),
            (
                Method::POST,
                PREVIEW,
                json!({"text":"browser-secret","draft_policy":draft("browser-secret")}),
            ),
        ] {
            let mut attempted = request(method, path, Some(&token), Some(value));
            attempted.headers_mut().remove(header);
            assert_eq!(
                send(&state, attempted).await.0,
                StatusCode::FORBIDDEN,
                "{header}"
            );
        }
    }
    let mut cross_site = request(
        Method::PUT,
        PATH,
        Some(&token),
        Some(json!({"expected_revision":0,"draft_policy":draft("browser-secret")})),
    );
    cross_site
        .headers_mut()
        .insert(header::ORIGIN, "https://synthetic.example".parse().unwrap());
    assert_eq!(send(&state, cross_site).await.0, StatusCode::FORBIDDEN);
    state.auth().logout(&token).await.unwrap();
    for (method, path, body) in [
        (Method::GET, PATH, None),
        (
            Method::PUT,
            PATH,
            Some(json!({"expected_revision":0,"draft_policy":PolicyDraft::default()})),
        ),
        (
            Method::POST,
            PREVIEW,
            Some(json!({"text":"synthetic","draft_policy":PolicyDraft::default()})),
        ),
    ] {
        assert_eq!(
            send(&state, request(method, path, Some(&token), body))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn sensitive_content_route_body_limits_are_local_and_preserve_legacy_auth_limit() {
    use axum::http::Method;
    let (_, state, token) = fixture("sensitive-body-api.sqlite").await;
    let empty_save = json!({"expected_revision":0,"draft_policy":PolicyDraft::default()});
    assert_eq!(
        send(
            &state,
            padded_request(
                Method::PUT,
                PATH,
                &token,
                empty_save,
                POLICY_HTTP_BODY_BYTES
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    let next_save = json!({"expected_revision":1,"draft_policy":PolicyDraft::default()});
    assert_eq!(
        send(
            &state,
            padded_request(
                Method::PUT,
                PATH,
                &token,
                next_save,
                POLICY_HTTP_BODY_BYTES + 1
            )
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let preview = json!({"text":"synthetic","draft_policy":PolicyDraft::default()});
    assert_eq!(
        send(
            &state,
            padded_request(
                Method::POST,
                PREVIEW,
                &token,
                preview.clone(),
                PREVIEW_HTTP_BODY_BYTES
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &state,
            padded_request(
                Method::POST,
                PREVIEW,
                &token,
                preview,
                PREVIEW_HTTP_BODY_BYTES + 1
            )
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let password =
        json!({"current_password":"synthetic","new_password":"another synthetic password 123"});
    assert_eq!(
        send(
            &state,
            padded_request(Method::POST, "/me/password", &token, password, 4097)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn sensitive_content_preview_uses_current_draft_without_any_persistent_request_or_policy() {
    use axum::http::Method;
    let (db, state, token) = fixture("sensitive-preview-api.sqlite").await;
    let id = state.auth().me(&token).await.unwrap().user_id;
    let policy = draft("preview-synthetic-secret");
    let (status, result) = send(&state, request(Method::POST, PREVIEW, Some(&token), Some(json!({
        "text":"show preview-synthetic-secret twice preview-synthetic-secret","draft_policy":policy,
    })))).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["outcome"], "REPLACED");
    assert_eq!(result["data"]["replacements"], 2);
    assert_eq!(result["data"]["mappings"], 1);
    assert_eq!(result["data"]["restorations"], 2);
    assert_eq!(
        result["data"]["restored_text"],
        "show preview-synthetic-secret twice preview-synthetic-secret"
    );
    let core = cyder_domain::sensitive_content::CompiledPolicy::compile(
        cyder_domain::sensitive_content::SensitivePolicy::from_draft(policy.clone())
            .unwrap()
            .0,
    )
    .unwrap()
    .protect(
        &["show preview-synthetic-secret twice preview-synthetic-secret"],
        cyder_domain::sensitive_content::TextLimits {
            max_input_bytes: MAX_PREVIEW_INPUT_BYTES,
            max_output_bytes: MAX_PREVIEW_OUTPUT_BYTES,
        },
        || false,
    )
    .unwrap();
    assert_eq!(
        result["data"]["result_text"],
        core.texts[0].as_ref().unwrap().expose()
    );
    let mut blocked = policy.clone();
    blocked.exact_rules[0].action = RuleAction::Block;
    let (status, result) = send(
        &state,
        request(
            Method::POST,
            PREVIEW,
            Some(&token),
            Some(json!({"text":"preview-synthetic-secret","draft_policy":blocked})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["data"]["outcome"], "BLOCKED");
    assert!(result["data"]["result_text"].is_null());
    let mut excluded = policy;
    excluded.excluded_provider_ids = vec![42];
    for (provider_id, outcome) in [
        (Some(42), "PROVIDER_EXCLUDED"),
        (Some(43), "REPLACED"),
        (None, "REPLACED"),
    ] {
        let (_, result) = send(&state, request(Method::POST, PREVIEW, Some(&token), Some(json!({"text":"preview-synthetic-secret","draft_policy":excluded,"provider_id":provider_id})))).await;
        assert_eq!(result["data"]["outcome"], outcome);
    }
    assert!(
        SensitivePolicyRepository::load(&db.runtime(), id)
            .await
            .unwrap()
            .is_none()
    );
    state.flush_request_records().await;
    // No provider call is possible: this fixture has no Sources or models.
    let connection =
        &mut cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url())
            .unwrap();

    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type=diesel::sql_types::BigInt)]
        count: i64,
    }
    for table in [
        "request_record",
        "request_record_data",
        "request_record_tool",
        "request_sensitive_content_summary",
        "request_artifact",
    ] {
        assert_eq!(
            connection
                .get_result::<Count>(format!("SELECT COUNT(*) AS count FROM {table}"))
                .unwrap()
                .count,
            0,
            "{table}"
        );
    }
    assert_eq!(
        connection
            .get_result::<Count>(
                "SELECT COUNT(*) AS count FROM sqlite_schema WHERE type='table' AND name='request_diagnostic_context'",
            )
            .unwrap()
            .count,
        0,
        "Current30 does not restore the retired diagnostic-context table"
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn sensitive_content_preview_input_output_limits_and_safe_validation_errors_are_enforced() {
    use axum::http::Method;
    let (_, state, token) = fixture("sensitive-preview-budget-api.sqlite").await;
    let (status, _) = send(&state, request(Method::POST, PREVIEW, Some(&token), Some(json!({"text":"a".repeat(MAX_PREVIEW_INPUT_BYTES),"draft_policy":PolicyDraft::default()})))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, error) = send(&state, request(Method::POST, PREVIEW, Some(&token), Some(json!({"text":"a".repeat(MAX_PREVIEW_INPUT_BYTES+1),"draft_policy":PolicyDraft::default()})))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["symbol"], "SENSITIVE_CONTENT_LIMIT_EXCEEDED");
    let mut policy = draft(".");
    policy.exact_rules[0].replacement = Replacement::Custom {
        text: "X".repeat(16).as_str().into(),
    };
    let (status, result) = send(
        &state,
        request(
            Method::POST,
            PREVIEW,
            Some(&token),
            Some(json!({"text":".".repeat(MAX_PREVIEW_INPUT_BYTES),"draft_policy":policy})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result["data"]["result_text"].as_str().unwrap().len(),
        MAX_PREVIEW_OUTPUT_BYTES
    );
    let mut final_rule = draft(",").exact_rules.remove(0);
    final_rule.replacement = Replacement::Custom {
        text: "Y".repeat(17).as_str().into(),
    };
    policy.exact_rules.push(final_rule);
    let text = format!("{},", ".".repeat(MAX_PREVIEW_INPUT_BYTES - 1));
    let (status, error) = send(
        &state,
        request(
            Method::POST,
            PREVIEW,
            Some(&token),
            Some(json!({"text":text,"draft_policy":policy})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["symbol"], "SENSITIVE_CONTENT_LIMIT_EXCEEDED");
    let secret = "synthetic-sensitive-overlong-value".repeat(10);
    let (status, error) = send(
        &state,
        request(
            Method::PUT,
            PATH,
            Some(&token),
            Some(json!({"expected_revision":0,"draft_policy":draft(&secret)})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["symbol"], "SENSITIVE_CONTENT_LIMIT_EXCEEDED");
    assert!(!error.to_string().contains(&secret));
    let mut spoofed = serde_json::to_value(draft("spoofed-synthetic-value")).unwrap();
    spoofed["exact_rules"][0]["final_target"] = json!("forged-synthetic-target");
    assert_eq!(
        send(
            &state,
            request(
                Method::PUT,
                PATH,
                Some(&token),
                Some(json!({"expected_revision":0,"draft_policy":spoofed}))
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    state.shutdown_persistence().await;
}
