use crate::service::{
    app_state::AppState,
    performance_log::{EventKind, Operation, Outcome, trace::TraceSpan},
};
use axum::{
    extract::{MatchedPath, Request, State},
    http::{HeaderValue, Method, StatusCode},
    middleware::Next,
    response::Response,
};
use std::sync::Arc;

pub(crate) const CORRELATION_HEADER: &str = "x-cyder-performance-id";

/// Input paths/parameters never become event text. Only route templates chosen
/// by the router may select a closed operation vocabulary.
fn operation(method: &Method, template: &str) -> Option<Operation> {
    if *method != Method::GET && *method != Method::POST {
        return None;
    }
    if template.starts_with("/api/admin/statistics/")
        || template.starts_with("/manager/api/statistics/")
    {
        return Some(Operation::ManagementStatistics);
    }
    if template.starts_with("/api/admin/system/") || template.starts_with("/manager/api/system/") {
        return Some(Operation::Dashboard);
    }
    if template.starts_with("/api/admin/provider/runtime/")
        || template.starts_with("/manager/api/provider/runtime/")
    {
        return Some(Operation::ProviderRuntime);
    }

    if template.starts_with("/api/admin/request-records")
        || template.starts_with("/api/me/request-records")
        || template.starts_with("/manager/api/request-records")
    {
        return Some(Operation::Records);
    }
    if matches!(
        template,
        "/api/me/overview" | "/api/me/statistics/today" | "/api/me/statistics/lifetime"
    ) {
        return Some(Operation::SelfHome);
    }
    if template.starts_with("/api/me/statistics/") {
        return Some(Operation::SelfStatistics);
    }
    if template.starts_with("/api/me/credit-account") {
        return Some(Operation::SelfCredit);
    }
    None
}

pub(crate) async fn middleware(
    State(app): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    if !app.performance_log().config().enabled {
        return next.run(request).await;
    }
    let operation = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| operation(request.method(), path.as_str()));
    let Some(operation) = operation else {
        return next.run(request).await;
    };
    let mut trace = TraceSpan::new(
        app.performance_log(),
        app.database(),
        operation,
        EventKind::Request,
        None,
    );
    let mut response = trace.run(next.run(request)).await;
    trace.finish(match response.status() {
        StatusCode::TOO_MANY_REQUESTS => Outcome::Busy,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => Outcome::Timeout,
        status if status.is_success() => Outcome::Success,
        status if status.is_client_error() => Outcome::Rejected,
        _ => Outcome::Failure,
    });
    if let Some(id) = trace.correlation_id() {
        response.headers_mut().insert(
            CORRELATION_HEADER,
            HeaderValue::from_str(&id.to_string()).expect("UUID is a valid header value"),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_select_metadata_without_raw_paths_or_upload_recursion() {
        for path in [
            "/api/me/overview",
            "/api/me/statistics/today",
            "/api/me/statistics/lifetime",
        ] {
            assert_eq!(operation(&Method::GET, path), Some(Operation::SelfHome));
        }
        for path in ["resolve", "current", "previous", "models", "context"] {
            assert_eq!(
                operation(&Method::POST, &format!("/api/me/statistics/{path}")),
                Some(Operation::SelfStatistics)
            );
        }
        assert_eq!(
            operation(&Method::POST, "/api/admin/statistics/current"),
            Some(Operation::ManagementStatistics)
        );
        assert_eq!(
            operation(&Method::GET, "/api/me/request-records/{request_id}"),
            Some(Operation::Records)
        );
        for path in [
            "/api/me/performance-events",
            "/api/admin/performance-logs/export",
            "/ai/responses",
            "/api/auth/login",
        ] {
            assert!(operation(&Method::POST, path).is_none());
        }
    }

    #[tokio::test]
    async fn actual_nested_router_emits_correlation_and_no_input_text() {
        use crate::service::{app_state::create_state_router, bootstrap::TestAppStateBuilder};
        use axum::{body::Body, routing::get};
        use cyder_database::{TestDatabase, query_v2::QueryV2Repository};
        use tower::ServiceExt;
        let app = Arc::new(
            TestAppStateBuilder::new(
                TestDatabase::new_sqlite_default("performance-http.sqlite").await,
            )
            .performance_log_config(Default::default())
            .build()
            .await,
        );
        async fn query(
            State(app): State<Arc<AppState>>,
        ) -> crate::utils::HttpResult<serde_json::Value> {
            QueryV2Repository::capture_request_boundary(app.database())
                .await
                .unwrap();
            crate::utils::HttpResult::new(serde_json::json!({"items":[]}))
        }
        let nested = create_state_router()
            .route("/me/statistics/today", get(query))
            .layer(axum::middleware::from_fn_with_state(
                app.clone(),
                middleware,
            ));
        let router = create_state_router()
            .nest("/api", nested)
            .with_state(app.clone());
        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/me/statistics/today?search=PRIVATE_FILTER_CANARY")
                    .header("authorization", "Bearer PRIVATE_CREDENTIAL_CANARY")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            uuid::Uuid::parse_str(response.headers()[CORRELATION_HEADER].to_str().unwrap()).is_ok()
        );
        app.shutdown_persistence().await;
        let mut records = String::new();
        let mut files = tokio::fs::read_dir(app.performance_log().root())
            .await
            .unwrap();
        while let Some(file) = files.next_entry().await.unwrap() {
            if file
                .file_name()
                .to_str()
                .and_then(crate::service::performance_log::storage::file_time)
                .is_some()
            {
                records.push_str(&tokio::fs::read_to_string(file.path()).await.unwrap());
            }
        }
        assert!(!records.contains("PRIVATE_FILTER_CANARY"));
        assert!(!records.contains("PRIVATE_CREDENTIAL_CANARY"));
        let request = records
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|event| event["kind"] == "REQUEST")
            .unwrap();
        assert_eq!(request["sql_count"], 1);
        assert_eq!(request["operation"], "SELF_HOME");
        assert!(
            request["omitted_stages"].as_u64().unwrap() >= 4,
            "normal summaries retain the count of measured DB and JSON stages"
        );
    }
}
