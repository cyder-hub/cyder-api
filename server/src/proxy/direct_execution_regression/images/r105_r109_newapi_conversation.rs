use super::*;

#[tokio::test]
async fn r105_r109_newapi_four_public_conversation_paths_dispatch_once_with_bearer() {
    let responses = [
        json!({"id":"chat_1","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7},"plugin_runtime":"synthetic-relay","async":false}),
        json!({"id":"resp_1","object":"response","status":"completed","model":"upstream-image-model","output":[{"id":"msg_1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"answer"}]}],"usage":{"input_tokens":5,"output_tokens":2,"total_tokens":7}}),
        json!({"id":"msg_1","type":"message","role":"assistant","model":"upstream-image-model","content":[{"type":"text","text":"answer"}],"stop_reason":"end_turn","usage":{"input_tokens":5,"output_tokens":2}}),
        json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":"answer"}]}}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":2,"totalTokenCount":7}}),
    ];
    for (index, (api, route, upstream_path, request)) in [
        (
            ChannelApiId::ChatCompletions,
            "/openai/v1/chat/completions".to_string(),
            "/v1/chat/completions",
            json!({"messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            ChannelApiId::Responses,
            "/responses/v1/responses".to_string(),
            "/v1/responses",
            json!({"input":"hello","store":false}),
        ),
        (
            ChannelApiId::Messages,
            "/anthropic/v1/messages".to_string(),
            "/v1/messages",
            json!({"messages":[{"role":"user","content":"hello"}],"max_tokens":64}),
        ),
        (
            ChannelApiId::GenerateContent,
            String::new(),
            "/v1beta/models/upstream-image-model:generateContent",
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let upstream = MockUpstream::spawn(responses[index].clone()).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("r10509-newapi-conversation-{index}.sqlite"),
            ChannelType::NewApi,
            api,
            &upstream.base_url,
        )
        .await;
        let route = if api == ChannelApiId::GenerateContent {
            format!(
                "/gemini/v1beta/models/{}:generateContent",
                fixture.requested_model
            )
        } else {
            route
        };
        let mut request = request;
        if api != ChannelApiId::GenerateContent {
            request["model"] = json!(fixture.requested_model);
        }
        let (response, _) = if api == ChannelApiId::GenerateContent {
            fixture.post_gemini_json(&route, request).await
        } else {
            fixture.post_json(&route, request).await
        };
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{api:?}: {body}");
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1, "{api:?}");
        assert_eq!(requests[0].path, upstream_path);
        assert_eq!(
            requests[0].headers.get("authorization").unwrap(),
            "Bearer r102-image-provider-secret"
        );
        assert!(!requests[0].headers.contains_key("x-api-key"));
        assert!(!requests[0].headers.contains_key("x-goog-api-key"));
        let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
        if api != ChannelApiId::GenerateContent {
            assert_eq!(wire["model"], "upstream-image-model");
        }
        assert_eq!(requests[0].method, Method::POST);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_newapi_gemini_sse_uses_exact_action_query_and_terminal_usage() {
    let sse = concat!(
        "data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"answer\"}]}}]}\n\n",
        "data: {\"candidates\":[{\"index\":0,\"finishReason\":\"STOP\",\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"answer\"}]}}],\"usageMetadata\":{\"promptTokenCount\":5,\"candidatesTokenCount\":2,\"totalTokenCount\":7}}\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-newapi-gemini-sse.sqlite",
        ChannelType::NewApi,
        ChannelApiId::GenerateContent,
        &upstream.base_url,
    )
    .await;
    let route = format!(
        "/gemini/v1beta/models/{}:streamGenerateContent?alt=sse",
        fixture.requested_model
    );
    let (response, _) = fixture
        .post_gemini_json(
            &route,
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let downstream = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(downstream.contains("answer"), "{downstream}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/v1beta/models/upstream-image-model:streamGenerateContent"
    );
    assert_eq!(requests[0].query.as_deref(), Some("alt=sse"));
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_async_and_hosted_search_refuse_before_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unexpected":true})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-newapi-reject.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
    )
    .await;
    for control in [
        json!({"background":true}),
        json!({"tools":[{"type":"web_search_preview"}]}),
    ] {
        let mut request = json!({"model":fixture.requested_model,"input":"hello"});
        request
            .as_object_mut()
            .unwrap()
            .extend(control.as_object().unwrap().clone());
        let (response, _) = fixture.post_json("/responses/v1/responses", request).await;
        assert!(!response.status().is_success());
    }
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_upstream_error_and_task_only_result_never_trigger_another_dispatch() {
    for (index, status, body) in [
        (0, StatusCode::UNPROCESSABLE_ENTITY, br#"{"error":{"message":"synthetic unsupported model option","type":"invalid_request_error","code":"unsupported_option"}}"#.as_slice()),
        (1, StatusCode::ACCEPTED, br#"{"task_id":"synthetic-task-1","status":"processing"}"#.as_slice()),
    ] {
        let upstream = MockUpstream::spawn_raw_status(status, "application/json", Bytes::copy_from_slice(body)).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(&format!("r10509-newapi-error-{index}.sqlite"), ChannelType::NewApi, ChannelApiId::ChatCompletions, &upstream.base_url).await;
        let (response, _) = fixture.post_json("/openai/v1/chat/completions", json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hello"}]})).await;
        let (downstream_status, downstream_body) = consume(response).await;
        assert!(!downstream_status.is_success() || downstream_status == StatusCode::ACCEPTED, "{downstream_body}");
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}
