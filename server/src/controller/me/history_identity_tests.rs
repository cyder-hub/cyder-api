use super::*;
use crate::service::{
    app_state::create_test_app_state,
    auth::{CreateLoginUser, PasswordLoginResult, ResetUserPassword},
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use cyder_database::test_support::v24_terminal as fixture;
use cyder_database::{
    TestDatabase, query_v2::v24::RequestQueryRepositoryV24, terminal_v24::TerminalStoreV24,
};
use serde_json::Value;
use tower::ServiceExt;

async fn get(router: &axum::Router, access: &str, path: &str) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1")
        .header(header::AUTHORIZATION, format!("Bearer {access}"))
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(axum::extract::connect_info::ConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 31100)),
        ));
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let status = response.status();
    let body = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}
#[tokio::test]
async fn phase1_history_personal_http_preserves_owner_mask_and_closed_details() {
    let db = TestDatabase::new_sqlite_default("phase2-history-personal-http.sqlite").await;
    let mode = cyder_domain::cost::accounting::AccountingMode::WalletAndCost;
    fixture::seed(&db, mode, true).await;
    fixture::seed_tools(&db, 3).await;
    let input = fixture::input_with_tools(24000, mode, 3);
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let owner_id = 7;
    let provider_credential_id = 3;
    TerminalStoreV24::persist(&db, input).await.unwrap();
    let old_mask = RequestQueryRepositoryV24::get_request(&db, request_id.clone())
        .await
        .unwrap()
        .display
        .api_key_mask;
    let at = chrono::Utc::now().timestamp_millis();
    db.execute_transactional_fixture_batch(format!("UPDATE api_key SET name='Current Personal Key',is_enabled=FALSE,revoked_at={at},revision=revision+1,updated_at={at} WHERE id=50; UPDATE api_key_credential SET revoked_at={at},api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL WHERE id=52; UPDATE provider_credential SET is_enabled=FALSE,deleted_at={at},revision=revision+1,updated_at={at},secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id={provider_credential_id};")).await.unwrap();
    let state = create_test_app_state(db.clone()).await;
    let revision = 0;
    let issued = state
        .auth()
        .reset_user_password(ResetUserPassword {
            user_id: owner_id,
            expected_credential_revision: revision,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(owner_session) = state
        .auth()
        .login_user_password(
            "127.0.0.1".parse().unwrap(),
            "native-terminal",
            issued.password.expose(),
        )
        .await
        .unwrap()
    else {
        panic!("fixture has no TOTP")
    };
    let stranger = state
        .auth()
        .create_user(CreateLoginUser {
            username: "history_stranger".into(),
            nickname: "History Stranger".into(),
            currency: Some(cyder_domain::credit::AccountCurrency::Usd),
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(other_session) = state
        .auth()
        .login_user_password(
            "127.0.0.1".parse().unwrap(),
            "history_stranger",
            stranger.password.expose(),
        )
        .await
        .unwrap()
    else {
        panic!("fixture has no TOTP")
    };
    let manager =
        serde_json::to_value(state.admin().request_record.get(&request_id).await.unwrap()).unwrap();
    assert_eq!(manager["api_key_name"], "Current Personal Key");
    assert_eq!(manager["api_key_mask"], old_mask);
    assert_eq!(
        manager["provider_credential_id"],
        provider_credential_id.to_string()
    );
    assert_eq!(manager["billing"]["rate_card_version_id"], "101");
    assert_eq!(manager["record_format_version"], 24);
    assert_eq!(manager["tools"].as_array().unwrap().len(), 3);
    assert_eq!(manager["totals"]["wallet_amount_picos"], "13");
    let facts = serde_json::to_value(
        state
            .admin()
            .request_record
            .diagnostics(&request_id)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(facts["record_format_version"], 24);
    let artifacts = serde_json::to_value(
        state
            .admin()
            .request_record
            .artifacts(&request_id)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(artifacts["record_format_version"], 24);

    let manager_router =
        crate::controller::request_record::create_request_record_router().with_state(state.clone());
    for (path, expected) in [
        (format!("/request-records/{request_id}"), StatusCode::OK),
        (
            format!("/request-records/{}", uuid::Uuid::new_v4()),
            StatusCode::NOT_FOUND,
        ),
        ("/request-evidence/runtime".to_owned(), StatusCode::OK),
    ] {
        let response = manager_router
            .clone()
            .oneshot(Request::builder().uri(&path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{path}");
        let body: Value = serde_json::from_slice(
            &to_bytes(response.into_body(), 2 * 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        if path == "/request-evidence/runtime" {
            assert_eq!(body["data"]["evidence_schema_version"], 24);
        } else if expected == StatusCode::OK {
            assert_eq!(body["data"]["api_key_mask"], old_mask);
            assert_eq!(
                body["data"]["provider_credential_id"],
                provider_credential_id.to_string()
            );
        }
    }
    let router = crate::controller::create_application_router(
        state.clone(),
        Arc::new(
            crate::ingress::client_identity::ClientIdentityResolver::new(
                &crate::config::CONFIG.client_identity,
            ),
        ),
    )
    .with_state(state.clone());
    let (status, body) = get(
        &router,
        &owner_session.access_token,
        &format!("/api/me/request-records/{request_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let summary = &body["data"]["summary"];
    assert_eq!(summary["key_name"], "Current Personal Key");
    assert_eq!(summary["key_mask"], old_mask);
    assert_eq!(
        body["data"]["billing"]["pricing"]["subtotal_after_picos"],
        "10"
    );
    assert_eq!(
        body["data"]["billing"]["tools"].as_array().unwrap().len(),
        3
    );
    assert_eq!(
        body["data"]["billing"]["tools"][2]["pricing"]["wallet_amount_picos"],
        "1"
    );
    assert_eq!(summary["consumption"]["amount"], "0.000000000013");
    fn assert_closed(value: &Value) {
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    assert!(
                        ![
                            "provider_credential_id",
                            "provider_credential_mask",
                            "provider_version_id",
                            "api_key_credential_id",
                            "secret_ciphertext",
                            "secret_nonce",
                            "upstream_model_name",
                            "actual_upstream_url",
                            "error_summary"
                        ]
                        .contains(&k.as_str()),
                        "unexpected personal field {k}"
                    );
                    assert_closed(v);
                }
            }
            Value::Array(values) => {
                for v in values {
                    assert_closed(v);
                }
            }
            _ => {}
        }
    }
    assert_closed(&body);
    let (status, body) = get(
        &router,
        &other_session.access_token,
        &format!("/api/me/request-records/{request_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let cursor = format!("{}:{}:{}", 120, 120, i64::MAX);
    let (status, page) = get(
        &router,
        &owner_session.access_token,
        &format!("/api/me/request-records?cursor={cursor}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"]["total"], 1);
    assert_eq!(page["data"]["items"][0]["key_mask"], old_mask);
    assert_closed(&page);
    let (status, page) = get(
        &router,
        &other_session.access_token,
        &format!("/api/me/request-records?api_key_id=50&cursor={cursor}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"]["total"], 0);
    let (status, body) = get(
        &router,
        &owner_session.access_token,
        &format!("/api/me/request-records/{}", uuid::Uuid::new_v4()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    state.shutdown_persistence().await;
    db.runtime().close_and_drain().await;
}
