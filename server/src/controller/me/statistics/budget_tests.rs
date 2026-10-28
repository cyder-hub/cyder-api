use super::*;
use crate::{
    config::CONFIG,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        auth::{CreateLoginUser, PasswordLoginResult},
        bootstrap::TestAppStateBuilder,
        metrics::QueryReadTestGate,
    },
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, header},
};
use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::credit::AccountCurrency;
use serde_json::{Value, json};
use std::{net::SocketAddr, time::Duration};
use tower::ServiceExt;

pub(super) fn request(
    method: Method,
    path: &str,
    access: &str,
    payload: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1")
        .header(header::AUTHORIZATION, format!("Bearer {access}"));
    let body = if let Some(payload) = payload {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(payload.to_string())
    } else {
        Body::empty()
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31100))));
    request
}

pub(super) async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let data = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&data).unwrap_or(Value::Null))
}

async fn wait_state(state: &AppState, expected: (usize, usize)) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while state.metrics().statistics_query_test_snapshot() != expected {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "query read admission {:?}, expected {expected:?}",
            state.metrics().statistics_query_test_snapshot()
        )
    });
}

#[tokio::test]
async fn actual_manager_usage_personal_usage_and_context_share_one_bounded_owner_budget() {
    let database = TestDatabase::new_sqlite_default("personal-statistics-api-budget.sqlite").await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let state = Arc::new(
        TestAppStateBuilder::new(database.clone())
            .query_read_config(crate::config::QueryReadConfig { timeout_seconds: 3 })
            .build()
            .await,
    );
    let admin = state
        .auth()
        .bootstrap_admin("statistics budget admin password 123")
        .await
        .unwrap();
    let mut users = Vec::new();
    for name in ["statistics_budget_a", "statistics_budget_b"] {
        let issued = state
            .auth()
            .create_user(CreateLoginUser {
                username: name.into(),
                nickname: name.into(),
                currency: Some(AccountCurrency::Usd),
                opening_balance_micros: 0,
            })
            .await
            .unwrap();
        let PasswordLoginResult::Authenticated(tokens) = state
            .auth()
            .login_user_password("127.0.0.1".parse().unwrap(), name, issued.password.expose())
            .await
            .unwrap()
        else {
            panic!("fixture User is unbound");
        };
        users.push(tokens.access_token);
    }
    let router = crate::controller::create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));
    let gate = QueryReadTestGate::new();
    state
        .metrics()
        .set_statistics_query_test_gate(Some(Arc::clone(&gate)));
    let mut pending = Vec::new();
    let anchor = chrono::Utc::now().timestamp_millis() / 1000 * 1000;
    let chunk = json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":anchor});
    for index in 0..128 {
        let router = router.clone();
        let access = if index == 0 {
            admin.access_token.clone()
        } else {
            users[index % 2].clone()
        };
        let request = match index {
            0 => request(
                Method::POST,
                "/api/admin/statistics/usage",
                &access,
                Some(json!({"range":{"start_ms":0,"end_ms":300000}})),
            ),
            1 => request(
                Method::POST,
                "/api/me/statistics/current",
                &access,
                Some(chunk.clone()),
            ),
            2 => request(Method::GET, "/api/me/statistics/today", &access, None),
            3 => request(Method::GET, "/api/me/statistics/lifetime", &access, None),
            4 => request(
                Method::POST,
                "/api/me/statistics/previous",
                &access,
                Some(chunk.clone()),
            ),
            5 | 127 => request(
                Method::POST,
                "/api/me/statistics/models",
                &access,
                Some(chunk.clone()),
            ),
            _ if index % 2 == 0 => request(
                Method::GET,
                &format!("/api/me/statistics/context?kind=API_KEY&limit=1&offset={index}"),
                &access,
                None,
            ),
            _ => request(
                Method::POST,
                "/api/me/statistics/current",
                &access,
                Some(chunk.clone()),
            ),
        };
        pending.push(tokio::spawn(async move { send(&router, request).await }));
        if index == 1 {
            let entered = tokio::time::timeout(Duration::from_secs(1), async {
                while gate.entered() != 2 {
                    tokio::task::yield_now().await;
                }
            })
            .await;
            if entered.is_err() {
                eprintln!(
                    "entered={},admission={:?}",
                    gate.entered(),
                    state.metrics().statistics_query_test_snapshot()
                );
                for task in pending {
                    if task.is_finished() {
                        eprintln!("initial response={:?}", task.await.unwrap());
                    } else {
                        task.abort();
                    }
                }
                gate.release();
                panic!("initial requests failed to enter shared budget");
            }
        }
        // Auth itself uses the bounded database admission queue. Stage small
        // batches so this test reaches the read admission limit without overflowing
        // the independent authentication/database queue first.
        if index > 1 && (index + 1) % 8 == 0 {
            wait_state(&state, (index + 1, 2)).await;
        }
    }
    wait_state(&state, (128, 2)).await;
    let busy = send(
        &router,
        request(
            Method::GET,
            "/api/me/statistics/context?offset=129",
            &users[0],
            None,
        ),
    )
    .await;
    assert_eq!(busy.0, StatusCode::SERVICE_UNAVAILABLE, "{busy:?}");
    assert_eq!(busy.1["code"], 1426);
    assert_eq!(busy.1["error"]["reason"], "BUSY");
    assert_eq!(
        busy.1["error"]["actions"],
        serde_json::json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"])
    );
    assert_eq!(gate.entered(), 2);
    let resolved = send(
        &router,
        request(
            Method::POST,
            "/api/me/statistics/resolve",
            &users[0],
            Some(json!({})),
        ),
    )
    .await;
    assert_eq!(
        resolved.0,
        StatusCode::OK,
        "pure planning still works while all fact-read permits are held"
    );
    assert_eq!(gate.entered(), 2);
    let busy_block = send(
        &router,
        request(Method::GET, "/api/me/statistics/today", &users[0], None),
    )
    .await;
    assert_eq!(busy_block.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(busy_block.1["code"], 1426);
    // Rejected authentication and owner inputs never reach query admission even when
    // it is full. Cancelling queued calls frees their admission immediately.
    let invalid = send(
        &router,
        request(
            Method::POST,
            "/api/me/statistics/current",
            &users[0],
            Some(json!({"owner":"other"})),
        ),
    )
    .await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST);
    let unauthenticated = send(
        &router,
        request(Method::GET, "/api/me/statistics/context", "invalid", None),
    )
    .await;
    assert_eq!(unauthenticated.0, StatusCode::UNAUTHORIZED);
    for _ in 0..2 {
        let last = pending.pop().unwrap();
        last.abort();
        assert!(last.await.is_err());
    }
    wait_state(&state, (126, 2)).await;
    let mut timed_out = 0;
    for task in pending {
        let (status, body) = task.await.unwrap();
        assert!(status.is_server_error(), "{status}/{body}");
        if body["code"] == 1427 {
            timed_out += 1;
            assert_eq!(body["error"]["reason"], "TIMEOUT");
            assert_eq!(
                body["error"]["actions"],
                serde_json::json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"])
            );
        }
        if body["code"] != 1003 {
            assert!(
                body["code"] == 1427 || status == StatusCode::INTERNAL_SERVER_ERROR,
                "{body}"
            );
        }
    }
    assert!(timed_out > 0, "actual timeout responses must be observed");
    wait_state(&state, (0, 0)).await;
    assert!(
        (2..=126).contains(&gate.entered()),
        "each independent live caller may enter the pre-SQL test gate; expired callers never run its data fetch"
    );
    state.metrics().set_statistics_query_test_gate(None);
    gate.release();
    wait_state(&state, (0, 0)).await;
    let retry = send(
        &router,
        request(
            Method::POST,
            "/api/me/statistics/current",
            &users[0],
            Some(chunk.clone()),
        ),
    )
    .await;
    assert_eq!(retry.0, StatusCode::OK, "{retry:?}");
    assert_eq!(
        retry.1["data"]["summary"]["wallet"]["complete_debit_picos"], "0",
        "a complete empty fact query has a known zero wallet debit"
    );
    state.shutdown_persistence().await;
    database.runtime().close_and_drain().await;
}
