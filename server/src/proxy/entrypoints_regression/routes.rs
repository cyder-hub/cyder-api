use super::*;
use crate::proxy::endpoint_contract::{HttpMethod, ProtocolPolicy, published_routes};
use cyder_domain::channel::ChannelApiId;

#[tokio::test]
async fn downstream_api_routes_all_66_semantic_paths_reach_their_protocol_auth() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-all-routes.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let routes = published_routes();
    assert_eq!(routes.len(), 66);
    for route in routes {
        let path = route.path.replace("{id}", "sample/model");
        let method = match route.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
        };
        let expected_protocol = match route.protocol_policy {
            ProtocolPolicy::Fixed(protocol) => protocol,
            ProtocolPolicy::AggregateModels => DownstreamProtocol::Openai,
        };
        let (response, request_id) = fixture
            .request(method, &path, HeaderMap::new(), Body::from("{}"))
            .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(response.headers()["x-request-id"], request_id, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-store",
            "{path}"
        );
        let body = json_body(response).await;
        match expected_protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                assert_eq!(
                    body["error"]["code"], "authentication_error",
                    "{path}: {body}"
                );
            }
            DownstreamProtocol::Anthropic => {
                assert_eq!(body["type"], "error", "{path}: {body}");
                assert_eq!(body["request_id"], request_id, "{path}: {body}");
            }
            DownstreamProtocol::Gemini => {
                assert_eq!(body["error"]["status"], "UNAUTHENTICATED", "{path}: {body}");
            }
        }
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_routes_reject_retired_and_unpublished_paths() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-negative-routes.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    for path in [
        "/responses/models",
        "/responses/v1/models",
        "/responses/responses",
        "/responses/v1/responses",
        "/v1beta/chat/completions",
        "/v1beta/responses",
        "/v1beta/messages",
        "/openai/v1beta/models",
        "/anthropic/v1beta/messages",
        "/openai/messages",
        "/anthropic/responses",
        "/gemini/chat/completions",
        "/chat/completion",
        "/chat/completions/",
        "/models/",
        "/v2/models",
        "/v1/v1/models",
        "/api/chat",
        "/ollama/models",
    ] {
        let (response, _) = fixture
            .request(Method::GET, path, HeaderMap::new(), Body::empty())
            .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_routes_405_allow_head_and_cors_preflight() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-methods.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    for (method, path, allow) in [
        (Method::GET, "/openai/responses", "POST"),
        (Method::PUT, "/models", "GET, HEAD"),
        (Method::PUT, "/models/p/m", "GET, HEAD, POST"),
        (Method::GET, "/chat/completions", "POST"),
    ] {
        let (response, _) = fixture
            .request(method, path, HeaderMap::new(), Body::empty())
            .await;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
        assert_eq!(response.headers()[header::ALLOW], allow, "{path}");
    }
    let (head, _) = fixture
        .request(Method::HEAD, "/models", HeaderMap::new(), Body::empty())
        .await;
    assert_eq!(head.status(), StatusCode::UNAUTHORIZED);
    assert!(
        to_bytes(head.into_body(), usize::MAX)
            .await
            .unwrap()
            .is_empty()
    );

    let mut headers = HeaderMap::new();
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://example.test"),
    );
    headers.insert(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        HeaderValue::from_static("POST"),
    );
    let (preflight, _) = fixture
        .request(Method::OPTIONS, "/responses", headers, Body::empty())
        .await;
    assert!(preflight.status().is_success());
    assert_eq!(
        preflight.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "*"
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_routes_use_only_the_fixed_ai_root() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-base-paths.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    for (path, expected_status) in [
        ("/ai/openai/responses", StatusCode::UNAUTHORIZED),
        ("/ai/v1/models", StatusCode::UNAUTHORIZED),
        ("/gateway/openai/responses", StatusCode::NOT_FOUND),
        ("/gateway/v1/models", StatusCode::NOT_FOUND),
        ("/openai/responses", StatusCode::NOT_FOUND),
        ("/v1/models", StatusCode::NOT_FOUND),
    ] {
        let method = if path.ends_with("models") {
            Method::GET
        } else {
            Method::POST
        };
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = create_application_router(
            Arc::clone(fixture.app_state()),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(Arc::clone(fixture.app_state()))
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), expected_status, "{path}");
        assert_eq!(
            response.headers().contains_key("x-request-id"),
            expected_status == StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_routes_gemini_invalid_action_authenticates_first() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-gemini-action.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    for path in [
        "/models/p/m",
        "/models/:generateContent",
        "/models/p/m:",
        "/models/p/m:unknown",
        "/models/p//m:countTokens",
    ] {
        let (missing, _) = fixture
            .request(Method::POST, path, HeaderMap::new(), Body::empty())
            .await;
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED, "{path}");
        let (invalid, _) = fixture
            .request(
                Method::POST,
                path,
                bearer_headers(fixture.downstream_key()),
                Body::empty(),
            )
            .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_routes_aggregate_responses_dispatches_once_to_upstream() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "id":"resp_aggregate","object":"response","status":"completed",
        "model":"upstream-image-model","output":[],
        "usage":{"input_tokens":1,"output_tokens":0,"total_tokens":1}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "downstream-api-aggregate-responses.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/responses",
            serde_json::json!({"model":fixture.requested_model(),"input":"hello","store":false}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await["object"], "response");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/responses");
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_routes_detail_decodes_nested_model_id_once() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-detail-path.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let headers = bearer_headers(fixture.downstream_key());
    let (list, _) = fixture
        .request(Method::GET, "/models", headers.clone(), Body::empty())
        .await;
    assert_eq!(list.status(), StatusCode::OK);
    let list = json_body(list).await;
    let id = list["data"][0]["id"].as_str().unwrap();
    assert!(id.contains('/'));
    for path in [
        format!("/models/{id}"),
        format!("/models/{}", id.replace('/', "%2F")),
    ] {
        let (detail, _) = fixture
            .request(Method::GET, &path, headers.clone(), Body::empty())
            .await;
        assert_eq!(detail.status(), StatusCode::OK, "{path}");
        assert_eq!(json_body(detail).await["id"], id, "{path}");
    }
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}
