use super::*;

#[test]
fn portable_config_routes_build() {
    let _ = create_portable_config_router();
}

/// R10.9 Portable Config remains a closed product boundary during channel
/// development: every original route answers 503 before reading a body,
/// passphrase, or configuration package, and the answer stays uncacheable.
#[tokio::test]
async fn portable_config_stays_unavailable_without_extracting_a_request_body() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use cyder_database::TestDatabase;
    use std::sync::Arc;
    use tower::ServiceExt;

    let database = TestDatabase::new_sqlite_default("r104-r107-portable-boundary.sqlite").await;
    let app_state = crate::service::app_state::create_test_app_state(database.clone()).await;
    let sentinel = "portable-secret-must-not-be-read";

    for (method, path) in [
        ("GET", "/portable-config/status"),
        ("POST", "/portable-config/inspect"),
        ("POST", "/portable-config/export"),
        ("POST", "/portable-config/import/preview"),
        ("POST", "/portable-config/import/apply"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {sentinel}"))
            .body(Body::from(format!(
                r#"{{"passphrase":"{sentinel}","package":"{sentinel}","config":{{"jwt_secret":"{sentinel}"}}}}"#
            )))
            .unwrap();
        let response = create_portable_config_router()
            .with_state(Arc::clone(&app_state))
            .oneshot(request)
            .await
            .expect("portable route must answer");
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {path} must stay unavailable"
        );
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("portable refusal body must read");
        let refusal: serde_json::Value =
            serde_json::from_slice(&body).expect("portable refusal must be JSON");
        assert_eq!(refusal["code"], 1563);
        assert_eq!(refusal["symbol"], "PORTABLE_CONFIG_UNAVAILABLE");
        assert!(
            !String::from_utf8_lossy(&body).contains(sentinel),
            "{method} {path} must not echo the submitted secret"
        );
    }
    database.runtime().close_and_drain().await;
}
