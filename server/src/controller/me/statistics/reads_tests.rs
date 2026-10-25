use super::budget_tests::{request, send};
use super::*;
use crate::{
    config::CONFIG,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        app_state::create_test_app_state,
        auth::{CreateLoginUser, PasswordLoginResult},
        self_account::SelfSubject,
    },
};
use axum::http::Method;
use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    startup::StartupDatabaseConnection,
    statistics::StatisticsRepository,
    user::{CreateUserKeyInput, UserKeyRepository, UserKeySnapshot},
};
use cyder_domain::credit::AccountCurrency;
use serde_json::json;
use std::time::Duration;

async fn cancelled(
    database: &TestDatabase,
    owner: &SelfSubject,
    key: &UserKeySnapshot,
    received_at: i64,
) {
    assert_eq!(owner.user_id(), key.user_id);
    cyder_database::terminal_v23::TerminalStoreV23::persist(
        database,
        crate::current_statistics_fixture::cancelled(database, key, received_at),
    )
    .await
    .unwrap();
}

async fn verify(database: &TestDatabase) {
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
    let state = create_test_app_state(database.clone()).await;
    state
        .auth()
        .bootstrap_admin("personal statistics admin password 123")
        .await
        .unwrap();
    let mut users = Vec::new();
    for (name, currency) in [
        ("statistics_reader_a", AccountCurrency::Usd),
        ("statistics_reader_b", AccountCurrency::Cny),
    ] {
        let issued = state
            .auth()
            .create_user(CreateLoginUser {
                username: name.into(),
                nickname: name.into(),
                currency: Some(currency),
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
            panic!("unbound fixture");
        };
        let subject = state
            .self_account()
            .subject(&tokens.access_token)
            .await
            .unwrap();
        let key = UserKeyRepository::issue(
            database,
            CreateUserKeyInput {
                user_id: subject.user_id(),
                name: format!("retained-{name}"),
                description: None,
                is_enabled: true,
                expires_at: None,
                created_at: chrono::Utc::now().timestamp_millis() - 10000,
            },
            &ApiKeyIssuance::new(
                database.runtime().id_generator().generate_id(),
                &format!("fake-key-{name}"),
                None,
            ),
        )
        .await
        .unwrap();
        users.push((tokens.access_token, subject, key));
    }
    let at = chrono::Utc::now().timestamp_millis() - 5000;
    cancelled(database, &users[0].1, &users[0].2, at).await;
    cancelled(database, &users[1].1, &users[1].2, at).await;
    let router = crate::controller::create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));
    let initial = send(
        &router,
        request(
            Method::POST,
            "/api/me/statistics/usage",
            &users[0].0,
            Some(json!({"preset":"LAST_SEVEN_DAYS"})),
        ),
    )
    .await;
    assert_eq!(initial.0, StatusCode::OK, "{initial:?}");
    assert_eq!(initial.1["data"]["query_complete"], true);
    assert_eq!(
        initial.1["data"]["totals"]["wallet"]["complete_debit_picos"],
        "0"
    );
    for (access, subject, key) in &users {
        let response = send(
            &router,
            request(
                Method::POST,
                "/api/me/statistics/usage",
                access,
                Some(json!({"preset":"LAST_SEVEN_DAYS"})),
            ),
        )
        .await;
        assert_eq!(response.0, StatusCode::OK, "{response:?}");
        let view = &response.1["data"];
        assert_eq!(view["totals"]["requests"]["total"], "1");
        assert_eq!(view["totals"]["requests"]["failed"], "1");
        assert_eq!(view["totals"]["requests"]["cancelled"], "1");
        assert_eq!(
            view["totals"]["wallet"]["currency"],
            if subject.user_id() == users[0].1.user_id() {
                "USD"
            } else {
                "CNY"
            }
        );
        assert_eq!(view["totals"]["wallet"]["state"], "KNOWN");
        assert_eq!(view["totals"]["wallet"]["unknown_requests"], "0");
        assert_eq!(view["physical"]["items"][0]["kind"], "UNKNOWN");
        assert_eq!(view["logical"]["items"][0]["kind"], "UNKNOWN");
        assert_eq!(view["query_complete"], true);
        for forbidden in [
            "credential_epoch",
            "cursor_received_at",
            "upper_request_record_id",
            "rebuild_status",
            "SECRET_",
            "cost_fact",
            "valuation",
            "statistics_reader_",
        ] {
            assert!(!view.to_string().contains(forbidden), "{forbidden}: {view}");
        }
        let context = send(
            &router,
            request(
                Method::GET,
                "/api/me/statistics/context?kind=API_KEY&preset=LAST_SEVEN_DAYS",
                access,
                None,
            ),
        )
        .await;
        assert_eq!(context.0, StatusCode::OK, "{context:?}");
        assert_eq!(
            context.1["data"]["options"]["items"][0]["id"],
            key.id.to_string()
        );
        assert_eq!(context.1["data"]["options"]["total"], 1);
        assert_eq!(context.1["data"]["options"]["limit"], 20);
        assert_eq!(context.1["data"]["presets"].as_array().unwrap().len(), 6);
        let other = if subject.user_id() == users[0].1.user_id() {
            users[1].2.id
        } else {
            users[0].2.id
        };
        let empty = send(
            &router,
            request(
                Method::POST,
                "/api/me/statistics/usage",
                access,
                Some(
                    json!({"preset":"LAST_SEVEN_DAYS","filters":{"api_key_id":other.to_string()}}),
                ),
            ),
        )
        .await;
        assert_eq!(empty.0, StatusCode::OK, "{empty:?}");
        assert_eq!(empty.1["data"]["totals"]["requests"]["total"], "0");
    }
    for bad in [
        json!({"user_id":users[1].1.user_id()}),
        json!({"preset":"THIS_WEEK"}),
        json!({"filters":{"model":{"kind":"PHYSICAL","id":0}}}),
        json!({"physical_page":{"limit":101}}),
        json!({"cost":true}),
        json!({"range":{"start_ms":0,"end_ms":1000}}),
    ] {
        let response = send(
            &router,
            request(
                Method::POST,
                "/api/me/statistics/usage",
                &users[0].0,
                Some(bad),
            ),
        )
        .await;
        assert_eq!(response.0, StatusCode::BAD_REQUEST, "{response:?}");
    }
    for query in [
        "user_id=1",
        "limit=101",
        "kind=PROVIDER",
        "preset=THIS_WEEK",
        "timezone=UTC",
    ] {
        assert_eq!(
            send(
                &router,
                request(
                    Method::GET,
                    &format!("/api/me/statistics/context?{query}"),
                    &users[0].0,
                    None
                )
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    state.auth().logout(&users[0].0).await.unwrap();
    for (method, path, body) in [
        (
            Method::POST,
            "/api/me/statistics/usage",
            Some(json!({"preset":"LAST_SEVEN_DAYS"})),
        ),
        (
            Method::GET,
            "/api/me/statistics/context?kind=API_KEY&preset=LAST_SEVEN_DAYS",
            None,
        ),
    ] {
        assert_eq!(
            send(&router, request(method, path, &users[0].0, body))
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "logout must be checked before read admission"
        );
    }
    state.shutdown_persistence().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_statistics_apis_bind_current_sessions_and_safe_facts() {
    let database = TestDatabase::new_sqlite_default("personal-statistics-api-read.sqlite").await;
    verify(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test"]
async fn postgres17_personal_statistics_apis_bind_current_sessions_and_safe_facts() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL test URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    verify(&database).await;
}
