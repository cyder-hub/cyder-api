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
    user::{ExpectedUserRevisions, UserRole},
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

use cyder_database::operations::*;
use cyder_domain::operations::*;
#[tokio::test]
async fn sqlite_production_operations_permissions_cas_safe_dto_and_durable_tests() {
    run(false).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_production_operations_permissions_cas_safe_dto_and_durable_tests() {
    run(true).await;
}
async fn run(postgres: bool) {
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
    let url = if postgres {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
        cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
        cyder_database::TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            cyder_database::test_support::phase2_source28_postgres::DATABASE,
            "postgres",
        );
        url
    } else {
        db_path.to_string_lossy().into_owned()
    };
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
    use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Fx;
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
    let _admin_id = body["data"]["subject"]["user_id"].as_i64().unwrap();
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
    let (_, manager) = &accounts[0];
    let (_, user) = &accounts[1];

    let paths = [
        ("GET", "/operations/settings"),
        ("PUT", "/operations/settings"),
        ("POST", "/operations/settings/test"),
        ("GET", "/operations/events"),
        ("GET", "/operations/events/1"),
        ("GET", "/operations/deliveries"),
        ("GET", "/operations/deliveries/1"),
        ("POST", "/operations/events/1/silence"),
        ("POST", "/operations/events/1/unsilence"),
        ("POST", "/operations/events/1/resend"),
    ];
    for (method, path) in paths {
        let path = format!("/api/admin{path}");
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        assert_eq!(
            send(
                &router,
                request(method.clone(), &path, Some(user), Some(json!({})))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(
                &router,
                request(method.clone(), &path, None, Some(json!({})))
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        let status = send(
            &router,
            request(method, &path, Some(manager), Some(json!({}))),
        )
        .await
        .0;
        if path.contains("settings") {
            assert_eq!(status, StatusCode::FORBIDDEN);
        } else {
            assert_ne!(status, StatusCode::FORBIDDEN);
        }
    }
    let (status, body) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/operations/settings",
            Some(&admin),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["revision"], 1);
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/operations/settings/test",
            Some(&admin),
            Some(json!({"expected_revision":1,"request_id":"1000"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["symbol"], "NOTIFICATION_NOT_ADMITTED");
    assert_eq!(body["data"]["admissions"][0]["reason"], "UNCONFIGURED");
    let update = json!({"expected_revision":1,"webhook_enabled":true,"webhook_url":{"action":"REPLACE","value":"https://127.0.0.1:9/PRIVATE_WEBHOOK_TOKEN"},"webhook_signing_key":{"action":"REPLACE","value":"PRIVATE_SIGNING_KEY_01234567890123456789"},"smtp":{"enabled":true,"host":"127.0.0.1","port":9,"security":"SMTPS","sender":"PRIVATE_sender@example.invalid","recipients":["PRIVATE_a@example.invalid","PRIVATE_b@example.invalid"]},"smtp_username":{"action":"REPLACE","value":"PRIVATE_SMTP_USERNAME"},"smtp_password":{"action":"REPLACE","value":"PRIVATE_SMTP_PASSWORD"},"rules":[{"kind":"CREDENTIAL_AUTHENTICATION","scope":{"type":"CREDENTIAL","credential_id":"9223372036854775700"},"enabled":false,"parameters":{"type":"AUTHENTICATION","window_ms":300000,"min_failures":3},"repeat_interval_ms":1800000}]});
    let (status, body) = send(
        &router,
        request(
            Method::PUT,
            "/api/admin/operations/settings",
            Some(&admin),
            Some(update.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["revision"], 2);
    assert_eq!(
        body["data"]["rules"][0]["scope"]["credential_id"],
        "9223372036854775700"
    );
    for enabled in [false, true] {
        let mut retired = update.clone();
        retired["expected_revision"] = json!(2);
        retired["rules"] = json!([{"kind":"COST_COMPLETENESS","scope":{"type":"COST_GAP","category":"MISSING_FX"},"enabled":enabled,"parameters":{"type":"COST","observation_ms":900000,"min_requests":1},"repeat_interval_ms":1800000}]);
        let (status, body) = send(
            &router,
            request(
                Method::PUT,
                "/api/admin/operations/settings",
                Some(&admin),
                Some(retired),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "new retired rule must be rejected: {body}"
        );
    }
    let (_, unchanged) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/operations/settings",
            Some(&admin),
            None,
        ),
    )
    .await;
    assert_eq!(unchanged["data"]["revision"], 2);
    assert!(
        unchanged["data"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["scope"]["category"] != "MISSING_FX")
    );
    let mut invalid_scope = update.clone();
    invalid_scope["expected_revision"] = json!(2);
    invalid_scope["rules"][0]["scope"]["credential_id"] = json!("9223372036854775808");
    assert_eq!(
        send(
            &router,
            request(
                Method::PUT,
                "/api/admin/operations/settings",
                Some(&admin),
                Some(invalid_scope)
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for secret in [
        "PRIVATE_WEBHOOK_TOKEN",
        "PRIVATE_SIGNING_KEY",
        "PRIVATE_SMTP_USERNAME",
        "PRIVATE_SMTP_PASSWORD",
    ] {
        assert!(!body.to_string().contains(secret));
    }
    let (status, body) = send(
        &router,
        request(
            Method::PUT,
            "/api/admin/operations/settings",
            Some(&admin),
            Some(update),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["symbol"], "OPERATIONS_REVISION_CONFLICT");
    for body in [
        json!({"expected_revision":2,"request_id":"1001","destination":"https://evil.invalid"}),
        json!({"expected_revision":2,"request_id":"1001","body":"PRIVATE_ATTACK_BODY"}),
        json!({"expected_revision":2,"request_id":"0"}),
    ] {
        let (status, reply) = send(
            &router,
            request(
                Method::POST,
                "/api/admin/operations/settings/test",
                Some(&admin),
                Some(body),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!reply.to_string().contains("PRIVATE_ATTACK"));
    }
    let command = json!({"expected_revision":2,"request_id":"1001"});
    let (first, second) = tokio::join!(
        send(
            &router,
            request(
                Method::POST,
                "/api/admin/operations/settings/test",
                Some(&admin),
                Some(command.clone())
            )
        ),
        send(
            &router,
            request(
                Method::POST,
                "/api/admin/operations/settings/test",
                Some(&admin),
                Some(command)
            )
        )
    );
    for result in [&first, &second] {
        assert_eq!(result.0, StatusCode::OK, "{}", result.1);
        assert_eq!(result.1["data"]["admissions"].as_array().unwrap().len(), 3);
    }
    assert_ne!(first.1["data"]["replayed"], second.1["data"]["replayed"]);
    assert_eq!(
        first.1["data"]["admissions"],
        second.1["data"]["admissions"]
    );
    assert_eq!(
        OperationsRepository::queue(&database)
            .await
            .unwrap()
            .pending,
        3
    );
    let now = chrono::Utc::now().timestamp_millis();
    let mut event_ids = Vec::new();
    for index in 0..101_i64 {
        let eid = EventId::new(900000 + index).unwrap();
        let at = now - 200 + index;
        let event = OperationsEvent::active(
            eid,
            EventKey {
                rule: RuleKind::CredentialAuthentication,
                scope: EventScope::Credential {
                    credential_id: 700000 + index,
                },
            },
            EventEvidence {
                affected_count: 3,
                window_start_ms: at - 10,
                window_end_ms: at,
                sample_requests: vec![],
            },
            false,
            at,
        )
        .unwrap();
        OperationsRepository::apply_event(&database, event, None, vec![], None, at)
            .await
            .unwrap();
        OperationsRepository::admit(
            &database,
            NotificationRequest {
                id: NotificationId::new(800000 + index).unwrap(),
                key: NotificationDedupKey {
                    subject: NotificationSubject::Event {
                        id: eid,
                        version: EventVersion::new(1).unwrap(),
                    },
                    phase: NotificationPhase::First,
                    destination: NotificationDestination::Webhook {},
                    settings_revision: SettingsRevision::new(2).unwrap(),
                    sequence: NotificationSequence::new(1).unwrap(),
                },
            },
            at,
        )
        .await
        .unwrap();
        event_ids.push(eid);
    }
    for base in ["events", "deliveries"] {
        let path = format!("/api/admin/operations/{base}");
        let (status, body) = send(&router, request(Method::GET, &path, Some(manager), None)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["items"].as_array().unwrap().len(), 50);
        assert!(body["data"]["next_cursor"].is_string());
        for item in body["data"]["items"].as_array().unwrap() {
            assert!(item["id"].is_string());
        }
        let cursor = body["data"]["next_cursor"].as_str().unwrap();
        let (_, next) = send(
            &router,
            request(
                Method::GET,
                &format!("{path}?cursor={cursor}&limit=100"),
                Some(manager),
                None,
            ),
        )
        .await;
        assert!(!next["data"]["items"].as_array().unwrap().is_empty());
        let (_, max) = send(
            &router,
            request(
                Method::GET,
                &format!("{path}?limit=100"),
                Some(manager),
                None,
            ),
        )
        .await;
        assert_eq!(max["data"]["items"].as_array().unwrap().len(), 100);
        for suffix in [
            "limit=0",
            "limit=101",
            "cursor=1:0",
            "cursor=1:2:3",
            "recipient=PRIVATE_leak@example.invalid",
        ] {
            let (status, body) = send(
                &router,
                request(
                    Method::GET,
                    &format!("{path}?{suffix}"),
                    Some(manager),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(!body.to_string().contains("PRIVATE"));
        }
        assert_eq!(
            send(&router, request(Method::HEAD, &path, Some(manager), None))
                .await
                .0,
            StatusCode::OK
        );
    }
    let (status,filtered)=send(&router,request(Method::GET,"/api/admin/operations/events?rule=CREDENTIAL_AUTHENTICATION&lifecycle=ACTIVE&limit=100",Some(manager),None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["data"]["items"].as_array().unwrap().len(), 100);
    let (_, empty) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/operations/events?rule=OWNER_FAILURE",
            Some(manager),
            None,
        ),
    )
    .await;
    assert!(empty["data"]["items"].as_array().unwrap().is_empty());
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/admin/operations/events?rule=INVENTED",
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let eid = event_ids[0].get();
    let event_path = format!("/api/admin/operations/events/{eid}");
    let (_, event) = send(
        &router,
        request(Method::GET, &event_path, Some(manager), None),
    )
    .await;
    assert_eq!(event["data"]["row_revision"], 1);
    assert!(event["data"]["scope"]["credential_id"].is_string());
    assert!(event["data"].get("tracker").is_none());
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            &format!("{event_path}/silence"),
            Some(manager),
            Some(json!({"expected_revision":1,"until_ms":now+60000,"reason":"INVESTIGATION"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["event"]["row_revision"], 2);
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            &format!("{event_path}/silence"),
            Some(manager),
            Some(json!({"expected_revision":1,"until_ms":now+60000,"reason":"INVESTIGATION"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["symbol"], "OPERATIONS_REVISION_CONFLICT");
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            &format!("{event_path}/resend"),
            Some(manager),
            Some(json!({"expected_revision":2,"reason":"RECEIVER_REPAIR"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["event"]["row_revision"], 3);
    for admission in body["data"]["admissions"].as_array().unwrap() {
        assert_eq!(admission["reason"], "SILENCED");
        assert_eq!(admission["queued"], false);
    }
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            &format!("{event_path}/unsilence"),
            Some(manager),
            Some(json!({"expected_revision":3})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["event"]["row_revision"], 4);
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            &format!("{event_path}/resend"),
            Some(manager),
            Some(json!({"expected_revision":4,"reason":"RECEIVER_REPAIR"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["event"]["row_revision"], 5);
    assert!(
        body["data"]["admissions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["queued"] == true)
    );
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                &format!("{event_path}/resend"),
                Some(manager),
                Some(json!({"expected_revision":4,"reason":"RECEIVER_REPAIR"}))
            )
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(send(&router,request(Method::POST,&format!("{event_path}/resend"),Some(manager),Some(json!({"expected_revision":5,"reason":"RECEIVER_REPAIR","recipient":"PRIVATE_evil@example.invalid"})))).await.0,StatusCode::BAD_REQUEST);
    for base in ["events", "deliveries"] {
        assert_eq!(
            send(
                &router,
                request(
                    Method::GET,
                    &format!("/api/admin/operations/{base}/999999999999"),
                    Some(manager),
                    None
                )
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    // Use the repository's real claim/result contract without external I/O.
    let claimed = OperationsRepository::claim(&database, AttemptId::new(990001).unwrap(), now)
        .await
        .unwrap()
        .unwrap();
    let result = DeliveryResult {
        outcome: DeliveryOutcome::Accepted,
        code: DeliveryCode::Accepted,
        http_status: Some(204),
        smtp_status: None,
        retry_after_ms: None,
    };
    OperationsRepository::finish_result_with_budget(
        &database,
        claimed.job.id(),
        claimed.attempt_id,
        result,
        now + 1,
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    let (status, detail) = send(
        &router,
        request(
            Method::GET,
            &format!(
                "/api/admin/operations/deliveries/{}",
                claimed.job.id().get()
            ),
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["data"]["state"], "ACCEPTED");
    assert_eq!(detail["data"]["attempts"][0]["result"]["http_status"], 204);
    assert_eq!(detail["data"]["attempts"][0]["result"]["code"], "ACCEPTED");
    let mut detail_ids = first.1["data"]["admissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["notification_id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    detail_ids.push(claimed.job.id().get().to_string());
    for id in detail_ids {
        let (status, body) = send(
            &router,
            request(
                Method::GET,
                &format!("/api/admin/operations/deliveries/{id}"),
                Some(manager),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body.to_string().contains("PRIVATE"));
        assert!(body["data"].get("destination").is_none());
        assert!(body["data"].get("lease_token").is_none());
    }
    let (_, body) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/admin/operations/deliveries?event_id={eid}"),
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(body["data"]["items"].as_array().unwrap().len(), 7);
    assert!(!body.to_string().contains("PRIVATE"));
    let (_, audit) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/operation-records?limit=100",
            Some(&admin),
            None,
        ),
    )
    .await;
    let text = audit.to_string();
    assert!(!text.contains("PRIVATE"));
    for kind in [
        "NOTIFICATION_SETTINGS_UPDATE",
        "NOTIFICATION_TEST",
        "OPERATIONS_EVENT_SILENCE",
        "OPERATIONS_EVENT_UNSILENCE",
        "OPERATIONS_EVENT_RESEND",
    ] {
        assert!(text.contains(kind), "{kind}: {audit}");
    }
    let before = OperationsRepository::queue(&database).await.unwrap();
    state.notify_external_shutdown();
    let (status, body) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/operations/settings/test",
            Some(&admin),
            Some(json!({"expected_revision":2,"request_id":"9999"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["symbol"], "OPERATIONS_UNAVAILABLE");
    assert_eq!(
        OperationsRepository::queue(&database).await.unwrap(),
        before
    );
    state.shutdown_persistence().await;
}
