use crate::service::{
    app_state::{AppState, StateRouter, create_state_router},
    performance_log::export::{ExportError, ExportRange},
};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, OriginalUri, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::sync::Arc;

fn error(value: ExportError) -> Response {
    let status = match value {
        ExportError::InvalidRange => StatusCode::BAD_REQUEST,
        ExportError::Busy => StatusCode::CONFLICT,
        ExportError::TooLarge | ExportError::TooManyFiles => StatusCode::PAYLOAD_TOO_LARGE,
        ExportError::Cancelled => StatusCode::REQUEST_TIMEOUT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"code":1002,"msg":value.to_string()})),
    )
        .into_response()
}

async fn status(State(app): State<Arc<AppState>>, OriginalUri(uri): OriginalUri) -> Response {
    if uri.query().is_some() {
        return error(ExportError::InvalidRange);
    }
    match app.performance_log().file_status().await {
        Ok(status) => (
            [(header::CACHE_CONTROL, "no-store")],
            crate::utils::HttpResult::new(status),
        )
            .into_response(),
        Err(value) => error(value),
    }
}

async fn export(
    State(app): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    payload: Result<Json<ExportRange>, JsonRejection>,
) -> Response {
    if uri.query().is_some() {
        return error(ExportError::InvalidRange);
    }
    let range = match payload {
        Ok(Json(range)) => range,
        Err(_) => return error(ExportError::InvalidRange),
    };
    let artifact = match app.performance_log().export(range).await {
        Ok(artifact) => artifact,
        Err(value) => return error(value),
    };
    let length = artifact.length;
    let filename = format!(
        "cyder-performance-{}-{}.jsonl.gz",
        artifact.range.from_ms, artifact.range.to_ms
    );
    let file = match artifact.file.reopen() {
        Ok(file) => file,
        Err(_) => return error(ExportError::Storage),
    };
    crate::info_event!(
        "performance_log.export_generated",
        events = artifact.counts.events,
        compressed_bytes = length,
        source_files = artifact.counts.source_files,
        incomplete_tail_files = artifact.counts.incomplete_tail_files
    );
    let body = Body::from_stream(async_stream::stream! {
        use tokio::io::AsyncReadExt;
        let _owner = artifact;
        let mut file = tokio::fs::File::from_std(file);
        let mut buffer = vec![0_u8;64*1024];
        loop {
            match file.read(&mut buffer).await {
                Ok(0) => break,
                Ok(count) => yield Ok::<_,std::io::Error>(Bytes::copy_from_slice(&buffer[..count])),
                Err(error) => { yield Err(error); break; }
            }
        }
    });
    let mut response = Response::new(body);
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/gzip".parse().unwrap());
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{filename}\"")
            .parse()
            .unwrap(),
    );
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, length.to_string().parse().unwrap());
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

pub(super) fn router() -> StateRouter {
    create_state_router()
        .route("/performance-logs/status", get(status))
        .route("/performance-logs/export", post(export))
        .layer(DefaultBodyLimit::max(512))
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
        },
    };
    use axum::{
        body::to_bytes,
        extract::connect_info::ConnectInfo,
        http::{Method, Request},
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
    use serde_json::json;
    use tower::ServiceExt;
    use uuid::Uuid;

    fn request(
        method: Method,
        path: &str,
        token: &str,
        body: Option<serde_json::Value>,
    ) -> Request<Body> {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ORIGIN, "http://127.0.0.1:29528")
            .header("sec-fetch-site", "same-origin")
            .header("x-cyder-auth", "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(std::net::SocketAddr::from((
                [127, 0, 0, 1],
                31100,
            ))));
        request
    }

    #[tokio::test]
    async fn performance_logs_admin_only_gzip_headers_and_body_drop_own_cleanup() {
        let database = TestDatabase::new_sqlite_default("performance-export-http.sqlite").await;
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
            .bootstrap_admin("performance export administrator 123")
            .await
            .unwrap();
        let mut tokens = vec![admin.access_token];
        for (name, role) in [
            ("export_manager", UserRole::Manager),
            ("export_user", UserRole::User),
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
                panic!("unbound fixture");
            };
            tokens.push(token.access_token);
        }
        let router = create_application_router(
            app.clone(),
            Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
        )
        .with_state(app.clone());
        for token in &tokens[1..] {
            for (method, path, body) in [
                (Method::GET, "/api/admin/performance-logs/status", None),
                (
                    Method::POST,
                    "/api/admin/performance-logs/export",
                    Some(json!({"from_ms":0,"to_ms":i64::MAX})),
                ),
            ] {
                assert_eq!(
                    router
                        .clone()
                        .oneshot(request(method, path, token, body))
                        .await
                        .unwrap()
                        .status(),
                    StatusCode::FORBIDDEN
                );
            }
        }
        let status = router
            .clone()
            .oneshot(request(
                Method::GET,
                "/api/admin/performance-logs/status",
                &tokens[0],
                None,
            ))
            .await
            .unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        assert_eq!(status.headers()[header::CACHE_CONTROL], "no-store");
        let response = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/api/admin/performance-logs/export",
                &tokens[0],
                Some(json!({"from_ms":0,"to_ms":i64::MAX})),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/gzip");
        assert!(response.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(
            response.headers()[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .ends_with(".jsonl.gz\"")
        );
        let length = response.headers()[header::CONTENT_LENGTH]
            .to_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let busy = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/api/admin/performance-logs/export",
                &tokens[0],
                Some(json!({"from_ms":0,"to_ms":1})),
            ))
            .await
            .unwrap();
        assert_eq!(busy.status(), StatusCode::CONFLICT);
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(bytes.len(), length);
        use std::io::Read;
        let mut raw = String::new();
        flate2::read::GzDecoder::new(bytes.as_ref())
            .read_to_string(&mut raw)
            .unwrap();
        let final_record: serde_json::Value =
            serde_json::from_str(raw.lines().last().unwrap()).unwrap();
        assert_eq!(final_record["kind"], "EXPORT_COMPLETE");
        let another = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/api/admin/performance-logs/export",
                &tokens[0],
                Some(json!({"from_ms":0,"to_ms":1})),
            ))
            .await
            .unwrap();
        assert_eq!(another.status(), StatusCode::OK);
        drop(another);
        assert_eq!(
            std::fs::read_dir(app.performance_log().root().join("exports"))
                .unwrap()
                .count(),
            0,
            "EOF or unpolled body drop removes temp files"
        );
        app.shutdown_persistence().await;
    }
}
