use super::*;
use cyder_domain::{
    channel::ChannelApiId,
    model::{ModelCapability, ModelCapabilitySet},
};

#[tokio::test]
async fn downstream_api_execution_four_wires_match_explicit_and_aggregate_json() {
    let cases = [
        (
            ChannelApiId::ChatCompletions,
            "/openai/chat/completions",
            "/chat/completions",
            "/v1/chat/completions",
            serde_json::json!({"messages":[{"role":"user","content":"hello"}]}),
            serde_json::json!({"id":"chat_1","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}),
            "OPENAI",
        ),
        (
            ChannelApiId::Responses,
            "/openai/responses",
            "/responses",
            "/v1/responses",
            serde_json::json!({"input":"hello","store":false}),
            serde_json::json!({"id":"resp_1","object":"response","status":"completed","model":"upstream-image-model","output":[{"id":"msg_1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"answer"}]}],"usage":{"input_tokens":5,"output_tokens":2,"total_tokens":7}}),
            "RESPONSES",
        ),
        (
            ChannelApiId::Messages,
            "/anthropic/messages",
            "/messages",
            "/v1/messages",
            serde_json::json!({"messages":[{"role":"user","content":"hello"}],"max_tokens":64}),
            serde_json::json!({"id":"msg_1","type":"message","role":"assistant","model":"upstream-image-model","content":[{"type":"text","text":"answer"}],"stop_reason":"end_turn","usage":{"input_tokens":5,"output_tokens":2}}),
            "ANTHROPIC",
        ),
        (
            ChannelApiId::GenerateContent,
            "/gemini/models/{id}:generateContent",
            "/models/{id}:generateContent",
            "/v1beta/models/upstream-image-model:generateContent",
            serde_json::json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]}),
            serde_json::json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":"answer"}]}}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":2,"totalTokenCount":7}}),
            "GEMINI",
        ),
    ];
    for (index, (api, explicit, aggregate, upstream_path, mut body, answer, protocol)) in
        cases.into_iter().enumerate()
    {
        let upstream = MockUpstream::spawn(answer).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("downstream-api-execution-json-{index}.sqlite"),
            ChannelType::NewApi,
            api,
            &upstream.base_url,
        )
        .await;
        if api != ChannelApiId::GenerateContent {
            body["model"] = serde_json::json!(fixture.requested_model());
        }
        let paths = if api == ChannelApiId::GenerateContent {
            [
                explicit.replace("{id}", fixture.requested_model()),
                aggregate.replace("{id}", fixture.requested_model()),
            ]
        } else {
            [explicit.to_owned(), aggregate.to_owned()]
        };
        let mut bodies = Vec::new();
        let mut summaries = Vec::new();
        for (call, path) in paths.iter().enumerate() {
            let (response, request_id) = if api == ChannelApiId::GenerateContent {
                fixture.post_gemini_json(path, body.clone()).await
            } else {
                fixture.post_json(path, body.clone()).await
            };
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            bodies.push(json_body(response).await);
            assert_eq!(upstream.requests().await.len(), call + 1, "{path}");
            let summary = fixture.request_summary(&request_id).await;
            assert_eq!(summary.record.operation, "CONVERSATION");
            assert_eq!(summary.record.status, "SUCCESS");
            assert_eq!(summary.record.request_id, request_id);
            assert_eq!(
                summary.record.requested_model_name.as_deref(),
                Some(fixture.requested_model())
            );
            summaries.push(summary);
            let page = cyder_database::query_v2::v22::RequestQueryRepositoryV22::list_numbered(
                fixture.database(),
                cyder_database::query_v2::v22::RequestFiltersV22 {
                    request_id: Some(request_id.clone()),
                    downstream_protocol: Some(protocol.into()),
                    ..Default::default()
                },
                chrono::Utc::now().timestamp_millis() + 1_000,
                1,
                1,
            )
            .await
            .unwrap();
            assert_eq!(
                page.items.len(),
                1,
                "{path} must persist {protocol} identity"
            );
            fixture
                .assert_v23(&request_id, "CONVERSATION", "SUCCESS", true)
                .await;
        }
        assert_eq!(bodies[0], bodies[1], "alias changed semantic JSON: {api:?}");
        assert_eq!(
            summaries[0].data.known_input_tokens,
            summaries[1].data.known_input_tokens
        );
        assert_eq!(
            summaries[0].data.known_output_tokens,
            summaries[1].data.known_output_tokens
        );
        assert_eq!(
            summaries[0].data.usage_status,
            summaries[1].data.usage_status
        );
        assert_eq!(
            (
                summaries[0].data.pricing_currency_code.as_deref(),
                summaries[0].data.pricing_amount_picos,
                summaries[0].data.pricing_usd_amount_picos,
                summaries[0].data.cost_amount_picos,
                summaries[0].data.cost_usd_amount_picos,
                summaries[0].data.pricing_status.as_str(),
                summaries[0].data.cost_status.as_str()
            ),
            (
                summaries[1].data.pricing_currency_code.as_deref(),
                summaries[1].data.pricing_amount_picos,
                summaries[1].data.pricing_usd_amount_picos,
                summaries[1].data.cost_amount_picos,
                summaries[1].data.cost_usd_amount_picos,
                summaries[1].data.pricing_status.as_str(),
                summaries[1].data.cost_status.as_str()
            )
        );
        assert_eq!(summaries[0].tool, summaries[1].tool);
        assert_eq!(
            summaries[0].data.wallet_settlement_status,
            summaries[1].data.wallet_settlement_status
        );
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| request.path == upstream_path));
        fixture.close().await;
        upstream.stop().await;
    }
}

#[tokio::test]
async fn downstream_api_execution_utility_and_image_aliases_keep_operation_and_facts() {
    for (index, (channel, capability, explicit, aggregate, upstream_path, operation, mut payload, answer)) in [
        (
            ChannelType::OpenaiCompatible, ModelCapability::Embedding,
            "/openai/embeddings", "/embeddings", "/v1/embeddings", "EMBEDDING",
            serde_json::json!({"input":"hello"}),
            serde_json::json!({"object":"list","data":[{"object":"embedding","index":0,"embedding":[0.1,0.2]}],"usage":{"prompt_tokens":2,"total_tokens":2}}),
        ),
        (
            ChannelType::OpenaiCompatible, ModelCapability::Rerank,
            "/openai/rerank", "/rerank", "/v1/rerank", "RERANK",
            serde_json::json!({"query":"hello","documents":["one","two"]}),
            serde_json::json!({"results":[{"index":0,"relevance_score":0.8}],"usage":{"prompt_tokens":2,"total_tokens":2}}),
        ),
        (
            ChannelType::Gemini, ModelCapability::CountTokens,
            "/gemini/models/{id}:countTokens", "/models/{id}:countTokens",
            "/v1beta/models/upstream-image-model:countTokens", "COUNT_TOKENS",
            serde_json::json!({"contents":[{"parts":[{"text":"hello"}]}]}),
            serde_json::json!({"totalTokens":3}),
        ),
        (
            ChannelType::OpenaiCompatible, ModelCapability::ImageGeneration,
            "/openai/images/generations", "/images/generations",
            "/v1/images/generations", "IMAGE_GENERATION",
            serde_json::json!({"prompt":"draw a gateway","size":"1024x1024"}),
            serde_json::json!({"created":1,"data":[{"b64_json":"UE5H"}],"usage":{"images":1}}),
        ),
    ].into_iter().enumerate() {
        let upstream = MockUpstream::spawn(answer).await;
        let fixture = ImageRouterFixture::new(
            &format!("downstream-api-execution-operation-{index}.sqlite"), channel,
            &upstream.base_url, ModelCapabilitySet::from_array([capability]),
        ).await;
        if capability != ModelCapability::CountTokens {
            payload["model"] = serde_json::json!(fixture.requested_model());
        }
        let paths = [explicit.replace("{id}", fixture.requested_model()),
                     aggregate.replace("{id}", fixture.requested_model())];
        let mut bodies = Vec::new();
        for (call, path) in paths.iter().enumerate() {
            let (response, request_id) = if capability == ModelCapability::CountTokens {
                fixture.post_gemini_json(path, payload.clone()).await
            } else {
                fixture.post_json(path, payload.clone()).await
            };
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            bodies.push(json_body(response).await);
            assert_eq!(upstream.requests().await.len(), call + 1);
            fixture.assert_v23(&request_id, operation, "SUCCESS", true).await;
        }
        assert_eq!(bodies[0], bodies[1], "alias changed utility/Image JSON: {operation}");
        let requests = upstream.requests().await;
        assert!(requests.iter().all(|request| request.path == upstream_path));
        fixture.close().await;
        upstream.stop().await;
    }
}

#[tokio::test]
async fn downstream_api_execution_multipart_edit_aliases_preserve_attachment_bytes() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "created":1,"data":[{"b64_json":"RURJVA=="}],"usage":{"images":1}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "downstream-api-execution-edit.sqlite",
        ChannelType::OpenaiCompatible,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::ImageEdit]),
    )
    .await;
    let boundary = "entrypoints-boundary";
    let multipart = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nremove background\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"input.png\"\r\nContent-Type: image/png\r\n\r\nPNG-BYTES\r\n--{boundary}--\r\n",
        fixture.requested_model()
    );
    let mut bodies = Vec::new();
    for (call, path) in ["/openai/images/edits", "/images/edits"]
        .into_iter()
        .enumerate()
    {
        let (response, request_id) = fixture
            .post_raw(
                path,
                &format!("multipart/form-data; boundary={boundary}"),
                axum::body::Bytes::copy_from_slice(multipart.as_bytes()),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        bodies.push(json_body(response).await);
        assert_eq!(upstream.requests().await.len(), call + 1);
        fixture
            .assert_v23(&request_id, "IMAGE_EDIT", "SUCCESS", true)
            .await;
    }
    assert_eq!(bodies[0], bodies[1]);
    let requests = upstream.requests().await;
    assert!(
        requests
            .iter()
            .all(|request| request.path == "/v1/images/edits")
    );
    assert!(requests.iter().all(|request| {
        request
            .body
            .windows(b"PNG-BYTES".len())
            .any(|window| window == b"PNG-BYTES")
    }));
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_execution_four_wires_stream_through_both_entries() {
    let chat = concat!(
        "data: {\"id\":\"chat-stream\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"answer\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chat-stream\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":1,\"total_tokens\":3}}\n\n",
        "data: [DONE]\n\n"
    );
    let responses = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r104_r107/openrouter-responses-stream.sse"
    ));
    let anthropic = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg-stream\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"upstream-image-model\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":2,\"output_tokens\":0}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"answer\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"input_tokens\":2,\"output_tokens\":1}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
    );
    let gemini = concat!(
        "data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"answer\"}]}}]}\n\n",
        "data: {\"candidates\":[{\"index\":0,\"finishReason\":\"STOP\",\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"answer\"}]}}],\"usageMetadata\":{\"promptTokenCount\":2,\"candidatesTokenCount\":1,\"totalTokenCount\":3}}\n\n"
    );
    for (index, (api, explicit, aggregate, mut body, sse)) in [
        (ChannelApiId::ChatCompletions, "/openai/chat/completions", "/chat/completions",
         serde_json::json!({"messages":[{"role":"user","content":"hello"}],"stream":true}), chat),
        (ChannelApiId::Responses, "/openai/responses", "/responses",
         serde_json::json!({"input":"hello","stream":true,"store":false}), responses),
        (ChannelApiId::Messages, "/anthropic/messages", "/messages",
         serde_json::json!({"messages":[{"role":"user","content":"hello"}],"max_tokens":64,"stream":true}), anthropic),
        (ChannelApiId::GenerateContent, "/gemini/models/{id}:streamGenerateContent?alt=sse",
         "/models/{id}:streamGenerateContent?alt=sse",
         serde_json::json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]}), gemini),
    ].into_iter().enumerate() {
        let upstream = MockUpstream::spawn_raw("text/event-stream", axum::body::Bytes::copy_from_slice(sse.as_bytes())).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("downstream-api-execution-sse-{index}.sqlite"), ChannelType::NewApi,
            api, &upstream.base_url,
        ).await;
        if api != ChannelApiId::GenerateContent {
            body["model"] = serde_json::json!(fixture.requested_model());
        }
        let mut outputs = Vec::new();
        for (call, path) in [explicit, aggregate].into_iter().enumerate() {
            let path = path.replace("{id}", fixture.requested_model());
            let (response, request_id) = if api == ChannelApiId::GenerateContent {
                fixture.post_gemini_json(&path, body.clone()).await
            } else { fixture.post_json(&path, body.clone()).await };
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert!(response.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/event-stream"));
            let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let output = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(output.contains("answer"), "{path}: {output}");
            outputs.push(output);
            assert_eq!(upstream.requests().await.len(), call + 1);
            let summary = fixture.request_summary(&request_id).await;
            assert_eq!(summary.record.operation, "CONVERSATION");
            assert_eq!(summary.record.status, "SUCCESS", "{path}");
            assert_eq!(summary.record.request_id, request_id);
        }
        assert_eq!(outputs[0], outputs[1], "SSE framing or semantic drift: {api:?}");
        fixture.close().await;
        upstream.stop().await;
    }
}

#[tokio::test]
async fn downstream_api_execution_aliases_share_rpm_and_acl_governance() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "id":"chat-governance","object":"chat.completion","created":1,
        "model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}
    })).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-execution-governance.sqlite",
        ChannelType::OpenaiCompatible,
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
    let body = serde_json::json!({
        "model":fixture.requested_model(),"messages":[{"role":"user","content":"hello"}]
    });
    let (first, first_id) = fixture
        .post_json("/openai/chat/completions", body.clone())
        .await;
    assert_eq!(first.status(), StatusCode::OK);
    let _ = json_body(first).await;
    let (limited, limited_id) = fixture.post_json("/chat/completions", body.clone()).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        json_body(limited).await["error"]["code"],
        "rate_limit_error"
    );
    assert_eq!(upstream.requests().await.len(), 1);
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
    fixture
        .assert_v23(&first_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let limited_summary = fixture.request_summary(&limited_id).await;
    assert_eq!(limited_summary.record.request_id, limited_id);
    assert_eq!(limited_summary.record.status, "ERROR");
    assert!(
        cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_detail(
            fixture.database(),
            limited_id.clone()
        )
        .await
        .unwrap()
        .billing
        .usage
        .is_empty()
    );

    update_directory_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            rate_limit_rpm: Some(None),
            ..Default::default()
        },
    )
    .await;
    fixture.revoke_group_access().await;
    let (denied, denied_id) = fixture.post_json("/chat/completions", body).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(upstream.requests().await.len(), 1);
    let denied_summary = fixture.request_summary(&denied_id).await;
    assert_eq!(denied_summary.record.status, "ERROR");
    assert_eq!(denied_summary.record.request_id, denied_id);
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_execution_pending_stream_releases_shared_concurrency_and_completes_once() {
    use futures::StreamExt;
    use std::time::Duration;
    let started = Arc::new(tokio::sync::Notify::new());
    let first_chunk = axum::body::Bytes::from_static(b"event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp-pending\",\"object\":\"response\",\"created_at\":1,\"status\":\"in_progress\",\"model\":\"upstream-image-model\",\"output\":[]}}\n\n");
    let upstream =
        MockUpstream::spawn_pending_stream("text/event-stream", first_chunk, Arc::clone(&started))
            .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "downstream-api-execution-pending.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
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
    let body = serde_json::json!({"model":fixture.requested_model(),"input":"hello","stream":true,"store":false});
    let mut headers = bearer_headers(fixture.downstream_key());
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let observer = crate::logging::TestEventObserver::default();
    let (first, first_id) = tokio::time::timeout(
        Duration::from_secs(5),
        fixture.request_with_observer(
            Method::POST,
            "/openai/responses",
            headers,
            Body::from(serde_json::to_vec(&body).unwrap()),
            Some(observer.clone()),
        ),
    )
    .await
    .expect("SSE headers must reach client before upstream ends");
    assert_eq!(first.status(), StatusCode::OK);
    let (limited, _) = fixture.post_json("/responses", body).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(upstream.requests().await.len(), 1);
    let mut stream = first.into_body().into_data_stream();
    let chunk = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&chunk).contains("response.created"));
    drop(stream);
    let summary = fixture.request_summary(&first_id).await;
    assert_eq!(summary.record.status, "CANCELLED");
    assert_eq!(summary.record.request_id, first_id);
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
    .expect("concurrency lease must release after disconnect");
    assert_eq!(observer.events_for("proxy.request_completed").len(), 1);
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_execution_upstream_error_and_shutdown_keep_single_completion() {
    let upstream = MockUpstream::spawn_raw_status(
        StatusCode::BAD_GATEWAY,
        "application/json",
        axum::body::Bytes::from_static(
            br#"{"error":{"message":"synthetic upstream failure","type":"server_error"}}"#,
        ),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "downstream-api-execution-errors.sqlite",
        ChannelType::NewApi,
        ChannelApiId::Responses,
        &upstream.base_url,
    )
    .await;
    let payload =
        serde_json::json!({"model":fixture.requested_model(),"input":"hello","store":false});
    let mut errors = Vec::new();
    for (call, path) in ["/openai/responses", "/responses"].into_iter().enumerate() {
        let observer = crate::logging::TestEventObserver::default();
        let mut headers = bearer_headers(fixture.downstream_key());
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let (response, request_id) = fixture
            .request_with_observer(
                Method::POST,
                path,
                headers,
                Body::from(serde_json::to_vec(&payload).unwrap()),
                Some(observer.clone()),
            )
            .await;
        assert!(!response.status().is_success());
        errors.push(json_body(response).await);
        assert_eq!(upstream.requests().await.len(), call + 1);
        let summary = fixture.request_summary(&request_id).await;
        assert_eq!(summary.record.operation, "CONVERSATION");
        assert_eq!(summary.record.status, "ERROR");
        assert_eq!(summary.record.request_id, request_id);
        assert_eq!(observer.events_for("proxy.request_completed").len(), 1);
    }
    assert_eq!(errors[0], errors[1]);

    use crate::service::lifecycle::ShutdownCause;
    fixture
        .app_state()
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);
    for path in ["/openai/responses", "/responses"] {
        let observer = crate::logging::TestEventObserver::default();
        let (response, _) = fixture
            .request_with_observer(
                Method::POST,
                path,
                bearer_headers(fixture.downstream_key()),
                Body::from("{}"),
                Some(observer.clone()),
            )
            .await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            json_body(response).await["error"]["code"],
            "gateway_shutdown_error"
        );
        assert_eq!(observer.events_for("proxy.request_completed").len(), 1);
    }
    assert_eq!(upstream.requests().await.len(), 2);
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_execution_controller_boundaries_remain_outside_proxy_admission() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-controller-boundaries.sqlite",
        ChannelType::OpenaiCompatible,
        &upstream.base_url,
    )
    .await;
    let router = create_application_router(
        Arc::clone(fixture.app_state()),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(fixture.app_state()));
    for (path, expected_status) in [
        ("/api/health", StatusCode::OK),
        ("/api/ready", StatusCode::OK),
        ("/api/admin/provider/list", StatusCode::UNAUTHORIZED),
        ("/ai/health", StatusCode::NOT_FOUND),
        ("/ai/manager/api/provider/list", StatusCode::NOT_FOUND),
        ("/metrics", StatusCode::NOT_FOUND),
    ] {
        let mut request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected_status, "{path}");
        if !path.starts_with("/ai/") {
            assert!(!response.headers().contains_key("x-request-id"), "{path}");
            assert!(
                !response
                    .headers()
                    .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
                "{path}"
            );
        }
        assert!(!response.headers().contains_key(header::LOCATION), "{path}");
    }
    let mut balance = Request::builder()
        .method(Method::GET)
        .uri("/ai/account/balance?key=not-a-proxy-credential")
        .body(Body::empty())
        .unwrap();
    *balance.headers_mut() = bearer_headers(fixture.downstream_key());
    balance.headers_mut().insert(
        header::ORIGIN,
        HeaderValue::from_static("https://example.test"),
    );
    balance.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
    ));
    let balance = router.clone().oneshot(balance).await.unwrap();
    assert_eq!(balance.status(), StatusCode::BAD_REQUEST);
    assert!(
        !balance
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    let mut unknown = Request::builder()
        .method(Method::GET)
        .uri("/ai/unknown")
        .body(Body::empty())
        .unwrap();
    unknown.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
    ));
    let unknown = router.oneshot(unknown).await.unwrap();
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    assert!(unknown.headers().contains_key("x-request-id"));
    assert!(upstream.requests().await.is_empty());
    fixture.close().await;
    upstream.stop().await;
}
