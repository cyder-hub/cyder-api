use super::*;

#[tokio::test]
async fn r105_r109_xai_responses_dispatches_one_frozen_bearer_request() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp_synthetic","object":"response","status":"completed",
        "model":"upstream-image-model","output":[{"id":"msg_1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"answer"}]}],
        "usage":{"input_tokens":20,"input_tokens_details":{"cached_tokens":4},"output_tokens":30,"output_tokens_details":{"reasoning_tokens":12},"total_tokens":50}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-xai-responses.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/responses/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"hello","max_output_tokens":64,"store":false
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["output"][0]["content"][0]["text"], "answer");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::POST);
    assert_eq!(requests[0].path, "/v1/responses");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    assert!(!requests[0].headers.contains_key("x-api-key"));
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["max_output_tokens"], 64);
    assert_eq!(wire["store"], false);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_chat_stream_forwards_terminal_usage_on_one_dispatch() {
    let sse = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r105_r109/xai-chat-stream.sse"
    ));
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-xai-chat.sqlite",
        ChannelType::Xai,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (response, _) = fixture.post_json("/openai/v1/chat/completions", json!({
        "model":fixture.requested_model,"messages":[{"role":"user","content":"hello"}],"max_tokens":64,"stream":true
    })).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let downstream = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(downstream.contains("[DONE]"), "{downstream}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["max_tokens"], 64);
    assert_eq!(wire["stream"], true);
    assert_eq!(wire["stream_options"]["include_usage"], true);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_incompatible_budget_and_hosted_search_dispatch_zero_times() {
    let upstream = MockUpstream::spawn(json!({"id":"unexpected"})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-xai-reject.sqlite",
        ChannelType::Xai,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    for payload in [
        json!({"model":fixture.requested_model,"input":"hello","max_output_tokens":64}),
        json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hello"}],"tools":[{"type":"web_search_preview"}]}),
    ] {
        let path = if payload.get("input").is_some() {
            "/responses/v1/responses"
        } else {
            "/openai/v1/chat/completions"
        };
        let (response, _) = fixture.post_json(path, payload).await;
        assert!(!response.status().is_success());
    }
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_upstream_error_and_truncated_stream_keep_one_dispatch_evidence() {
    let upstream = MockUpstream::spawn_raw_status(
        StatusCode::BAD_REQUEST,
        "application/json",
        Bytes::from_static(
            br#"{"error":{"type":"invalid_request_error","message":"synthetic upstream refusal"}}"#,
        ),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-xai-upstream-error.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/responses/v1/responses",
            json!({"model":fixture.requested_model,"input":"hello"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert!(!status.is_success(), "{body}");
    assert!(body.get("error").is_some(), "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;

    let truncated = concat!(
        "data: {\"id\":\"chat_synthetic\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"synthetic\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n"
    );
    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        Bytes::from_static(truncated.as_bytes()),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-xai-truncated.sqlite",
        ChannelType::Xai,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (response, _) = fixture.post_json("/openai/v1/chat/completions", json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hello"}],"stream":true})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let downstream = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(downstream.contains("partial"), "{downstream}");
    assert!(
        downstream.contains("upstream_response_error"),
        "{downstream}"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}
