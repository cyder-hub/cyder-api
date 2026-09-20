use super::*;

fn conversation_capability() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([ModelCapability::Conversation])
}

#[tokio::test]
async fn siliconflow_chat_nonstream_dispatches_documented_controls_once() {
    let upstream = MockUpstream::spawn(json!({
        "id":"chatcmpl-siliconflow",
        "object":"chat.completion",
        "created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"answer","reasoning_content":"think"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-chat.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        conversation_capability(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({
                "model":fixture.requested_model,
                "messages":[{"role":"user","content":"hi"}],
                "stream":false,
                "enable_thinking":true,
                "thinking_budget":128,
                "reasoning_effort":"max",
                "top_k":50,
                "min_p":0.1
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["choices"][0]["message"]["content"], "answer");

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::POST);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["stream"], false);
    assert_eq!(wire["enable_thinking"], true);
    assert_eq!(wire["thinking_budget"], 128);
    assert_eq!(wire["reasoning_effort"], "max");
    assert_eq!(wire["top_k"], 50);
    assert_eq!(wire["min_p"], 0.1);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_messages_stream_uses_fixed_path_bearer_and_real_terminal() {
    let sse = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg-sf\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"upstream-image-model\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":2,\"output_tokens\":0}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"answer\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"input_tokens\":2,\"output_tokens\":1}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-messages-stream.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        conversation_capability(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/anthropic/v1/messages",
            json!({
                "model":fixture.requested_model,
                "messages":[{"role":"user","content":[
                    {"type":"text","text":"describe"},
                    {"type":"image","source":{"type":"url","url":"https://example.test/image.png"}}
                ]}],
                "max_tokens":64,
                "stream":true,
                "thinking":{"type":"enabled","budget_tokens":0}
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(CONTENT_TYPE).unwrap(),
        "text/event-stream"
    );
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let downstream = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(downstream.contains("message_stop"), "{downstream}");

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::POST);
    assert_eq!(requests[0].path, "/v1/messages");
    assert_eq!(requests[0].query, None);
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["stream"], true);
    assert_eq!(
        wire["thinking"],
        json!({"type":"enabled","budget_tokens":0})
    );
    assert_eq!(
        wire["messages"][0]["content"][1]["source"]["url"],
        "https://example.test/image.png"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_chat_stream_forwards_platform_sse_terminal() {
    let sse = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-chat-stream.sse"
    ));
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse)).await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-chat-stream.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        conversation_capability(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({
                "model":fixture.requested_model,
                "messages":[{"role":"user","content":"hi"}],
                "stream":true,
                "enable_thinking":true,
                "thinking_budget":128
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let downstream = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(downstream.contains("[DONE]"), "{downstream}");
    assert!(downstream.contains("answer"), "{downstream}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["stream"], true);
    assert_eq!(wire["stream_options"]["include_usage"], true);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_messages_nonstream_uses_platform_response_contract() {
    let upstream = MockUpstream::spawn(json!({
        "id":"msg-siliconflow",
        "type":"message",
        "role":"assistant",
        "model":"upstream-image-model",
        "content":[{"type":"text","text":"answer"}],
        "stop_reason":"end_turn",
        "stop_sequence":null,
        "usage":{"input_tokens":2,"output_tokens":1}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-messages.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        conversation_capability(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/anthropic/v1/messages",
            json!({
                "model":fixture.requested_model,
                "messages":[{"role":"user","content":"hi"}],
                "max_tokens":64,
                "stream":false
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["content"][0]["text"], "answer");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/messages");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["stream"], false);

    upstream.stop().await;
    fixture.close().await;
}
