use std::{fs, sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode, header},
    response::Response,
};
use cyder_database::{DatabaseIoConfig, TestDatabase, startup::StartupDatabaseConnection};
use tower::ServiceExt;

use crate::{
    config::ClientIdentityConfig, ingress::client_identity::ClientIdentityResolver,
    service::app_state::AppState,
};

use super::create_application_router_with_public_dir;

fn request(method: Method, path: &str) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31111".parse::<std::net::SocketAddr>().unwrap(),
    ));
    request
}

async fn send(router: &axum::Router, method: Method, path: &str) -> Response {
    router.clone().oneshot(request(method, path)).await.unwrap()
}

#[tokio::test]
async fn fixed_root_matrix_separates_web_proxy_metrics_and_static_files() {
    let temporary = tempfile::tempdir().unwrap();
    let public = temporary.path().join("public");
    let assets = public.join("assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(
        public.join("index.html"),
        "<!doctype html><html><body>APP_MATRIX</body></html>",
    )
    .unwrap();
    fs::write(public.join("vite.svg"), "<svg></svg>").unwrap();
    fs::write(assets.join("app-ABC123.js"), "console.log('matrix')").unwrap();
    let db_url = temporary
        .path()
        .join("route-matrix.sqlite")
        .to_string_lossy()
        .into_owned();
    StartupDatabaseConnection::establish_for_test(&db_url, Duration::from_secs(5)).unwrap();
    let database =
        TestDatabase::from_existing_sqlite(temporary, db_url, 5, DatabaseIoConfig::default()).await;
    let state = Arc::new(AppState::new_for_test(database.clone()).await);
    let resolver = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default()));
    let router = create_application_router_with_public_dir(Arc::clone(&state), resolver, &public)
        .with_state(Arc::clone(&state));

    for method in [Method::GET, Method::POST, Method::HEAD] {
        for path in [
            "/",
            "/ai/manager/ui",
            "/ai/manager/api/auth/login/password",
            "/ai/health",
            "/ai/ready",
            "/gateway/openai/responses",
            "/openai/responses",
        ] {
            let response = send(&router, method.clone(), path).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
            assert!(!response.headers().contains_key(header::LOCATION));
        }
    }
    for path in ["/api/health", "/api/ready", "/api/auth/bootstrap/status"] {
        let response = send(&router, Method::GET, path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(response.headers().contains_key("content-security-policy"));
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    for path in ["/api/metrics", "/metrics", "/api/missing", "/ai/unknown"] {
        let response = send(&router, Method::GET, path).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert_ne!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/html"),
            "{path} must not return the SPA"
        );
    }
    let balance = send(&router, Method::GET, "/ai/account/balance").await;
    assert_eq!(balance.status(), StatusCode::UNAUTHORIZED);
    assert_ne!(
        balance
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/html")
    );
    for path in [
        "/app",
        "/app/",
        "/app/login",
        "/app/account",
        "/app/admin/user",
    ] {
        let response = send(&router, Method::GET, path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-cache, no-store, must-revalidate"
        );
        assert!(response.headers().contains_key("content-security-policy"));
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(
            body.windows(b"APP_MATRIX".len())
                .any(|part| part == b"APP_MATRIX")
        );
    }
    let asset = send(&router, Method::GET, "/app/assets/app-ABC123.js").await;
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(
        asset.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert!(
        asset.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
    let icon = send(&router, Method::GET, "/app/vite.svg").await;
    assert_eq!(icon.status(), StatusCode::OK);
    assert!(
        icon.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("svg")
    );
    for path in ["/app/assets/missing.js", "/app/missing.svg"] {
        let response = send(&router, Method::GET, path).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }

    state.evidence_writer().close_and_drain().await;
    database.runtime().close_and_drain().await;
}
