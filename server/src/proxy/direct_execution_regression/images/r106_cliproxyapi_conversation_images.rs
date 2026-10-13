use super::*;

fn conversation_image_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([
        ModelCapability::Conversation,
        ModelCapability::ConversationImageOutput,
    ])
}

async fn persisted_image_results(
    fixture: &ImageRouterFixture,
    request_id: &str,
) -> Vec<cyder_database::query_v2::RequestImageResultV2> {
    fixture.app_state.flush_request_records().await;
    let request =
        QueryV2Repository::get_request(fixture.app_state.database(), request_id.to_owned())
            .await
            .unwrap();
    assert_eq!(request.request_count, 1);
    QueryV2Repository::load_image_results(fixture.app_state.database(), request.record_id)
        .await
        .unwrap()
}

#[tokio::test]
async fn cli_gemini_native_conversation_persists_final_and_thought_without_second_dispatch() {
    let upstream = MockUpstream::spawn(json!({
        "candidates":[{
            "index":0,
            "finishReason":"STOP",
            "content":{"role":"model","parts":[
                {"text":"made two image parts"},
                {"inlineData":{"mimeType":"image/png","data":"RklOQUw="}},
                {"thought":true,"thoughtSignature":"sig-1","inlineData":{"mimeType":"image/png","data":"VEhPVUdIVA=="}}
            ]}
        }],
        "usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7,"totalTokenCount":18}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cli-gemini-native-image.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:generateContent",
        fixture.requested_model
    );
    let (response, request_id) = fixture
        .post_gemini_json(
            &path,
            json!({
                "contents":[{"role":"user","parts":[{"text":"draw"}]}],
                "generationConfig":{"responseModalities":["TEXT","IMAGE"]}
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(
        upstream.requests().await[0].path,
        "/v1beta/models/upstream-image-model:generateContent"
    );
    fixture
        .assert_v20(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let images = persisted_image_results(&fixture, &request_id).await;
    assert_eq!(images.len(), 2);
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class == "FINAL")
            .count(),
        1
    );
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class == "THOUGHT")
            .count(),
        1
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cli_gemini_native_stream_promotes_preview_once_and_preserves_thought_class() {
    let sse = concat!(
        "data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"inlineData\":{\"mimeType\":\"image/png\",\"data\":\"UFJFVklFVw==\"}},{\"thought\":true,\"thoughtSignature\":\"sig-stream\",\"inlineData\":{\"mimeType\":\"image/png\",\"data\":\"VEhPVUdIVA==\"}}]}}]}\n\n",
        "data: {\"candidates\":[{\"index\":0,\"finishReason\":\"STOP\",\"content\":{\"role\":\"model\",\"parts\":[{\"inlineData\":{\"mimeType\":\"image/png\",\"data\":\"RklOQUw=\"}},{\"thought\":true,\"thoughtSignature\":\"sig-stream\",\"inlineData\":{\"mimeType\":\"image/png\",\"data\":\"VEhPVUdIVA==\"}}]}}],\"usageMetadata\":{\"promptTokenCount\":11,\"candidatesTokenCount\":7,\"totalTokenCount\":18}}\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new(
        "r106-cli-gemini-native-image-stream.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:streamGenerateContent?alt=sse",
        fixture.requested_model
    );
    let (response, request_id) = fixture
        .post_gemini_json(
            &path,
            json!({
                "contents":[{"role":"user","parts":[{"text":"draw"}]}],
                "generationConfig":{"responseModalities":["TEXT","IMAGE"]}
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("finishReason"));
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/v1beta/models/upstream-image-model:streamGenerateContent"
    );
    assert_eq!(requests[0].query.as_deref(), Some("alt=sse"));
    fixture
        .assert_v20(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let images = persisted_image_results(&fixture, &request_id).await;
    assert_eq!(images.len(), 2);
    for class in ["FINAL", "THOUGHT"] {
        assert_eq!(
            images
                .iter()
                .filter(|image| image.result_class == class)
                .count(),
            1,
            "missing {class}: {images:?}"
        );
    }
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cli_responses_hosted_tool_freezes_and_rewrites_the_same_provider_model() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-1",
        "object":"response",
        "created_at":1,
        "status":"completed",
        "model":"upstream-image-model",
        "output":[
            {"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"done"}]},
            {"type":"image_generation_call","id":"call-1","status":"completed","result":"SU1BR0U="}
        ],
        "usage":{"input_tokens":13,"input_tokens_details":{"cached_tokens":0},"output_tokens":5,"total_tokens":18},
        "tool_usage":{"image_gen":{"images":1,"image_tokens":240}}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cli-responses-hosted-image.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("image-tool")
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,
                "input":"draw",
                "tools":[{"type":"image_generation","quality":"high","size":"1024x1024"}]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/responses");
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["tools"][0]["model"], "upstream-image-tool");

    fixture
        .assert_v20(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let images = persisted_image_results(&fixture, &request_id).await;
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].component_ordinal, 2);
    assert_eq!(images[0].result_class, "FINAL");
    let request = QueryV2Repository::get_request(fixture.app_state.database(), request_id.clone())
        .await
        .unwrap();
    let costs =
        QueryV2Repository::load_cost_components(fixture.app_state.database(), request.record_id)
            .await
            .unwrap();
    assert_eq!(
        costs.len(),
        2,
        "main and hosted tool are one request with two components"
    );
    assert!(
        costs
            .iter()
            .any(|component| component.component_ordinal == 1)
    );
    assert!(
        costs
            .iter()
            .any(|component| component.component_ordinal == 2)
    );
    assert!(costs.iter().any(|component| component.model_id == tool_id));
    let quantities =
        QueryV2Repository::load_usage_quantities(fixture.app_state.database(), request.record_id)
            .await
            .unwrap();
    assert!(
        quantities.iter().any(|quantity| {
            quantity.component_ordinal == 1
                && quantity.measure == "TOKEN"
                && quantity.direction == "INPUT"
                && quantity
                    .quantity
                    .as_deref()
                    .map(|v| v.parse::<i64>().unwrap())
                    == Some(13)
        }),
        "{quantities:?}"
    );
    assert!(
        quantities.iter().any(|quantity| {
            quantity.component_ordinal == 2
                && quantity.measure == "TOKEN"
                && quantity.modality == "IMAGE"
                && quantity
                    .quantity
                    .as_deref()
                    .map(|v| v.parse::<i64>().unwrap())
                    == Some(240)
        }),
        "{quantities:?}"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cli_responses_stream_records_preview_and_one_deduplicated_final_component() {
    let sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp-1\",\"object\":\"response\",\"created_at\":1,\"status\":\"in_progress\",\"model\":\"upstream-image-model\",\"output\":[]}}\n\n",
        "event: response.image_generation_call.partial_image\n",
        "data: {\"type\":\"response.image_generation_call.partial_image\",\"item_id\":\"call-1\",\"output_index\":1,\"partial_image_b64\":\"UFJFVklFVw==\"}\n\n",
        "event: response.image_generation_call.final_image\n",
        "data: {\"type\":\"response.image_generation_call.final_image\",\"item_id\":\"call-1\",\"output_index\":0,\"b64_json\":\"RklOQUw=\"}\n\n",
        "event: response.image_generation_call.completed\n",
        "data: {\"type\":\"response.image_generation_call.completed\",\"item_id\":\"call-1\",\"output_index\":0,\"b64_json\":\"RklOQUw=\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp-1\",\"object\":\"response\",\"created_at\":1,\"status\":\"completed\",\"model\":\"upstream-image-model\",\"output\":[{\"type\":\"image_generation_call\",\"id\":\"call-1\",\"status\":\"completed\",\"result\":\"RklOQUw=\"}],\"usage\":{\"input_tokens\":13,\"output_tokens\":5,\"total_tokens\":18},\"tool_usage\":{\"image_gen\":{\"images\":1,\"image_tokens\":240}}}}\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new(
        "r106-cli-responses-hosted-image-stream.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("image-tool")
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,
                "input":"draw",
                "stream":true,
                "tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(
        String::from_utf8_lossy(&bytes).contains("response.completed"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v20(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let images = persisted_image_results(&fixture, &request_id).await;
    assert_eq!(images.len(), 2);
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class == "FINAL")
            .count(),
        1
    );
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class == "PREVIEW")
            .count(),
        1
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cli_responses_failed_tool_stream_persists_partial_preview_without_final_count() {
    let sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp-failed\",\"object\":\"response\",\"created_at\":1,\"status\":\"in_progress\",\"model\":\"upstream-image-model\",\"output\":[]}}\n\n",
        "event: response.image_generation_call.partial_image\n",
        "data: {\"type\":\"response.image_generation_call.partial_image\",\"item_id\":\"call-failed\",\"output_index\":0,\"partial_image_b64\":\"UFJFVklFVw==\"}\n\n",
        "event: response.failed\n",
        "data: {\"type\":\"response.failed\",\"response\":{\"id\":\"resp-failed\",\"object\":\"response\",\"created_at\":1,\"status\":\"failed\",\"model\":\"upstream-image-model\",\"output\":[{\"type\":\"image_generation_call\",\"id\":\"call-failed\",\"status\":\"in_progress\"}],\"error\":{\"code\":\"tool_failed\",\"message\":\"synthetic failure\"}}}\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new(
        "r106-cli-responses-hosted-image-failed.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("image-tool")
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,
                "input":"draw",
                "stream":true,
                "tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("response.failed"));
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v20(&request_id, "CONVERSATION", "ERROR", true)
        .await;
    let images = persisted_image_results(&fixture, &request_id).await;
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].component_ordinal, 2);
    assert_eq!(images[0].result_class, "PREVIEW");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cli_conversation_image_capability_default_and_tool_acl_fail_before_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;

    let missing_capability = ImageRouterFixture::new(
        "r106-cli-native-image-capability-deny.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:generateContent",
        missing_capability.requested_model
    );
    let (response, request_id) = missing_capability
        .post_gemini_json(
            &path,
            json!({
                "contents":[{"parts":[{"text":"draw"}]}],
                "generationConfig":{"responseModalities":["IMAGE"]}
            }),
        )
        .await;
    assert!(consume(response).await.0.is_client_error());
    assert!(upstream.requests().await.is_empty());
    missing_capability
        .assert_v20(&request_id, "CONVERSATION", "ERROR", false)
        .await;
    missing_capability.close().await;

    let missing_default = ImageRouterFixture::new(
        "r106-cli-hosted-image-default-deny.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    let (response, request_id) = missing_default
        .post_json(
            "/openai/v1/responses",
            json!({"model":missing_default.requested_model,"input":"draw","tools":[{"type":"image_generation"}]}),
        )
        .await;
    assert!(consume(response).await.0.is_client_error());
    assert!(upstream.requests().await.is_empty());
    missing_default
        .assert_v20(&request_id, "CONVERSATION", "ERROR", false)
        .await;
    missing_default.close().await;

    let cross_provider = ImageRouterFixture::new(
        "r106-cli-hosted-image-cross-provider-deny.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    cross_provider
        .create_foreign_hosted_image_tool("foreign-tool")
        .await;
    let (response, request_id) = cross_provider
        .post_json(
            "/openai/v1/responses",
            json!({"model":cross_provider.requested_model,"input":"draw","tools":[{"type":"image_generation","model":"foreign-tool"}]}),
        )
        .await;
    assert!(consume(response).await.0.is_client_error());
    assert!(upstream.requests().await.is_empty());
    cross_provider
        .assert_v20(&request_id, "CONVERSATION", "ERROR", false)
        .await;
    cross_provider.close().await;

    let denied_tool = ImageRouterFixture::new(
        "r106-cli-hosted-image-acl-deny.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        conversation_image_capabilities(),
    )
    .await;
    denied_tool
        .create_and_select_hosted_image_tool("image-tool")
        .await;
    denied_tool.allow_primary_but_deny_hosted_tool().await;
    let (response, request_id) = denied_tool
        .post_json(
            "/openai/v1/responses",
            json!({"model":denied_tool.requested_model,"input":"draw","tools":[{"type":"image_generation"}]}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::FORBIDDEN);
    assert!(upstream.requests().await.is_empty());
    denied_tool
        .assert_v20(&request_id, "CONVERSATION", "ERROR", false)
        .await;
    denied_tool.close().await;

    upstream.stop().await;
}
