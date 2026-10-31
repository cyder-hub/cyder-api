use super::*;
use cyder_database::statistics::StatisticsRepository;

fn tool_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([
        ModelCapability::Conversation,
        ModelCapability::ConversationImageOutput,
    ])
}

#[tokio::test]
async fn r105_r109_xai_image_tool_keeps_local_component_but_sends_no_tool_model() {
    let payload: Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r105_r109/xai-responses-response.json"
    )))
    .unwrap();
    let upstream = MockUpstream::spawn(payload).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-image-tool.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    for action in [None, Some("auto"), Some("generate"), Some("edit")] {
        let mut tool = json!({"type":"image_generation"});
        if let Some(action) = action {
            tool["action"] = json!(action);
        }
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/responses",
                json!({
                    "model":fixture.requested_model,"input":"draw a poster","tools":[tool]
                }),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["output"][0]["type"], "image_generation_call");
        fixture
            .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let terminal = fixture.committed_terminal(&request_id).await;
        assert_eq!(
            (
                terminal.input().data.request_transform_status,
                terminal.input().data.response_transform_status
            ),
            (
                cyder_domain::request_evidence::v23::TransformStatusV23::Passthrough,
                cyder_domain::request_evidence::v23::TransformStatusV23::Passthrough
            ),
        );
        fixture.app_state.flush_request_records().await;
        let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
            fixture.database(),
            request_id,
        )
        .await
        .unwrap();
        assert!(record.billing.billing_profile_version_id.is_some());
        assert!(
            record
                .tools
                .first()
                .map(|t| &t.billing)
                .unwrap()
                .billing_profile_version_id
                .is_some()
        );
        assert_eq!(
            record.tools.first().and_then(|t| t.summary.model_id),
            Some(tool_id)
        );
        assert_eq!(
            record
                .history
                .tools
                .first()
                .and_then(|t| t.owner.as_ref())
                .unwrap()
                .scene,
            BillingScene::HostedImageTool
        );
        let images = record
            .tools
            .iter()
            .map(|t| &t.billing)
            .flat_map(|tool| tool.images.iter())
            .collect::<Vec<_>>();
        assert_eq!(
            images
                .iter()
                .filter(
                    |image| image.result_class == cyder_domain::usage::v2::ImageResultClass::Final
                )
                .count(),
            1
        );
        assert!(images.iter().all(|image| {
            image
                .spec
                .as_ref()
                .and_then(|spec| spec.dimensions.as_ref())
                .is_none()
        }));
    }
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 4);
    for (request, action) in
        captured
            .iter()
            .zip([None, Some("auto"), Some("generate"), Some("edit")])
    {
        assert_eq!(request.path, "/v1/responses");
        let wire: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(wire["model"], "upstream-image-model");
        assert!(wire["tools"][0].get("model").is_none(), "{wire}");
        assert_eq!(
            wire["tools"][0].get("action").and_then(Value::as_str),
            action
        );
    }
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_missing_default_or_denied_acl_dispatches_zero_times() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let missing = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-image-tool-missing.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    let (response, _) = missing
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":missing.requested_model,"input":"draw","tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert!(response.status().is_client_error());
    missing.close().await;
    let denied = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-image-tool-denied.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    denied
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    denied.allow_primary_but_deny_hosted_tool().await;
    let (response, _) = denied
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":denied.requested_model,"input":"draw","tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(upstream.requests().await.is_empty());
    denied.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_rejects_explicit_model_and_extra_controls_before_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-image-tool-reject.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    for tool in [
        json!({"type":"image_generation","model":"local-image-binding"}),
        json!({"type":"image_generation","model":null}),
        json!({"type":"image_generation","size":"1024x1024"}),
        json!({"type":"image_generation","action":"unknown"}),
        json!({"type":"image_generation","quality":"high"}),
    ] {
        let (response, _) = fixture
            .post_json(
                "/openai/v1/responses",
                json!({
                    "model":fixture.requested_model,"input":"draw","tools":[tool]
                }),
            )
            .await;
        assert!(response.status().is_client_error(), "{}", response.status());
    }
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_disabled_binding_and_foreign_explicit_name_dispatch_zero_times() {
    use cyder_domain::model::CapabilityModelDraft;
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-image-tool-disabled.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    fixture
        .app_state
        .admin()
        .model
        .update_model(
            tool_id,
            UpdateModelInput {
                expected_revision: 0,
                draft: CapabilityModelDraft {
                    public_name: "local-image-binding".into(),
                    upstream_model_name: "upstream-local-image-binding".into(),
                    is_enabled: false,
                    direct_access_enabled: false,
                    capabilities: ModelCapabilitySet::from_array([
                        ModelCapability::HostedImageTool,
                    ]),
                    default_image_tool_model_id: None,
                },
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"draw","tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert!(response.status().is_client_error());
    fixture
        .create_foreign_hosted_image_tool("foreign-image-binding")
        .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"draw",
                "tools":[{"type":"image_generation","model":"foreign-image-binding"}]
            }),
        )
        .await;
    assert!(response.status().is_client_error());
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_patch_creation_rejects_model_injection() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-image-tool-patch.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let variant = fixture
        .app_state
        .admin()
        .request_patch
        .create_variant(
            fixture.provider_id,
            None,
            RequestPatchVariantInput {
                provider_id: fixture.provider_id,
                request_contract: cyder_domain::channel::ApiRequestContractId::Responses,
                model_id: None,
                suffix: Some("inject-tool-model".into()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/tools/0/model".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!("upstream-local-image-binding"))),
                    description: Some("must not send a model to xAI's tool".into()),
                }],
            },
        )
        .await;
    assert!(
        variant.is_err(),
        "the protected tool model path must be refused"
    );
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_multiple_calls_and_no_call_have_distinct_facts() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
    for (name, output, expected) in [
        (
            "two",
            json!([
                {"type":"image_generation_call","id":"ig-a","status":"completed","result":png},
                {"type":"image_generation_call","id":"ie-b","status":"completed","result":png}
            ]),
            2,
        ),
        (
            "none",
            json!([
                {"type":"message","id":"msg-1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"No image needed."}]}
            ]),
            0,
        ),
    ] {
        let upstream = MockUpstream::spawn(json!({
            "id":"resp-1","object":"response","status":"completed","model":"upstream-image-model",
            "output":output,"usage":{"input_tokens":3,"output_tokens":4,"total_tokens":7}
        }))
        .await;
        let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
            &format!("r10509-xai-tool-{name}.sqlite"),
            ChannelType::Xai,
            ChannelApiId::Responses,
            &upstream.base_url,
            tool_capabilities(),
        )
        .await;
        fixture
            .create_and_select_hosted_image_tool("local-image-binding")
            .await;
        let (response,request_id)=fixture.post_json("/openai/v1/responses",json!({
            "model":fixture.requested_model,"input":"draw if needed","tools":[{"type":"image_generation"}]
        })).await;
        assert_eq!(consume(response).await.0, StatusCode::OK);
        fixture
            .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        fixture.app_state.flush_request_records().await;
        let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
            fixture.database(),
            request_id,
        )
        .await
        .unwrap();
        let images = record
            .tools
            .iter()
            .map(|t| &t.billing)
            .flat_map(|tool| tool.images.iter())
            .collect::<Vec<_>>();
        assert_eq!(
            images
                .iter()
                .filter(
                    |image| image.result_class == cyder_domain::usage::v2::ImageResultClass::Final
                )
                .count(),
            expected
        );
        if expected == 0 {
            assert!(
                record.tools.is_empty(),
                "a configured tool without a call has no executed tool fact"
            );
            assert!(
                record
                    .tools
                    .first()
                    .and_then(|t| t.summary.model_version_id)
                    .is_none()
            );
        } else {
            let tool = record.tools.first().map(|t| &t.billing).unwrap();
            assert!(
                tool.usage.iter().any(|q| q.measure == UsageMeasure::Image
                    && q.direction == UsageDirection::Output
                    && q.quantity.map(|n| n.get()) == Some(expected as i64)),
                "{:?}",
                tool.usage
            );
        }
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_xai_image_tool_stream_deduplicates_final_and_records_failed_terminal() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
    let completed = format!(
        concat!(
            "event: response.created\n",
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-1\",\"object\":\"response\",\"created_at\":1,\"status\":\"in_progress\",\"model\":\"upstream-image-model\",\"output\":[]}}}}\n\n",
            "event: response.image_generation_call.in_progress\n",
            "data: {{\"type\":\"response.image_generation_call.in_progress\",\"item_id\":\"ig-a\"}}\n\n",
            "event: response.image_generation_call.final_image\n",
            "data: {{\"type\":\"response.image_generation_call.final_image\",\"item_id\":\"ig-a\",\"output_index\":0,\"b64_json\":\"{png}\"}}\n\n",
            "event: response.image_generation_call.completed\n",
            "data: {{\"type\":\"response.image_generation_call.completed\",\"item_id\":\"ig-a\",\"output_index\":0,\"b64_json\":\"{png}\"}}\n\n",
            "event: response.completed\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-1\",\"object\":\"response\",\"created_at\":1,\"status\":\"completed\",\"model\":\"upstream-image-model\",\"output\":[{{\"type\":\"image_generation_call\",\"id\":\"ig-a\",\"status\":\"completed\",\"result\":\"{png}\"}}],\"usage\":{{\"input_tokens\":3,\"output_tokens\":4,\"total_tokens\":7}}}}}}\n\n"
        ),
        png = png
    );
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(completed)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-tool-stream.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"draw","stream":true,
                "tools":[{"type":"image_generation","action":"generate"}]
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
    fixture
        .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id,
    )
    .await
    .unwrap();
    let images = record
        .tools
        .iter()
        .map(|t| &t.billing)
        .flat_map(|tool| tool.images.iter())
        .collect::<Vec<_>>();
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class == cyder_domain::usage::v2::ImageResultClass::Final)
            .count(),
        1
    );
    assert_eq!(upstream.requests().await.len(), 1);
    let wire: Value = serde_json::from_slice(&upstream.requests().await[0].body).unwrap();
    assert!(wire["tools"][0].get("model").is_none());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_failed_stream_preserves_dispatch_without_final_image() {
    let sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp-failed\",\"object\":\"response\",\"created_at\":1,\"status\":\"in_progress\",\"model\":\"upstream-image-model\",\"output\":[]}}\n\n",
        "event: response.image_generation_call.in_progress\n",
        "data: {\"type\":\"response.image_generation_call.in_progress\",\"item_id\":\"ig-failed\"}\n\n",
        "event: response.failed\n",
        "data: {\"type\":\"response.failed\",\"response\":{\"id\":\"resp-failed\",\"object\":\"response\",\"created_at\":1,\"status\":\"failed\",\"model\":\"upstream-image-model\",\"output\":[{\"type\":\"image_generation_call\",\"id\":\"ig-failed\",\"status\":\"in_progress\"}],\"error\":{\"code\":\"tool_failed\",\"message\":\"synthetic failure\"}}}\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-tool-failed-stream.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"draw","stream":true,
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
        .assert_v24(&request_id, "CONVERSATION", "ERROR", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id,
    )
    .await
    .unwrap();
    let images = record
        .tools
        .iter()
        .map(|t| &t.billing)
        .flat_map(|tool| tool.images.iter())
        .collect::<Vec<_>>();
    assert!(
        images
            .iter()
            .all(|image| image.result_class != cyder_domain::usage::v2::ImageResultClass::Final)
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_client_cancel_keeps_frozen_dispatch_identity() {
    let started = Arc::new(tokio::sync::Notify::new());
    let first=Bytes::from_static(b"event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp-cancel\",\"object\":\"response\",\"created_at\":1,\"status\":\"in_progress\",\"model\":\"upstream-image-model\",\"output\":[]}}\n\n");
    let upstream =
        MockUpstream::spawn_pending_stream("text/event-stream", first, Arc::clone(&started)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-tool-cancel.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"draw","stream":true,
                "tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    fixture
        .assert_v24(&request_id, "CONVERSATION", "CANCELLED", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id,
    )
    .await
    .unwrap();
    assert!(
        record.tools.is_empty(),
        "cancel before any tool event must not create a tool fact"
    );
    assert!(
        record
            .tools
            .first()
            .and_then(|t| t.summary.model_version_id)
            .is_none()
    );
    let saved_host = cyder_database::catalog_v2::CatalogV2Repository::get_model(
        fixture.database(),
        fixture.physical_model_id,
    )
    .await
    .unwrap();
    assert_eq!(
        record.summary.record.model_version_id,
        Some(saved_host.current.id)
    );
    assert_eq!(
        saved_host.current.default_image_tool_model_id,
        Some(tool_id),
        "the exact saved immutable host version retains the dispatch binding"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("cancelled statistics password")
        .await
        .unwrap();
    let page = super::accounting::manager_usage(
        &fixture,
        &tokens.access_token,
        start_ms,
        end_ms,
        "VALUATION",
        json!({}),
    )
    .await;
    assert_eq!(page["current"]["summary"]["requests"]["total"], "1");
    assert_eq!(page["current"]["summary"]["requests"]["cancelled"], "1");
    assert_eq!(page["current"]["summary"]["requests"]["error"], "0");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_image_tool_unusable_final_payload_fails_after_one_dispatch() {
    let upstream=MockUpstream::spawn(json!({
        "id":"resp-bad","object":"response","status":"completed","model":"upstream-image-model",
        "output":[{"type":"image_generation_call","id":"ig-bad","status":"completed","result":"AA=="}],
        "usage":{"input_tokens":3,"output_tokens":4,"total_tokens":7}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "r10509-xai-tool-bad-result.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        tool_capabilities(),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("local-image-binding")
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,"input":"draw","tools":[{"type":"image_generation"}]
            }),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v24(&request_id, "CONVERSATION", "ERROR", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id,
    )
    .await
    .unwrap();
    let images = record
        .tools
        .iter()
        .map(|t| &t.billing)
        .flat_map(|tool| tool.images.iter())
        .collect::<Vec<_>>();
    assert!(images.is_empty());
    upstream.stop().await;
    fixture.close().await;
}
