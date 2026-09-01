use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{HeaderValue, Method, Request, StatusCode, header},
    routing::get,
};
use tower::ServiceExt;
use uuid::Version;

use crate::config::ClientIdentityConfig;
use crate::ingress::client_identity::ClientIdentityResolver;
use crate::service::admin::auth::LoginError;
use crate::service::app_state::{create_state_router, create_test_app_state};
use cyder_database::TestDatabase;
use cyder_database::api_key::CreateApiKeyPayload;
use cyder_database::request_record::{
    RequestRecordListFilters, RequestRecordListQuery, RequestRecordRepository,
};
use cyder_domain::enums::{Action, DownstreamProtocol, RequestOperation, RequestRecordStatus};

use super::{
    X_CLIENT_REQUEST_ID, X_REQUEST_ID, create_proxy_router, create_proxy_router_for_app_state,
};

async fn handle_404() -> (StatusCode, &'static str) {
    (StatusCode::NOT_FOUND, "not found")
}

fn payload() -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: "proxy-no-store".to_string(),
        description: None,
        default_action: Some(Action::Allow),
        is_enabled: Some(true),
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: None,
        credit_account:
            cyder_database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                cyder_domain::credit::AccountCurrency::Cny,
            ),
    }
}

fn request(path: &str, header_name: &str, api_key: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(api_key) = api_key {
        let value = if header_name == header::AUTHORIZATION.as_str() {
            format!("Bearer {api_key}")
        } else {
            api_key.to_string()
        };
        builder = builder.header(header_name, value);
    }
    let mut request = builder
        .body(Body::empty())
        .expect("proxy request should build");
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_300))));
    request
}

fn method_request(method: Method, path: &str) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .expect("proxy request should build");
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_304))));
    request
}

fn client_identity_resolver() -> Arc<ClientIdentityResolver> {
    Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default()))
}

#[tokio::test]
async fn client_identity_http_proxy_fails_closed_and_ignores_untrusted_metadata() {
    let database = TestDatabase::new_sqlite_default("proxy-client-identity-http.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;
        let resolver = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig {
            trusted_proxy_cidrs: vec!["10.0.0.0/8".parse().expect("test CIDR should parse")],
            max_forwarded_hops: 8,
        }));

        let mut missing = request("/openai/v1/models", header::AUTHORIZATION.as_str(), None);
        let missing_observer = crate::logging::TestEventObserver::default();
        missing.extensions_mut().insert(missing_observer.clone());
        missing.extensions_mut().remove::<ConnectInfo<SocketAddr>>();
        let missing = create_proxy_router(Arc::clone(&resolver))
            .with_state(Arc::clone(&app_state))
            .oneshot(missing)
            .await
            .expect("proxy router should respond");
        assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_proxy_security(&missing);
        assert!(
            missing
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        let body = to_bytes(missing.into_body(), usize::MAX)
            .await
            .expect("proxy error body should read");
        let body: serde_json::Value =
            serde_json::from_slice(&body).expect("proxy error should be JSON");
        assert_eq!(body["error"]["code"], "server_error");
        assert!(body.get("code").is_none());
        assert!(body.get("message").is_none());
        let completions = missing_observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].field("error_code"), Some("server_error"));
        assert_eq!(completions[0].field("stage"), Some("receive"));

        let mut invalid = request("/openai/v1/models", header::AUTHORIZATION.as_str(), None);
        let invalid_observer = crate::logging::TestEventObserver::default();
        invalid.extensions_mut().insert(invalid_observer.clone());
        invalid
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 9], 31_301))));
        invalid
            .headers_mut()
            .insert("forwarded", HeaderValue::from_static("not-valid"));
        let invalid = create_proxy_router(Arc::clone(&resolver))
            .with_state(Arc::clone(&app_state))
            .oneshot(invalid)
            .await
            .expect("proxy router should respond");
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_proxy_security(&invalid);
        assert!(
            invalid
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        let body = to_bytes(invalid.into_body(), usize::MAX)
            .await
            .expect("proxy error body should read");
        let body: serde_json::Value =
            serde_json::from_slice(&body).expect("proxy error should be JSON");
        assert_eq!(body["error"]["code"], "invalid_request_error");
        assert!(body.get("code").is_none());
        assert!(body.get("message").is_none());
        let completions = invalid_observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(
            completions[0].field("error_code"),
            Some("invalid_request_error")
        );
        assert_eq!(completions[0].field("stage"), Some("receive"));

        let mut forged = request("/openai/v1/models", header::AUTHORIZATION.as_str(), None);
        forged
            .headers_mut()
            .insert("forwarded", HeaderValue::from_static("not-valid"));
        let ignored = create_proxy_router(resolver)
            .with_state(app_state)
            .oneshot(forged)
            .await
            .expect("proxy router should respond");
        assert_eq!(ignored.status(), StatusCode::UNAUTHORIZED);
    })
    .await;
}

#[tokio::test]
async fn four_protocol_client_identity_rejections_use_bound_protocol_contracts() {
    let database =
        TestDatabase::new_sqlite_default("proxy-client-identity-four-protocols.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;
        let cases = [
            (
                "/openai/v1/models",
                DownstreamProtocol::Openai,
                "server_error",
            ),
            (
                "/responses/v1/models",
                DownstreamProtocol::Responses,
                "server_error",
            ),
            (
                "/anthropic/v1/models",
                DownstreamProtocol::Anthropic,
                "api_error",
            ),
            ("/gemini/v1/models", DownstreamProtocol::Gemini, "INTERNAL"),
        ];

        for (path, protocol, category) in cases {
            let mut request = request(path, header::AUTHORIZATION.as_str(), None);
            request.extensions_mut().remove::<ConnectInfo<SocketAddr>>();
            request.headers_mut().insert(
                header::ORIGIN,
                HeaderValue::from_static("https://client.example"),
            );
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .expect("client identity rejection should respond");
            assert_eq!(
                response.status(),
                StatusCode::INTERNAL_SERVER_ERROR,
                "{path}"
            );
            assert_proxy_security(&response);
            assert!(
                response
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .is_none(),
                "{path}: client identity errors must remain outside CORS"
            );
            assert_protocol_error_body(response, protocol, "server_error", category).await;
        }
    })
    .await;
}

#[tokio::test]
async fn query_and_path_rejections_use_protocol_contracts_without_raw_input() {
    let database = TestDatabase::new_sqlite_default("proxy-extractor-rejections.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;
        app_state.secret_encryption().reset_decrypt_call_count();
        let cases = [
            (
                "/openai/v1/models?private=%00",
                DownstreamProtocol::Openai,
                "invalid_request_error",
            ),
            (
                "/responses/v1/models?private=%00",
                DownstreamProtocol::Responses,
                "invalid_request_error",
            ),
            (
                "/anthropic/v1/models?private=%00",
                DownstreamProtocol::Anthropic,
                "invalid_request_error",
            ),
            (
                "/gemini/v1/models?private=%00",
                DownstreamProtocol::Gemini,
                "INVALID_ARGUMENT",
            ),
        ];

        for (path, protocol, category) in cases {
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request(path, header::AUTHORIZATION.as_str(), None))
                .await
                .expect("query rejection should respond");
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
            assert_public_cors_response(&response);
            let body =
                assert_protocol_error_body(response, protocol, "invalid_request_error", category)
                    .await;
            let serialized = body.to_string();
            assert!(!serialized.contains("private"));
            assert!(!serialized.contains("%00"));
        }

        let path = "/gemini/v1/models/%FF";
        let response = create_proxy_router(client_identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(method_request(Method::POST, path))
            .await
            .expect("path rejection should respond");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = assert_protocol_error_body(
            response,
            DownstreamProtocol::Gemini,
            "invalid_request_error",
            "INVALID_ARGUMENT",
        )
        .await;
        assert!(!body.to_string().contains("%FF"));

        app_state.flush_request_records().await;
        assert!(
            RequestRecordRepository::list(&database, RequestRecordListQuery::default())
                .await
                .expect("request records should be queryable")
                .items
                .is_empty(),
            "extractor rejections must happen before request persistence"
        );
        assert_eq!(app_state.secret_encryption().decrypt_call_count(), 0);
    })
    .await;
}

fn assert_no_store(response: &axum::response::Response) {
    assert_eq!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
}

fn assert_proxy_security(response: &axum::response::Response) {
    assert_no_store(response);
    assert_eq!(
        response
            .headers()
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert_request_identity(response);
}

fn assert_request_identity(response: &axum::response::Response) -> String {
    let value = response
        .headers()
        .get(&X_REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .expect("proxy response should include a request id");
    let parsed = uuid::Uuid::parse_str(value).expect("request id should be a valid UUID");
    assert_eq!(value.len(), 36);
    assert_eq!(value, value.to_ascii_lowercase());
    assert_eq!(parsed.get_version(), Some(Version::Random));
    value.to_string()
}

fn assert_public_cors_response(response: &axum::response::Response) {
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|value| value.to_str().ok()),
        Some("*")
    );
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
            .and_then(|value| value.to_str().ok()),
        Some("*")
    );
    assert!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );
    let vary = response
        .headers()
        .get_all(header::VARY)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(",")
        .to_ascii_lowercase();
    for expected in [
        "origin",
        "access-control-request-method",
        "access-control-request-headers",
    ] {
        assert!(vary.contains(expected), "Vary missing {expected}: {vary}");
    }
    assert_proxy_security(response);
}

fn protocol_for_path(path: &str) -> DownstreamProtocol {
    if path.starts_with("/openai/") {
        DownstreamProtocol::Openai
    } else if path.starts_with("/responses/") {
        DownstreamProtocol::Responses
    } else if path.starts_with("/anthropic/") {
        DownstreamProtocol::Anthropic
    } else if path.starts_with("/gemini/") {
        DownstreamProtocol::Gemini
    } else {
        panic!("test path is not a protocol surface: {path}");
    }
}

async fn assert_protocol_error_body(
    response: axum::response::Response,
    protocol: DownstreamProtocol,
    expected_code: &str,
    expected_category: &str,
) -> serde_json::Value {
    let request_id = response
        .headers()
        .get(&X_REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .expect("protocol error should include request id")
        .to_string();
    let anthropic_request_id = response
        .headers()
        .get("request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("protocol error body should read");
    let body: serde_json::Value =
        serde_json::from_slice(&body).expect("protocol error should be JSON");

    assert!(body.get("code").is_none());
    assert!(body.get("message").is_none());
    assert!(body.get("upstream_error").is_none());
    match protocol {
        DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
            assert_eq!(body["error"]["code"], expected_code);
            assert_eq!(body["error"]["type"], expected_category);
            assert!(body["error"]["param"].is_null());
            assert!(anthropic_request_id.is_none());
        }
        DownstreamProtocol::Anthropic => {
            assert_eq!(body["type"], "error");
            assert_eq!(body["error"]["code"], expected_code);
            assert_eq!(body["error"]["type"], expected_category);
            assert_eq!(body["request_id"], request_id);
            assert_eq!(anthropic_request_id.as_deref(), Some(request_id.as_str()));
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(body["error"]["status"], expected_category);
            assert_eq!(body["error"]["details"].as_array().map(Vec::len), Some(1));
            assert_eq!(
                body["error"]["details"][0]["reason"],
                expected_code.to_ascii_uppercase()
            );
            assert_eq!(
                body["error"]["details"][0]["metadata"]["request_id"],
                request_id
            );
            assert_eq!(
                body["error"]["details"][0]["metadata"]["cyder_code"],
                expected_code
            );
            assert!(anthropic_request_id.is_none());
        }
    }
    body
}

mod cors;
mod identity;
mod surfaces;
