use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header},
    response::Response,
};
use cyder_database::{
    api_key::{ApiKeyRepository, UpdateApiKeyMetadataPayload},
    query_v2::QueryV2Repository,
};
use cyder_domain::{
    channel::ChannelType,
    enums::DownstreamProtocol,
    model::{ModelCapability, ModelCapabilitySet},
};
use serde_json::Value;
use tower::ServiceExt;

use super::direct_execution_regression::images::{ImageRouterFixture, MockUpstream};
use super::models::LocalModelsPause;
use super::router::{create_directory_test_router, create_dynamic_surface_test_router};
use crate::{
    config::ClientIdentityConfig, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver, service::admin::model::CreateModelInput,
};

#[path = "entrypoints_regression/directory.rs"]
mod directory;
#[path = "entrypoints_regression/execution.rs"]
mod execution;
#[path = "entrypoints_regression/routes.rs"]
mod routes;

fn bearer_headers(key: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {key}")).unwrap(),
    );
    headers
}

async fn json_body(response: Response) -> Value {
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

async fn directory_request(
    fixture: &ImageRouterFixture,
    protocol: DownstreamProtocol,
    path: &str,
    headers: HeaderMap,
    observer: Option<crate::logging::TestEventObserver>,
) -> (Response, String) {
    let mut request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    *request.headers_mut() = headers;
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
    ));
    if let Some(observer) = observer {
        request.extensions_mut().insert(observer);
    }
    let response = create_directory_test_router(
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        fixture.app_state(),
        protocol,
    )
    .with_state(Arc::clone(fixture.app_state()))
    .oneshot(request)
    .await
    .unwrap();
    let request_id = response.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_owned();
    (response, request_id)
}

async fn dynamic_surface_request(
    fixture: &ImageRouterFixture,
    method: Method,
    path: &str,
    headers: HeaderMap,
    with_connect_info: bool,
    observer: Option<crate::logging::TestEventObserver>,
) -> (Response, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    *request.headers_mut() = headers;
    if with_connect_info {
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
        ));
    }
    if let Some(observer) = observer {
        request.extensions_mut().insert(observer);
    }
    let response = create_dynamic_surface_test_router(
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        fixture.app_state(),
    )
    .with_state(Arc::clone(fixture.app_state()))
    .oneshot(request)
    .await
    .unwrap();
    let request_id = response.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_owned();
    (response, request_id)
}

#[tokio::test]
async fn downstream_api_baseline_four_wire_paths_reach_auth_with_protocol_envelopes() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-baseline-auth.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;

    for (path, kind) in [
        ("/openai/v1/chat/completions", "openai"),
        ("/openai/v1/responses", "responses"),
        ("/anthropic/v1/messages", "anthropic"),
        ("/gemini/v1beta/models/example:generateContent", "gemini"),
    ] {
        let (response, request_id) = fixture
            .request(Method::POST, path, HeaderMap::new(), Body::from("{}"))
            .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(response.headers()["x-request-id"], request_id, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-store",
            "{path}"
        );
        assert_eq!(
            response.headers()["x-content-type-options"],
            "nosniff",
            "{path}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json",
            "{path}"
        );
        if kind == "anthropic" {
            assert_eq!(response.headers()["request-id"], request_id, "{path}");
        }
        let body = json_body(response).await;
        match kind {
            "openai" | "responses" => {
                assert_eq!(body["error"]["code"], "authentication_error", "{path}");
                assert!(body["error"]["type"].is_string(), "{path}: {body}");
            }
            "anthropic" => {
                assert_eq!(body["type"], "error", "{path}");
                assert_eq!(body["request_id"], request_id, "{path}");
                assert_eq!(body["error"]["type"], "authentication_error", "{path}");
            }
            "gemini" => assert_eq!(body["error"]["status"], "UNAUTHENTICATED", "{path}"),
            _ => unreachable!(),
        }
    }
    assert!(upstream.requests().await.is_empty());
    assert_eq!(
        fixture
            .app_state()
            .proxy_lifecycle()
            .lifecycle_snapshot()
            .proxy_requests
            .active,
        0
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_baseline_directory_is_local_and_helper_preserves_request_inputs() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-baseline-models.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;

    for (path, key_header) in [
        ("/openai/v1/models", header::AUTHORIZATION.as_str()),
        ("/v1/models", header::AUTHORIZATION.as_str()),
        ("/anthropic/v1/models", "x-api-key"),
        ("/gemini/v1beta/models", "x-goog-api-key"),
    ] {
        let mut headers = HeaderMap::new();
        let value = if key_header == header::AUTHORIZATION.as_str() {
            format!("Bearer {}", fixture.downstream_key())
        } else {
            fixture.downstream_key().to_owned()
        };
        headers.insert(key_header, HeaderValue::from_str(&value).unwrap());
        let (response, _) = fixture
            .request(Method::GET, path, headers, Body::empty())
            .await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let body = json_body(response).await;
        if path.starts_with("/gemini") {
            assert!(body["models"].is_array(), "{path}: {body}");
        } else if path.starts_with("/anthropic") {
            assert!(body["data"].is_array(), "{path}: {body}");
            assert_eq!(body["has_more"], false, "{path}: {body}");
        } else {
            assert_eq!(body["object"], "list", "{path}: {body}");
            assert!(body["data"].is_array(), "{path}: {body}");
        }
    }
    assert!(upstream.requests().await.is_empty());

    let mut repeated = HeaderMap::new();
    repeated.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer invalid-one"),
    );
    repeated.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer invalid-two"),
    );
    assert_eq!(repeated.get_all(header::AUTHORIZATION).iter().count(), 2);
    let (response, _) = fixture
        .request(
            Method::GET,
            "/openai/v1/models?key=first&key=second",
            repeated,
            Body::empty(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let _ = json_body(response).await;

    let mut multipart = HeaderMap::new();
    multipart.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("multipart/form-data; boundary=baseline"),
    );
    let (response, _) = fixture
        .request(
            Method::POST,
            "/openai/v1/images/edits",
            multipart,
            Body::from("--baseline--\r\n"),
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let _ = json_body(response).await;

    let mut preflight = HeaderMap::new();
    preflight.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://example.test"),
    );
    preflight.insert(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        HeaderValue::from_static("GET"),
    );
    preflight.insert(
        header::ACCESS_CONTROL_REQUEST_HEADERS,
        HeaderValue::from_static("authorization"),
    );
    let (response, _) = fixture
        .request(
            Method::OPTIONS,
            "/openai/v1/models",
            preflight,
            Body::empty(),
        )
        .await;
    assert!(response.status().is_success());
    assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(upstream.requests().await.is_empty());

    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_baseline_balance_stays_outside_proxy_surface() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-baseline-balance.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let app = create_application_router(
        Arc::clone(fixture.app_state()),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(fixture.app_state()));

    for (path, status) in [
        ("/ai/account/balance", StatusCode::OK),
        (
            "/ai/account/balance?key=not-a-proxy-key",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let mut request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        *request.headers_mut() = bearer_headers(fixture.downstream_key());
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "{path}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(
            response
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        let body = json_body(response).await;
        if status == StatusCode::OK {
            assert!(body["balance_picos"].is_string());
            assert!(body.get("balance").is_none());
            assert!(body.get("balance_number").is_none());
        } else {
            assert_eq!(body["error"]["code"], "INVALID_REQUEST");
        }
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_auth_router_checks_every_supported_credential_position() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-auth-positions.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let key = fixture.downstream_key();

    for (case_index, (path, headers)) in [
        ("/openai/v1/models".to_owned(), bearer_headers(key)),
        (format!("/openai/v1/models?key={key}"), HeaderMap::new()),
        ("/v1/models".to_owned(), bearer_headers(key)),
        (format!("/v1/models?key={key}"), HeaderMap::new()),
        ("/anthropic/v1/models".to_owned(), {
            let mut headers = HeaderMap::new();
            headers.insert("x-api-key", HeaderValue::from_str(key).unwrap());
            headers
        }),
        ("/anthropic/v1/models".to_owned(), bearer_headers(key)),
        ("/gemini/v1beta/models".to_owned(), {
            let mut headers = HeaderMap::new();
            headers.insert("x-goog-api-key", HeaderValue::from_str(key).unwrap());
            headers
        }),
        (format!("/gemini/v1beta/models?key={key}"), HeaderMap::new()),
        ("/gemini/v1beta/models".to_owned(), bearer_headers(key)),
    ]
    .into_iter()
    .enumerate()
    {
        let (response, _) = fixture
            .request(Method::GET, &path, headers, Body::empty())
            .await;
        assert_eq!(response.status(), StatusCode::OK, "case {case_index}");
        let _ = json_body(response).await;
    }

    for (case_index, (path, headers)) in [
        ("/openai/v1/models".to_owned(), {
            let mut headers = HeaderMap::new();
            headers.insert("x-api-key", HeaderValue::from_str(key).unwrap());
            headers
        }),
        (format!("/anthropic/v1/models?key={key}"), HeaderMap::new()),
        ("/gemini/v1beta/models".to_owned(), {
            let mut headers = HeaderMap::new();
            headers.insert("x-api-key", HeaderValue::from_str(key).unwrap());
            headers
        }),
    ]
    .into_iter()
    .enumerate()
    {
        let (response, _) = fixture
            .request(Method::GET, &path, headers, Body::empty())
            .await;
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "case {case_index}"
        );
        let _ = json_body(response).await;
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_auth_router_preserves_duplicates_and_rejects_bad_values_without_leakage() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-auth-conflicts.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let key = fixture.downstream_key();
    let observer = crate::logging::TestEventObserver::default();
    let mut matching = HeaderMap::new();
    matching.append(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("bEaReR   {key}")).unwrap(),
    );
    matching.append(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {key}")).unwrap(),
    );
    let (response, _) = fixture
        .request_with_observer(
            Method::GET,
            &format!("/openai/v1/models?key={key}&key={key}"),
            matching,
            Body::empty(),
            Some(observer.clone()),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let _ = json_body(response).await;
    assert_eq!(observer.events_for("auth.request_accepted").len(), 1);
    assert_eq!(
        observer.events_for("auth.request_accepted")[0].field("credential_position"),
        Some("authorization_header")
    );
    assert!(
        observer.events_for("auth.request_accepted")[0]
            .fields
            .iter()
            .all(|(_, value)| !value.contains(key))
    );

    for (case_index, (path, headers)) in [
        (
            format!("/openai/v1/models?key={key}&key=other-secret"),
            HeaderMap::new(),
        ),
        (format!("/gemini/v1beta/models?key={key}"), {
            let mut headers = HeaderMap::new();
            headers.insert("x-goog-api-key", HeaderValue::from_static("other-secret"));
            headers
        }),
        ("/anthropic/v1/models".to_owned(), {
            let mut headers = bearer_headers(key);
            headers.append("x-api-key", HeaderValue::from_static("other-secret"));
            headers
        }),
        (format!("/openai/v1/models?key={key}"), {
            let mut headers = HeaderMap::new();
            headers.append(
                header::AUTHORIZATION,
                HeaderValue::from_static("Basic other-secret"),
            );
            headers
        }),
        ("/openai/v1/models?key=".to_owned(), bearer_headers(key)),
        ("/anthropic/v1/models".to_owned(), {
            let mut headers = bearer_headers(key);
            headers.append("x-api-key", HeaderValue::from_static(""));
            headers
        }),
        ("/openai/v1/models".to_owned(), {
            let mut headers = bearer_headers(key);
            headers.append(
                header::AUTHORIZATION,
                HeaderValue::from_static("Bearer other-secret"),
            );
            headers
        }),
    ]
    .into_iter()
    .enumerate()
    {
        let (response, _) = fixture
            .request(Method::GET, &path, headers, Body::empty())
            .await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "case {case_index}"
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = json_body(response).await.to_string();
        assert!(!body.contains(key));
        assert!(!body.contains("other-secret"));
    }
    for path in [
        "/openai/v1/models?key=%FF",
        "/anthropic/v1/models?key=%",
        "/gemini/v1beta/models?key=%00",
    ] {
        let (response, _) = fixture
            .request(Method::GET, path, HeaderMap::new(), Body::empty())
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        let _ = json_body(response).await;
    }
    let (response, _) = fixture
        .request(
            Method::GET,
            "/openai/v1/models?key=raspberry",
            HeaderMap::new(),
            Body::empty(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let _ = json_body(response).await;
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_auth_router_gemini_bearer_executes_one_upstream_request() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":"ok"}]}}],
        "usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1,"totalTokenCount":3}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-auth-gemini-bearer.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:generateContent",
        fixture.requested_model()
    );
    let mut headers = bearer_headers(fixture.downstream_key());
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let (response, request_id) = fixture
        .request(
            Method::POST,
            &path,
            headers,
            Body::from(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-request-id"], request_id);
    let body = json_body(response).await;
    assert_eq!(body["candidates"][0]["content"]["parts"][0]["text"], "ok");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_models_local_list_detail_and_404_share_projection_without_evidence() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-models-local-projection.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let mut request_ids = Vec::new();
    for protocol in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let pagination = match protocol {
            DownstreamProtocol::Anthropic => "?limit=1",
            DownstreamProtocol::Gemini => "?pageSize=1&alt=json",
            _ => "",
        };
        let (response, request_id) = directory_request(
            &fixture,
            protocol,
            &format!("/models{pagination}"),
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "{protocol:?}");
        request_ids.push(request_id);
        let list = json_body(response).await;
        let listed = match protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => list["data"][0].clone(),
            DownstreamProtocol::Anthropic => {
                assert_eq!(list["has_more"], false);
                assert_eq!(list["first_id"], fixture.requested_model());
                assert_eq!(list["last_id"], fixture.requested_model());
                list["data"][0].clone()
            }
            DownstreamProtocol::Gemini => {
                assert!(list.get("nextPageToken").is_none());
                list["models"][0].clone()
            }
        };
        let (detail_response, detail_id) = directory_request(
            &fixture,
            protocol,
            &format!("/models/{}", fixture.requested_model()),
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(detail_response.status(), StatusCode::OK, "{protocol:?}");
        request_ids.push(detail_id);
        assert_eq!(json_body(detail_response).await, listed);

        let observer = crate::logging::TestEventObserver::default();
        let (missing_response, missing_id) = directory_request(
            &fixture,
            protocol,
            "/models/not-visible-or-present",
            bearer_headers(fixture.downstream_key()),
            Some(observer.clone()),
        )
        .await;
        assert_eq!(
            missing_response.status(),
            StatusCode::NOT_FOUND,
            "{protocol:?}"
        );
        assert_eq!(
            missing_response.headers()[header::CACHE_CONTROL],
            "no-store"
        );
        assert_eq!(
            missing_response.headers()["x-content-type-options"],
            "nosniff"
        );
        if protocol == DownstreamProtocol::Anthropic {
            assert_eq!(missing_response.headers()["request-id"], missing_id);
        }
        let missing = json_body(missing_response).await;
        match protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                assert_eq!(missing["error"]["code"], "model_not_found");
                assert_eq!(missing["error"]["type"], "invalid_request_error");
            }
            DownstreamProtocol::Anthropic => {
                assert_eq!(missing["error"]["code"], "model_not_found");
                assert_eq!(missing["error"]["type"], "not_found_error");
            }
            DownstreamProtocol::Gemini => {
                assert_eq!(missing["error"]["status"], "NOT_FOUND");
                assert_eq!(missing["error"]["code"], 404);
            }
        }
        assert!(!missing.to_string().contains("upstream-image-model"));
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].field("request_status"), Some("ERROR"));
        assert_eq!(completed[0].field("stage"), Some("capability"));
        assert_eq!(completed[0].field("downstream_http_status"), Some("404"));
        assert_eq!(completed[0].field("error_code"), None);
        assert_eq!(
            completed[0].field("downstream_protocol"),
            Some(match protocol {
                DownstreamProtocol::Openai => "openai",
                DownstreamProtocol::Responses => "responses",
                DownstreamProtocol::Anthropic => "anthropic",
                DownstreamProtocol::Gemini => "gemini",
            })
        );
        request_ids.push(missing_id);
    }
    fixture.app_state().flush_request_records().await;
    for request_id in request_ids {
        assert!(
            QueryV2Repository::get_request(fixture.database(), request_id)
                .await
                .is_err(),
            "local directory call must not persist generation Evidence"
        );
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

async fn update_directory_key(fixture: &ImageRouterFixture, payload: UpdateApiKeyMetadataPayload) {
    fixture.update_user_key_metadata(payload).await.unwrap();
}

#[tokio::test]
async fn downstream_api_models_auth_governance_and_hidden_detail_preserve_priority_and_lease() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-models-governance.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let detail = format!("/models/{}", fixture.requested_model());
    let (unauthorized, _) = directory_request(
        &fixture,
        DownstreamProtocol::Gemini,
        "/models/missing",
        HeaderMap::new(),
        None,
    )
    .await;
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let _ = json_body(unauthorized).await;
    for (headers, expected) in [
        (HeaderMap::new(), StatusCode::UNAUTHORIZED),
        (
            bearer_headers(fixture.downstream_key()),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (response, _) = directory_request(
            &fixture,
            DownstreamProtocol::Gemini,
            "/models/invalid//segment",
            headers,
            None,
        )
        .await;
        assert_eq!(response.status(), expected);
        let _ = json_body(response).await;
    }
    update_directory_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            max_concurrent_requests: Some(Some(1)),
            ..Default::default()
        },
    )
    .await;
    for (path, expected) in [
        (detail.as_str(), StatusCode::OK),
        ("/models/missing", StatusCode::NOT_FOUND),
        ("/models?pageSize=0", StatusCode::BAD_REQUEST),
        (detail.as_str(), StatusCode::OK),
    ] {
        let (response, _) = directory_request(
            &fixture,
            DownstreamProtocol::Gemini,
            path,
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(response.status(), expected);
        let _ = json_body(response).await;
    }
    fixture.revoke_group_access().await;
    let (hidden, _) = directory_request(
        &fixture,
        DownstreamProtocol::Gemini,
        &detail,
        bearer_headers(fixture.downstream_key()),
        None,
    )
    .await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let hidden_body = json_body(hidden).await;
    assert_eq!(hidden_body["error"]["status"], "NOT_FOUND");
    update_directory_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            is_enabled: Some(false),
            ..Default::default()
        },
    )
    .await;
    let (disabled, _) = directory_request(
        &fixture,
        DownstreamProtocol::Gemini,
        &detail,
        bearer_headers(fixture.downstream_key()),
        None,
    )
    .await;
    assert_eq!(disabled.status(), StatusCode::FORBIDDEN);
    let _ = json_body(disabled).await;
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_models_user_rpm_precedes_hidden_detail() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-models-rate-limit.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    update_directory_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            rate_limit_rpm: Some(Some(1)),
            ..Default::default()
        },
    )
    .await;
    for expected in [StatusCode::NOT_FOUND, StatusCode::TOO_MANY_REQUESTS] {
        let (response, _) = directory_request(
            &fixture,
            DownstreamProtocol::Gemini,
            "/models/hidden",
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(response.status(), expected);
        let _ = json_body(response).await;
    }
    assert_eq!(
        fixture
            .app_state()
            .user_governance()
            .snapshot(fixture.downstream_user_id())
            .await
            .unwrap()
            .minute_request_count,
        1
    );
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_models_cancellation_releases_the_user_lease() {
    use std::time::Duration;

    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-models-cancellation.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    update_directory_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            max_concurrent_requests: Some(Some(1)),
            ..Default::default()
        },
    )
    .await;
    let pause = LocalModelsPause {
        entered: Arc::new(tokio::sync::Notify::new()),
        resume: Arc::new(tokio::sync::Notify::new()),
    };
    let observer = crate::logging::TestEventObserver::default();
    let mut request = Request::builder()
        .method(Method::GET)
        .uri("/models")
        .body(Body::empty())
        .unwrap();
    *request.headers_mut() = bearer_headers(fixture.downstream_key());
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
    ));
    request.extensions_mut().insert(pause.clone());
    request.extensions_mut().insert(observer.clone());
    let router = create_directory_test_router(
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        fixture.app_state(),
        DownstreamProtocol::Gemini,
    )
    .with_state(Arc::clone(fixture.app_state()));
    let task = tokio::spawn(async move { router.oneshot(request).await });
    pause.entered.notified().await;
    assert_eq!(
        fixture
            .app_state()
            .user_governance()
            .snapshot(fixture.downstream_user_id())
            .await
            .unwrap()
            .current_concurrency,
        1
    );
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = fixture
                .app_state()
                .user_governance()
                .snapshot(fixture.downstream_user_id())
                .await
                .unwrap();
            if snapshot.current_concurrency == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("directory lease must release after cancellation");
    let completed = observer.events_for("proxy.request_completed");
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].field("request_status"), Some("CANCELLED"));
    let (response, _) = directory_request(
        &fixture,
        DownstreamProtocol::Gemini,
        "/models",
        bearer_headers(fixture.downstream_key()),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let _ = json_body(response).await;
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn group_revocation_before_directory_admission_cannot_reuse_the_old_allow_snapshot() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-models-group-revoke.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let pause = LocalModelsPause {
        entered: Arc::new(tokio::sync::Notify::new()),
        resume: Arc::new(tokio::sync::Notify::new()),
    };
    let mut request = Request::builder()
        .method(Method::GET)
        .uri("/models")
        .body(Body::empty())
        .unwrap();
    *request.headers_mut() = bearer_headers(fixture.downstream_key());
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
    ));
    request.extensions_mut().insert(pause.clone());
    let router = create_directory_test_router(
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        fixture.app_state(),
        DownstreamProtocol::Gemini,
    )
    .with_state(Arc::clone(fixture.app_state()));
    let task = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
    pause.entered.notified().await;
    fixture.revoke_group_access().await;
    pause.resume.notify_one();
    let response = task.await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await["models"], serde_json::json!([]));
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_models_native_http_pages_cover_the_current_filtered_view() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-models-http-pages.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    for name in ["a", "z"] {
        fixture
            .app_state()
            .admin()
            .model
            .create_model(CreateModelInput {
                provider_id: fixture.provider_id(),
                public_name: name.to_owned(),
                upstream_model_name: format!("upstream-{name}"),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
                default_image_tool_model_id: None,
                billing_profiles: Vec::new(),
            })
            .await
            .unwrap();
    }
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;

    let mut anthropic_ids = Vec::new();
    let mut after_id: Option<String> = None;
    for _ in 0..4 {
        let path = after_id.as_ref().map_or_else(
            || "/models?limit=1".to_owned(),
            |id| format!("/models?limit=1&after_id={id}"),
        );
        let (response, _) = directory_request(
            &fixture,
            DownstreamProtocol::Anthropic,
            &path,
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        let id = body["data"][0]["id"].as_str().unwrap().to_owned();
        anthropic_ids.push(id.clone());
        if body["has_more"] == false {
            assert_eq!(body["last_id"], id);
            break;
        }
        after_id = Some(id);
    }
    assert_eq!(anthropic_ids.len(), 3);
    assert!(anthropic_ids.windows(2).all(|pair| pair[0] < pair[1]));

    let mut gemini_ids = Vec::new();
    let mut page_token: Option<String> = None;
    for _ in 0..4 {
        let path = page_token.as_ref().map_or_else(
            || "/models?pageSize=1".to_owned(),
            |token| format!("/models?pageSize=1&pageToken={token}"),
        );
        let (response, _) = directory_request(
            &fixture,
            DownstreamProtocol::Gemini,
            &path,
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        let name = body["models"][0]["name"].as_str().unwrap();
        gemini_ids.push(name.strip_prefix("models/").unwrap().to_owned());
        page_token = body
            .get("nextPageToken")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if page_token.is_none() {
            break;
        }
    }
    assert_eq!(gemini_ids, anthropic_ids);
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_surface_dynamic_directory_errors_keep_one_protocol_identity() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-surface-dynamic.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    for (case_index, (path, headers, expected_status, expected_protocol)) in [
        (
            "/models",
            {
                let mut headers = HeaderMap::new();
                headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
                headers
            },
            StatusCode::UNAUTHORIZED,
            "anthropic",
        ),
        (
            "/models",
            {
                let mut headers = HeaderMap::new();
                headers.insert("x-goog-api-key", HeaderValue::from_static("unknown-key"));
                headers
            },
            StatusCode::UNAUTHORIZED,
            "gemini",
        ),
        (
            "/models?key=unknown-key",
            HeaderMap::new(),
            StatusCode::UNAUTHORIZED,
            "gemini",
        ),
        (
            "/models",
            {
                let mut headers = HeaderMap::new();
                headers.insert(
                    header::AUTHORIZATION,
                    HeaderValue::from_static("Bearer unknown-key"),
                );
                headers
            },
            StatusCode::UNAUTHORIZED,
            "openai",
        ),
        (
            "/models",
            {
                let mut headers = HeaderMap::new();
                headers.insert("x-api-key", HeaderValue::from_static("same-unknown-key"));
                headers.insert(
                    "x-goog-api-key",
                    HeaderValue::from_static("same-unknown-key"),
                );
                headers
            },
            StatusCode::BAD_REQUEST,
            "openai",
        ),
        (
            "/models?key=%FF",
            HeaderMap::new(),
            StatusCode::BAD_REQUEST,
            "openai",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let observer = crate::logging::TestEventObserver::default();
        let (response, request_id) = dynamic_surface_request(
            &fixture,
            Method::GET,
            path,
            headers,
            true,
            Some(observer.clone()),
        )
        .await;
        assert_eq!(response.status(), expected_status, "case {case_index}");
        assert_eq!(response.headers()["x-request-id"], request_id);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        if expected_protocol == "anthropic" {
            assert_eq!(response.headers()["request-id"], request_id);
        }
        let body = json_body(response).await;
        if expected_protocol == "gemini" {
            assert_eq!(body["error"]["status"], "UNAUTHENTICATED");
        } else if expected_protocol == "anthropic" {
            assert_eq!(body["type"], "error");
        } else {
            assert!(body["error"]["code"].is_string());
        }
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1, "case {case_index}");
        assert_eq!(
            completed[0].field("downstream_protocol"),
            Some(expected_protocol)
        );
        assert_eq!(observer.events_for("proxy.request_received").len(), 1);
    }
    for (protocol, native_header) in [
        (DownstreamProtocol::Anthropic, "x-api-key"),
        (DownstreamProtocol::Gemini, "x-goog-api-key"),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(
            native_header,
            HeaderValue::from_str(fixture.downstream_key()).unwrap(),
        );
        let observer = crate::logging::TestEventObserver::default();
        let (response, _) = dynamic_surface_request(
            &fixture,
            Method::GET,
            "/models",
            headers,
            true,
            Some(observer.clone()),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert!(if protocol == DownstreamProtocol::Anthropic {
            body["data"].is_array()
        } else {
            body["models"].is_array()
        });
        let expected = if protocol == DownstreamProtocol::Anthropic {
            "anthropic"
        } else {
            "gemini"
        };
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].field("downstream_protocol"), Some(expected));
    }
    assert!(upstream.requests().await.is_empty());
    assert_eq!(
        fixture
            .app_state()
            .proxy_lifecycle()
            .lifecycle_snapshot()
            .proxy_requests
            .active,
        0
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_surface_responses_fallback_client_identity_and_shutdown_keep_context() {
    use crate::service::lifecycle::ShutdownCause;

    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-surface-early-errors.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    for (method, path, expected_status, expected_protocol) in [
        (
            Method::POST,
            "/openai/responses",
            StatusCode::UNAUTHORIZED,
            "responses",
        ),
        (
            Method::GET,
            "/openai/responses",
            StatusCode::METHOD_NOT_ALLOWED,
            "responses",
        ),
        (
            Method::GET,
            "/anthropic/unknown",
            StatusCode::NOT_FOUND,
            "anthropic",
        ),
    ] {
        let observer = crate::logging::TestEventObserver::default();
        let (response, _) = dynamic_surface_request(
            &fixture,
            method,
            path,
            HeaderMap::new(),
            true,
            Some(observer.clone()),
        )
        .await;
        assert_eq!(response.status(), expected_status);
        let _ = json_body(response).await;
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1);
        assert_eq!(
            completed[0].field("downstream_protocol"),
            Some(expected_protocol)
        );
    }

    let mut wrong_method_hint = HeaderMap::new();
    wrong_method_hint.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    let (wrong_method, _) = dynamic_surface_request(
        &fixture,
        Method::PUT,
        "/models",
        wrong_method_hint,
        true,
        None,
    )
    .await;
    assert_eq!(wrong_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(json_body(wrong_method).await["type"], "error");

    let mut anthropic_hint = HeaderMap::new();
    anthropic_hint.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    let (identity_error, request_id) = dynamic_surface_request(
        &fixture,
        Method::GET,
        "/models",
        anthropic_hint,
        false,
        None,
    )
    .await;
    assert_eq!(identity_error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(identity_error.headers()["request-id"], request_id);
    assert_eq!(json_body(identity_error).await["type"], "error");

    let mut preflight = HeaderMap::new();
    preflight.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://example.test"),
    );
    preflight.insert(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        HeaderValue::from_static("GET"),
    );
    preflight.insert(
        header::ACCESS_CONTROL_REQUEST_HEADERS,
        HeaderValue::from_static("x-api-key"),
    );
    let (preflight_response, _) =
        dynamic_surface_request(&fixture, Method::OPTIONS, "/models", preflight, true, None).await;
    assert!(preflight_response.status().is_success());
    assert_eq!(
        preflight_response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "*"
    );
    assert_eq!(
        preflight_response.headers()[header::CACHE_CONTROL],
        "no-store"
    );

    fixture
        .app_state()
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);
    let mut gemini_hint = HeaderMap::new();
    gemini_hint.insert("x-goog-api-key", HeaderValue::from_static("unknown-key"));
    let (shutdown, _) =
        dynamic_surface_request(&fixture, Method::GET, "/models", gemini_hint, true, None).await;
    assert_eq!(shutdown.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_body(shutdown).await["error"]["status"], "UNAVAILABLE");
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}
