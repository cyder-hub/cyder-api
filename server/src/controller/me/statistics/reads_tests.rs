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
    statistics::{StatisticsIngestOutcome, StatisticsRepository},
    terminal_v19::TerminalRequestInputV19,
    terminal_v20::{TerminalRequestInputV20, TerminalStoreV20},
    user::{CreateUserKeyInput, UserKeyRepository, UserKeySnapshot},
};
use cyder_domain::{
    credit::AccountCurrency,
    enums::{DownstreamProtocol, RequestOperation},
    request_evidence::{
        RequestRecordId,
        v17::{
            EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
            RequestRecordV17,
        },
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    usage::v2::RequestUsageFact,
    user::UserIdentity,
};
use serde_json::json;
use std::time::Duration;

async fn cancelled(
    database: &TestDatabase,
    owner: &SelfSubject,
    key: &UserKeySnapshot,
    received_at: i64,
) {
    let record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: RequestRecordId::parse(uuid::Uuid::new_v4().to_string()).unwrap(),
        api_key_id: key.id,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        execution: None,
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Cancelled,
            stage: EvidenceTerminalStageV17::PreDispatch,
            downstream_formed: false,
        },
    })
    .unwrap();
    let graph_input = EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    };
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(owner.user_id(), owner.view().username).unwrap(),
        graph: graph_input.clone(),
    })
    .unwrap();
    let graph = TerminalRequestInputV19 {
        record_id: database.runtime().id_generator().generate_id(),
        api_key_version_id: key.current_version_id,
        api_key_credential_id: key.credential_id,
        client_request_id: None,
        client_ip: Some("127.0.0.1".into()),
        logical_model_id: None,
        logical_model_version_id: None,
        requested_model_name: "unidentified-call".into(),
        base_requested_model_name: Some("unidentified-call".into()),
        resolved_patch_suffix: None,
        requested_model_namespace: "PHYSICAL".into(),
        requested_model_variant: "BASE".into(),
        visibility: "not_visible".into(),
        upstream_outcome: "NOT_DISPATCHED".into(),
        actual_response_mode: "NOT_FORMED".into(),
        error_code: Some("REQUEST_CANCELLED".into()),
        received_at,
        persisted_at: received_at + 1,
        total_duration_ms: 1,
        upstream_request_sent_after_ms: None,
        first_response_body_after_ms: None,
        first_token_after_ms: None,
        upstream_request_sent_at: None,
        upstream_response_headers_after_ms: None,
        upstream_first_body_chunk_after_ms: None,
        max_upstream_response_idle_ms: None,
        downstream_route_id: "openai.chat".into(),
        upstream_http_status: None,
        downstream_http_status: None,
        error_http_status: None,
        timeout_phase: None,
        retry_after_seconds: None,
        error_summary: Some("SECRET_UPSTREAM_FAILURE".into()),
        error_summary_truncated: Some(false),
        error_summary_original_bytes: Some(23),
        channel: None,
        diagnostic_context: None,
        billing_profiles: vec![],
        envelope: EvidenceEnvelopeV19::try_new(graph_input).unwrap(),
    };
    TerminalStoreV20::persist(
        database,
        TerminalRequestInputV20 {
            graph,
            envelope,
            sensitive_content_summary: None,
        },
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
    assert_eq!(initial.1["data"]["projection"]["coverage_complete"], false);
    assert!(initial.1["data"]["totals"]["wallet"]["complete_debit_picos"].is_null());
    for _ in 0..5 {
        StatisticsRepository::scan_rebuild_batch(database, 500, at + 100)
            .await
            .unwrap();
        for item in StatisticsRepository::pending_items(database, 500)
            .await
            .unwrap()
        {
            assert_ne!(
                StatisticsRepository::ingest_pending_item(database, &item, at + 100)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Pending
            );
        }
        StatisticsRepository::complete_rebuild_if_drained(database, at + 100)
            .await
            .unwrap();
    }
    state.metrics().start_statistics_rebuild().await.unwrap();
    for _ in 0..5 {
        state.metrics().tick_statistics_worker().await;
    }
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
        assert_eq!(view["totals"]["requests"]["total"], 1);
        assert_eq!(view["totals"]["requests"]["failed"], 1);
        assert_eq!(view["totals"]["requests"]["cancelled"], 1);
        assert_eq!(
            view["totals"]["wallet"]["currency"],
            if subject.user_id() == users[0].1.user_id() {
                "USD"
            } else {
                "CNY"
            }
        );
        assert_eq!(view["totals"]["wallet"]["state"], "UNKNOWN");
        assert_eq!(view["totals"]["wallet"]["unknown_requests"], 1);
        assert_eq!(view["physical"]["items"][0]["kind"], "UNKNOWN");
        assert_eq!(view["logical"]["items"][0]["kind"], "UNKNOWN");
        assert_eq!(view["projection"]["coverage_complete"], true);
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
        assert_eq!(empty.1["data"]["totals"]["requests"]["total"], 0);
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
            "logout must be checked before a warm cache"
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
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_statistics_apis_bind_current_sessions_and_safe_facts() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL test URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_pre1_self_statistics_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    verify(&database).await;
}
