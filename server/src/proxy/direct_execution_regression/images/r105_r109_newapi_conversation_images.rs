use super::*;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";

fn image_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([
        ModelCapability::Conversation,
        ModelCapability::ConversationImageOutput,
    ])
}

async fn request_detail(
    fixture: &ImageRouterFixture,
    request_id: &str,
) -> cyder_database::query_v2::v24::RequestDetailV24 {
    fixture.committed_terminal(request_id).await;
    cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.to_owned(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn newapi_responses_hosted_tool_uses_local_binding_and_one_dispatch() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-1","object":"response","status":"completed","model":"upstream-image-model",
        "output":[{"id":"ig-1","type":"image_generation_call","status":"completed","result":PNG}],
        "usage":{"input_tokens":4,"output_tokens":2,"total_tokens":6}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-responses-tool.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    for tool in [
        json!({"type":"image_generation"}),
        json!({"type":"image_generation","model":"local-image-binding"}),
    ] {
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/responses",
                json!({"model":fixture.requested_model,"input":"draw","tools":[tool]}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        fixture
            .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let detail = request_detail(&fixture, &request_id).await;
        assert_eq!(
            detail.summary.record.model_id,
            Some(fixture.physical_model_id)
        );
        assert!(detail.billing.billing_profile_version_id.is_some());
        let tool = detail.tools.first().map(|t| &t.billing).unwrap();
        assert_eq!(
            tool.images
                .iter()
                .filter(
                    |image| image.result_class == cyder_domain::usage::v2::ImageResultClass::Final
                )
                .count(),
            1
        );
        assert_eq!(
            detail.tools.first().and_then(|t| t.summary.model_id),
            Some(tool_id)
        );
    }
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 2);
    for request in requests {
        let wire: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(wire["tools"][0]["model"], "upstream-local-image-binding");
    }
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_responses_missing_or_denied_binding_never_dispatches() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let missing = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-tool-missing.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response,_)=missing.post_json("/openai/v1/responses",json!({"model":missing.requested_model,"input":"draw","tools":[{"type":"image_generation"}]})).await;
    assert!(response.status().is_client_error());
    missing.close().await;
    let denied = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-tool-denied.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    denied
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    denied.allow_primary_but_deny_hosted_tool().await;
    let (response,_)=denied.post_json("/openai/v1/responses",json!({"model":denied.requested_model,"input":"draw","tools":[{"type":"image_generation"}]})).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(upstream.requests().await.is_empty());
    denied.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn newapi_chat_native_images_are_counted_without_fetching_urls() {
    let upstream=MockUpstream::spawn(json!({"id":"chat-1","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"done","images":[
            {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PNG}")}},
            {"type":"image_url","image_url":{"url":"https://images.example.invalid/one.png"}}
        ]},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-chat-images.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response,request_id)=fixture.post_json("/openai/v1/chat/completions",json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"draw"}],"modalities":["text","image"]})).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["choices"][0]["message"]["images"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        request_detail(&fixture, &request_id)
            .await
            .billing
            .images
            .iter()
            .filter(|i| i.result_class == cyder_domain::usage::v2::ImageResultClass::Final)
            .count(),
        2
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_chat_image_intent_requires_capability_and_nonstream_openai() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    for (index, capabilities) in [
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        image_capabilities(),
    ]
    .into_iter()
    .enumerate()
    {
        let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
            &format!("r10509-newapi-chat-deny-{index}.sqlite"),
            ChannelType::NewApi,
            ChannelApiId::ChatCompletions,
            &upstream.base_url,
            capabilities,
        )
        .await;
        let (response,_)=fixture.post_json("/openai/v1/chat/completions",json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"draw"}],"modalities":["image"],"stream":index==1})).await;
        assert!(response.status().is_client_error(), "{}", response.status());
        fixture.close().await;
    }
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
}

#[tokio::test]
async fn newapi_gemini_native_image_and_sse_final_are_counted_once() {
    let response = json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"inlineData":{"mimeType":"image/png","data":PNG}}]}}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5}});
    let upstream = MockUpstream::spawn(response.clone()).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-gemini-image.sqlite",
        ChannelType::NewApi,
        ChannelApiId::GenerateContent,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:generateContent",
        fixture.requested_model
    );
    let (response,request_id)=fixture.post_gemini_json(&path,json!({"contents":[{"role":"user","parts":[{"text":"draw"}]}],"generationConfig":{"responseModalities":["TEXT","IMAGE"]}})).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        request_detail(&fixture, &request_id)
            .await
            .billing
            .images
            .iter()
            .filter(|i| i.result_class == cyder_domain::usage::v2::ImageResultClass::Final)
            .count(),
        1
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;

    let preview = json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"inlineData":{"mimeType":"image/png","data":PNG}}]}}]});
    let final_event = json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"inlineData":{"mimeType":"image/png","data":PNG}}]}}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5}});
    let sse = format!("data: {preview}\n\ndata: {final_event}\n\n");
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(sse)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-gemini-image-sse.sqlite",
        ChannelType::NewApi,
        ChannelApiId::GenerateContent,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:streamGenerateContent?alt=sse",
        fixture.requested_model
    );
    let (response,request_id)=fixture.post_gemini_json(&path,json!({"contents":[{"role":"user","parts":[{"text":"draw"}]}],"generationConfig":{"responseModalities":["IMAGE"]}})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("finishReason"));
    assert_eq!(
        request_detail(&fixture, &request_id)
            .await
            .billing
            .images
            .iter()
            .filter(|i| i.result_class == cyder_domain::usage::v2::ImageResultClass::Final)
            .count(),
        1
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_gemini_image_intent_requires_capability_before_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-newapi-gemini-deny.sqlite",
        ChannelType::NewApi,
        ChannelApiId::GenerateContent,
        &upstream.base_url,
    )
    .await;
    let path = format!(
        "/gemini/v1beta/models/{}:generateContent",
        fixture.requested_model
    );
    let (response,_)=fixture.post_gemini_json(&path,json!({"contents":[{"role":"user","parts":[{"text":"draw"}]}],"generationConfig":{"responseModalities":["IMAGE"]}})).await;
    assert!(response.status().is_client_error());
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_invalid_chat_image_bytes_fail_without_final_image_fact() {
    let upstream=MockUpstream::spawn(json!({"id":"chat-1","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"done","images":[{"type":"image_url","image_url":{"url":"data:image/png;base64,QUE="}}]},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-chat-bad-media.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response,request_id)=fixture.post_json("/openai/v1/chat/completions",json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"draw"}],"modalities":["image"]})).await;
    assert!(!response.status().is_success());
    let detail = request_detail(&fixture, &request_id).await;
    assert!(detail.billing.images.is_empty());
    assert!(
        detail
            .tools
            .first()
            .map(|t| &t.billing)
            .is_none_or(|tool| tool.images.is_empty())
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_responses_invalid_hosted_image_bytes_fail_without_tool_image_fact() {
    let upstream=MockUpstream::spawn(json!({"id":"resp-1","object":"response","status":"completed","model":"upstream-image-model","output":[{"id":"ig-1","type":"image_generation_call","status":"completed","result":"QUE="}],"usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5}})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-tool-bad-media.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let (response,request_id)=fixture.post_json("/openai/v1/responses",json!({"model":fixture.requested_model,"input":"draw","tools":[{"type":"image_generation"}]})).await;
    assert!(!response.status().is_success());
    let detail = request_detail(&fixture, &request_id).await;
    assert!(detail.billing.images.is_empty());
    assert!(
        detail
            .tools
            .first()
            .map(|t| &t.billing)
            .is_none_or(|tool| tool.images.is_empty())
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_image_output_cannot_be_added_by_request_patch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-patch-image.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let result = fixture
        .app_state
        .admin()
        .request_patch
        .create_variant(
            fixture.provider_id,
            None,
            RequestPatchVariantInput {
                provider_id: fixture.provider_id,
                request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
                model_id: None,
                suffix: Some("inject-image".into()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/modalities".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!(["image"]))),
                    description: None,
                }],
            },
        )
        .await;
    if result.is_ok() {
        fixture.app_state.catalog().clear_cache().await;
        fixture.app_state.catalog().reload().await;
        let model = format!("{}@inject-image", fixture.requested_model);
        let (response, _) = fixture
            .post_json(
                "/openai/v1/chat/completions",
                json!({"model":model,"messages":[{"role":"user","content":"hello"}]}),
            )
            .await;
        assert!(response.status().is_client_error(), "{}", response.status());
    }
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_responses_stream_deduplicates_tool_final() {
    let final_event = json!({"type":"response.image_generation_call.final_image","item_id":"ig-1","output_index":0,"b64_json":PNG});
    let complete_event = json!({"type":"response.completed","response":{"id":"resp-1","object":"response","created_at":1,"status":"completed","model":"upstream-image-model","output":[{"id":"ig-1","type":"image_generation_call","status":"completed","result":PNG}],"usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5}}});
    let created_event = json!({"type":"response.created","response":{"id":"resp-1","object":"response","created_at":1,"status":"in_progress","model":"upstream-image-model","output":[]}});
    let progress_event =
        json!({"type":"response.image_generation_call.in_progress","item_id":"ig-1"});
    let sse = format!(
        "event: response.created\ndata: {created_event}\n\nevent: response.image_generation_call.in_progress\ndata: {progress_event}\n\nevent: response.image_generation_call.final_image\ndata: {final_event}\n\nevent: response.completed\ndata: {complete_event}\n\n"
    );
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(sse)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-newapi-tool-sse.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let (response,request_id)=fixture.post_json("/openai/v1/responses",json!({"model":fixture.requested_model,"input":"draw","stream":true,"tools":[{"type":"image_generation"}]})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(
        String::from_utf8_lossy(&bytes).contains("response.completed"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    fixture
        .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    assert_eq!(
        request_detail(&fixture, &request_id)
            .await
            .tools
            .into_iter()
            .next()
            .unwrap()
            .billing
            .images
            .iter()
            .filter(|i| i.result_class == cyder_domain::usage::v2::ImageResultClass::Final)
            .count(),
        1
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}
