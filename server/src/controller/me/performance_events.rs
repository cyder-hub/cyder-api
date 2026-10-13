use super::*;
use crate::service::performance_log::client::{
    CLIENT_BODY_BYTES, ClientAdmissionError, ClientBatch,
};
use axum::http::StatusCode;

async fn upload(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    payload: Result<Json<ClientBatch>, JsonRejection>,
) -> Response {
    if uri.query().is_some() {
        return invalid_request();
    }
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    let batch = match payload {
        Ok(Json(batch)) => batch,
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return no_store(StatusCode::PAYLOAD_TOO_LARGE.into_response());
        }
        Err(_) => return invalid_request(),
    };
    match state
        .performance_log()
        .ingest_client(subject.user_id(), subject.session_id(), batch)
    {
        Ok(receipt) => no_store(HttpResult::new(receipt).into_response()),
        Err(ClientAdmissionError::Invalid) => invalid_request(),
        Err(ClientAdmissionError::Busy) => no_store(StatusCode::TOO_MANY_REQUESTS.into_response()),
    }
}

pub(super) fn router() -> StateRouter {
    create_state_router()
        .route("/me/performance-events", post(upload))
        .layer(DefaultBodyLimit::max(CLIENT_BODY_BYTES))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::CONFIG,
        controller::create_application_router,
        ingress::client_identity::ClientIdentityResolver,
        service::{
            auth::{CreateLoginUser, PasswordLoginResult},
            bootstrap::TestAppStateBuilder,
            performance_log::tests::events,
        },
    };
    use axum::{
        Router,
        body::{Body, to_bytes},
        extract::connect_info::ConnectInfo,
        http::{Method, Request, header},
    };
    use cyder_database::{
        TestDatabase,
        startup::StartupDatabaseConnection,
        user_auth::{UserAuthRepository, UserSecurityMutationInput},
    };
    use cyder_domain::{
        credit::AccountCurrency,
        user::{ExpectedUserRevisions, UserRole},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;
    use uuid::Uuid;

    fn request(path: &str, token: &str, payload: Value) -> Request<Body> {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::ORIGIN, "http://127.0.0.1:29528")
            .header("sec-fetch-site", "same-origin")
            .header("x-cyder-auth", "1")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(std::net::SocketAddr::from((
                [127, 0, 0, 1],
                31100,
            ))));
        request
    }
    async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value) {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    fn batch(id: Uuid) -> Value {
        json!({"events":[{"kind":"HTTP","operation":"SELF_STATISTICS","correlation_id":id,
            "outcome":"SUCCESS","duration_us":1000,"stages":[]}],"dropped":0})
    }
    #[tokio::test]
    async fn performance_events_three_roles_are_session_bound_bounded_and_excluded_from_recursion()
    {
        let database = TestDatabase::new_sqlite_default("client-performance-http.sqlite").await;
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                database.database_url(),
                std::time::Duration::from_secs(5),
                database.runtime().id_generator(),
                AccountCurrency::Usd,
            )
            .unwrap(),
        );
        let app = Arc::new(
            TestAppStateBuilder::new(database.clone())
                .performance_log_config(Default::default())
                .build()
                .await,
        );
        let admin = app
            .auth()
            .bootstrap_admin("client performance administrator 123")
            .await
            .unwrap();
        let mut tokens = vec![admin.access_token];
        let mut passwords = vec!["client performance administrator 123".to_owned()];
        for (name, role) in [
            ("client_perf_manager", UserRole::Manager),
            ("client_perf_user", UserRole::User),
        ] {
            let issued = app
                .auth()
                .create_user(CreateLoginUser {
                    username: name.into(),
                    nickname: name.into(),
                    currency: Some(AccountCurrency::Usd),
                    opening_balance_micros: 0,
                })
                .await
                .unwrap();
            if role == UserRole::Manager {
                let now = chrono::Utc::now().timestamp();
                UserAuthRepository::change_user_role(
                    &database,
                    UserSecurityMutationInput {
                        user_id: issued.user_id,
                        expected: ExpectedUserRevisions {
                            revision: 0,
                            credential_revision: 1,
                        },
                        new_epoch: Uuid::new_v4().to_string(),
                        now_ms: now * 1000,
                        now_sec: now,
                    },
                    role,
                )
                .await
                .unwrap();
            }
            let PasswordLoginResult::Authenticated(token) = app
                .auth()
                .login_user_password("127.0.0.1".parse().unwrap(), name, issued.password.expose())
                .await
                .unwrap()
            else {
                panic!("unbound fixture account");
            };
            tokens.push(token.access_token);
            passwords.push(issued.password.expose().to_owned());
        }
        let resolver = Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity));
        let router = create_application_router(app.clone(), resolver).with_state(app.clone());
        let mut identities = Vec::new();
        for token in &tokens {
            let id = Uuid::new_v4();
            let owner = app.self_account().subject(token).await.unwrap().user_id();
            let (status, response) = send(
                &router,
                request("/api/me/performance-events", token, batch(id)),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(response["data"]["accepted"], 1);
            identities.push((id.to_string(), owner));
        }
        let token = &tokens[2];
        let mut wrong = batch(Uuid::new_v4());
        wrong["events"][0]["user_id"] = json!(identities[0].1);
        assert_eq!(
            send(&router, request("/api/me/performance-events", token, wrong))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let mut large = batch(Uuid::new_v4());
        large["private_text"] = json!("x".repeat(CLIENT_BODY_BYTES));
        assert_eq!(
            send(&router, request("/api/me/performance-events", token, large))
                .await
                .0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        let password_change = json!({"current_password": passwords[2],
            "new_password":"client performance changed password 456"});
        let mut normal_limit = request("/api/me/password", token, password_change.clone());
        *normal_limit.body_mut() = Body::from(format!("{}{}", password_change, " ".repeat(5000)));
        assert_eq!(
            send(&router, normal_limit).await.0,
            StatusCode::BAD_REQUEST,
            "larger client batch allowance must not widen ordinary self routes"
        );
        let accepted_batch = batch(Uuid::new_v4());
        let mut padded = request("/api/me/performance-events", token, accepted_batch.clone());
        *padded.body_mut() = Body::from(format!("{}{}", accepted_batch, " ".repeat(5000)));
        assert_eq!(
            send(&router, padded).await.0,
            StatusCode::OK,
            "only this batch route accepts over 4 KiB"
        );
        assert_eq!(
            send(
                &router,
                request(
                    "/api/me/performance-events",
                    "invalid",
                    batch(Uuid::new_v4())
                )
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        for _ in 2..24 {
            assert_eq!(
                send(
                    &router,
                    request("/api/me/performance-events", token, batch(Uuid::new_v4()))
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        assert_eq!(
            send(
                &router,
                request("/api/me/performance-events", token, batch(Uuid::new_v4()))
            )
            .await
            .0,
            StatusCode::TOO_MANY_REQUESTS
        );
        let mut page = batch(Uuid::new_v4());
        page["events"][0]["kind"] = json!("PAGE");
        page["events"][0]["stages"] = json!([{"stage":"DATA_PROCESSING","count":1,"duration_us":10},
            {"stage":"DOM_UPDATE","count":1,"duration_us":20}]);
        page["dropped"] = json!(3);
        assert_eq!(
            send(
                &router,
                request("/api/me/performance-events", &tokens[0], page)
            )
            .await
            .0,
            StatusCode::OK
        );
        app.shutdown_persistence().await;
        let recorded = events(app.performance_log().root()).await;
        for (id, owner) in identities {
            let event = recorded
                .iter()
                .find(|event| event["correlation_id"] == id)
                .unwrap();
            assert_eq!(event["source"], "CLIENT");
            assert_eq!(event["user_id"], owner);
            assert!(event["sql_count"].is_null());
        }
        assert!(
            recorded
                .iter()
                .any(|event| event["source"] == "CLIENT" && event["reported_client_loss"] == 3)
        );
        let page = recorded
            .iter()
            .find(|event| event["kind"] == "PAGE")
            .unwrap();
        assert_eq!(
            page["stages"].as_array().unwrap().len(),
            2,
            "ordinary page stages remain exportable"
        );
        assert!(
            !recorded
                .iter()
                .any(|event| event["source"] == "SERVER" && event["kind"] == "REQUEST")
        );
    }
}
