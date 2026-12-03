use super::*;

const CHANNEL: ChannelType = ChannelType::OllamaCloud;
const MODEL_ID: &str = "deepseek-v4-pro:0813";
const APIS: [(ChannelApiId, DownstreamProtocol); 3] = [
    (ChannelApiId::ChatCompletions, DownstreamProtocol::Openai),
    (ChannelApiId::Responses, DownstreamProtocol::Responses),
    (ChannelApiId::Messages, DownstreamProtocol::Anthropic),
];
const DOWNSTREAMS: [DownstreamProtocol; 4] = [
    DownstreamProtocol::Openai,
    DownstreamProtocol::Responses,
    DownstreamProtocol::Anthropic,
    DownstreamProtocol::Gemini,
];

#[tokio::test]
async fn ollama_cloud_does_not_dispatch_independent_operations() {
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "ollama-cloud-operation-refusal.sqlite",
        CHANNEL,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model();
    for (path, body, operation) in [
        (
            "/openai/v1/images/generations",
            json!({"model":model,"prompt":"image"}),
            "IMAGE_GENERATION",
        ),
        (
            "/openai/v1/images/edits",
            json!({
                "model":model,"prompt":"edit",
                "images":[{"image_url":"data:image/png;base64,ZmFrZQ=="}]
            }),
            "IMAGE_EDIT",
        ),
        (
            "/openai/v1/embeddings",
            json!({"model":model,"input":"embed"}),
            "EMBEDDING",
        ),
        (
            "/openai/v1/rerank",
            json!({"model":model,"query":"rank","documents":["document"]}),
            "RERANK",
        ),
    ] {
        let (response, id) = fixture.post_json(path, body).await;
        assert!(!response.status().is_success(), "{operation}");
        fixture
            .assert_native_terminal(&id, operation, "ERROR", false)
            .await;
    }
    let (response, id) = fixture
        .post_gemini_json(
            &format!("/gemini/v1beta/models/{model}:countTokens"),
            json!({"contents":[{"role":"user","parts":[{"text":"count"}]}]}),
        )
        .await;
    assert!(!response.status().is_success());
    fixture
        .assert_native_terminal(&id, "COUNT_TOKENS", "ERROR", false)
        .await;
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

fn metered_response(api: ChannelApiId, stream: bool) -> (&'static str, Bytes) {
    let (kind, raw) = upstream_response(api, stream);
    let update = |event: &mut Value| {
        let usage = match event["type"].as_str() {
            Some("response.completed") => event.pointer_mut("/response/usage"),
            Some("message_start") => event.pointer_mut("/message/usage"),
            _ => event.get_mut("usage"),
        };
        let Some(usage) = usage else {
            return;
        };
        match api {
            ChannelApiId::ChatCompletions => {
                usage["prompt_tokens_details"] = json!({"cached_tokens":1})
            }
            ChannelApiId::Responses => usage["input_tokens_details"] = json!({"cached_tokens":1}),
            ChannelApiId::Messages => {
                usage["input_tokens"] = json!(1);
                usage["cache_read_input_tokens"] = json!(1);
                usage["cache_creation_input_tokens"] = json!(0);
            }
            _ => unreachable!(),
        }
        // Foreign wire extensions are deliberately inconsistent with the real counters.
        usage["prompt_cache_hit_tokens"] = json!(999);
        usage["cost"] = json!(77);
    };
    if stream {
        let mut output = String::new();
        for line in std::str::from_utf8(raw).unwrap().lines() {
            if let Some(data) = line.strip_prefix("data: ")
                && let Ok(mut body) = serde_json::from_str(data)
            {
                update(&mut body);
                output.push_str(&format!("data: {body}"));
            } else {
                output.push_str(line);
            }
            output.push('\n');
        }
        (kind, Bytes::from(output))
    } else {
        let mut body = serde_json::from_slice(raw).unwrap();
        update(&mut body);
        (kind, Bytes::from(serde_json::to_vec(&body).unwrap()))
    }
}

#[tokio::test]
async fn ollama_cloud_all_24_conversation_cells_keep_wire_and_commit_one_native_debit_each() {
    use cyder_database::user::{UserRepository, self_credit::UserSelfCreditRepository};
    use cyder_domain::{model::BillingScene, usage::observation::TOKEN_INPUT_STANDARD};
    let mut visited = std::collections::BTreeSet::new();
    for (api, _) in APIS {
        let responses = [false, true]
            .into_iter()
            .flat_map(|stream| DOWNSTREAMS.map(|_| metered_response(api, stream)))
            .collect();
        let upstream = MockUpstream::spawn_sequence(responses).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "ollama-cloud-matrix.sqlite",
            CHANNEL,
            api,
            &upstream.base_url,
        )
        .await;
        let admin = fixture.app_state().admin();
        let provider = admin
            .provider
            .get_provider(fixture.provider_id())
            .await
            .unwrap();
        let credentials = admin
            .provider
            .list_provider_credentials(provider.id)
            .await
            .unwrap();
        assert_eq!(credentials.len(), 1);
        let model_id = fixture.physical_model_id();
        let model = admin.model.get_model_detail(model_id).await.unwrap().model;
        let physical = admin
            .model
            .update_model(
                model_id,
                crate::service::admin::model::UpdateModelInput {
                    expected_revision: model.revision,
                    draft: CapabilityModelDraft {
                        public_name: model.public_name,
                        upstream_model_name: MODEL_ID.into(),
                        is_enabled: true,
                        direct_access_enabled: true,
                        capabilities: ModelCapabilitySet::from_array([
                            ModelCapability::Conversation,
                        ]),
                        default_image_tool_model_id: None,
                    },
                },
            )
            .await
            .unwrap();
        assert_eq!(physical.upstream_model_name, MODEL_ID);
        assert_eq!(
            provider
                .channel_config
                .generation_api_policy()
                .disabled_apis()
                .len(),
            2
        );
        fixture
            .make_scenes_metered(&[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 3_000_000)])
            .await;
        let before = UserRepository::get(fixture.database(), fixture.downstream_user_id())
            .await
            .unwrap()
            .wallet
            .amounts()
            .available();
        let mut count = 0;
        for stream in [false, true] {
            for downstream in DOWNSTREAMS {
                let (response, id) =
                    dispatch_public_conversation(&fixture, downstream, stream).await;
                let kind = response.headers()["content-type"].to_str().unwrap();
                assert!(kind.starts_with(if stream {
                    "text/event-stream"
                } else {
                    "application/json"
                }));
                let (status, body) = consume(response).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{api:?}/{downstream:?}/{stream}: {body}"
                );
                go_command::assert_text_and_terminal(downstream, stream, &body);
                fixture
                    .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
                    .await;
                let terminal = fixture.committed_terminal(&id).await;
                let saved = terminal.input();
                assert_eq!(saved.record.api_id, Some(api));
                assert_eq!(saved.record.downstream_protocol, downstream);
                assert_eq!(saved.record.provider_id.unwrap().get(), provider.id);
                assert_eq!(
                    saved.record.provider_version_id.unwrap().get(),
                    provider.current_version_id
                );
                assert_eq!(
                    saved.record.provider_credential_id.unwrap().get(),
                    credentials[0].id
                );
                assert_eq!(saved.record.model_id.unwrap().get(), model_id);
                assert_eq!(
                    saved.record.model_version_id.unwrap().get(),
                    physical.version_id
                );
                assert_eq!(
                    saved.record.requested_model_name.as_deref(),
                    Some(fixture.requested_model())
                );
                assert_eq!(saved.record.user_id.get(), fixture.downstream_user_id());
                assert_eq!(
                    saved.record.api_key_id.unwrap().get(),
                    fixture.downstream_key_id()
                );
                assert_eq!(saved.data.primary_input_tokens.get(), 2);
                assert_eq!(saved.data.primary_cache_read_input_tokens.get(), 1);
                assert_eq!(saved.data.primary_uncached_input_tokens.get(), 1);
                assert_eq!(saved.data.primary_output_tokens.get(), 1);
                assert!(saved.data.billing_json.pricing_at.is_some());
                assert_eq!(
                    saved.record.upstream_outcome,
                    cyder_domain::enums::UpstreamOutcome::Succeeded
                );
                assert_eq!(saved.data.primary_wallet_amount_picos.get(), 3_000_000);
                let ledger = UserSelfCreditRepository::transactions(
                    fixture.database(),
                    fixture.downstream_user_id(),
                    i64::MAX,
                    None,
                    100,
                )
                .await
                .unwrap();
                assert_eq!(
                    ledger
                        .items
                        .iter()
                        .filter(|row| row.request_id.as_deref() == Some(id.as_str()))
                        .map(|row| row.amount_picos)
                        .collect::<Vec<_>>(),
                    [-3_000_000],
                );
                count += 1;
                let requests = upstream.requests().await;
                assert_eq!(requests.len(), count);
                let request = requests.last().unwrap();
                assert_eq!(request.method, axum::http::Method::POST);
                assert_eq!(request.path, expected_upstream_path(api, stream));
                assert!(request.query.is_none());
                assert_eq!(
                    request.headers["authorization"],
                    "Bearer image-provider-secret"
                );
                assert!(!request.headers.contains_key("x-api-key"));
                assert!(!request.headers.contains_key("x-goog-api-key"));
                assert_eq!(
                    request
                        .headers
                        .get("anthropic-version")
                        .and_then(|value| value.to_str().ok()),
                    (api == ChannelApiId::Messages).then_some("2023-06-01"),
                );
                let payload: Value = serde_json::from_slice(&request.body).unwrap();
                assert_eq!(payload["model"], MODEL_ID);
                assert_eq!(payload["stream"], stream);
                if api == ChannelApiId::ChatCompletions && stream {
                    assert_eq!(payload["stream_options"]["include_usage"], true);
                }
                if api == ChannelApiId::Responses {
                    assert_eq!(payload["store"], false);
                }
                assert!(visited.insert((api, format!("{downstream:?}"), stream)));
            }
        }
        assert_eq!(
            UserRepository::get(fixture.database(), fixture.downstream_user_id())
                .await
                .unwrap()
                .wallet
                .amounts()
                .available(),
            before - 8 * 3_000_000
        );
        upstream.stop().await;
        fixture.close().await;
    }
    assert_eq!(visited.len(), 24);
}

#[tokio::test]
async fn ollama_cloud_prefers_default_for_gemini_and_keeps_logical_and_physical_identity() {
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let mut fixture = ImageRouterFixture::new_for_default_conversation(
        "ollama-cloud-default.sqlite",
        CHANNEL,
        &upstream.base_url,
    )
    .await;
    let logical = fixture.create_follow_target_logical("cloud-logical").await;
    let (response, id) =
        dispatch_public_conversation(&fixture, DownstreamProtocol::Gemini, false).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    go_command::assert_text_and_terminal(DownstreamProtocol::Gemini, false, &body);
    let saved = fixture.committed_terminal(&id).await;
    assert_eq!(
        saved.input().record.api_id,
        Some(ChannelApiId::ChatCompletions)
    );
    assert_eq!(
        saved.input().record.requested_model_name.as_deref(),
        Some("cloud-logical")
    );
    assert_eq!(
        saved.input().record.logical_model_id.unwrap().get(),
        logical
    );
    assert!(saved.input().record.logical_model_version_id.is_some());
    assert_eq!(
        saved.input().record.model_id.unwrap().get(),
        fixture.physical_model_id()
    );
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn ollama_cloud_usage_keeps_explicit_zero_separate_from_missing_observations() {
    use cyder_domain::usage::observation::UsageMeasure;
    for (api, protocol) in APIS {
        let (_, raw) = upstream_response(api, false);
        let mut absent: Value = serde_json::from_slice(raw).unwrap();
        absent.as_object_mut().unwrap().remove("usage");
        let mut zero = absent.clone();
        zero["usage"] = match api {
            ChannelApiId::ChatCompletions => json!({
                "prompt_tokens":0,"completion_tokens":0,"total_tokens":0,
                "prompt_tokens_details":{"cached_tokens":0}
            }),
            ChannelApiId::Responses => json!({
                "input_tokens":0,"output_tokens":0,"total_tokens":0,
                "input_tokens_details":{"cached_tokens":0}
            }),
            ChannelApiId::Messages => json!({
                "input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0
            }),
            _ => unreachable!(),
        };
        let responses = [zero, absent]
            .into_iter()
            .map(|value| ("application/json", Bytes::from(value.to_string())))
            .collect();
        let upstream = MockUpstream::spawn_sequence(responses).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "ollama-cloud-zero-missing.sqlite",
            CHANNEL,
            api,
            &upstream.base_url,
        )
        .await;
        for known in [true, false] {
            let (response, id) = dispatch_public_conversation(&fixture, protocol, false).await;
            assert_eq!(consume(response).await.0, StatusCode::OK);
            let terminal = fixture.committed_terminal(&id).await;
            let data = &terminal.input().data;
            assert_eq!(data.primary_usage_flags.known(1), known, "{api:?}");
            assert_eq!(data.primary_usage_flags.known(2), known, "{api:?}");
            let tokens: Vec<_> = data
                .billing_json
                .usage
                .iter()
                .filter(|row| row.measure == UsageMeasure::Token)
                .collect();
            assert!(!tokens.is_empty());
            if known {
                assert!(
                    tokens
                        .iter()
                        .any(|row| row.quantity.is_some_and(|value| value.get() == 0))
                );
            } else {
                assert!(tokens.iter().all(|row| row.quantity.is_none()));
            }
        }
        assert_eq!(upstream.requests().await.len(), 2);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn ollama_cloud_chat_reasoning_and_function_round_trip_keep_native_content() {
    let tool_reply = json!({
        "id":"chat-tool","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"finish_reason":"tool_calls","message":{
            "role":"assistant","content":null,"reasoning":"working through the lookup",
            "tool_calls":[{"type":"function","id":"call_lookup","function":{
                "name":"lookup","arguments":"{\"id\":1}"
            }}]
        }}],
        "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
    });
    let thinking = String::from_utf8(CHAT_SSE.to_vec()).unwrap().replacen(
        "data: {",
        concat!(
            "data: {\"id\":\"chatcmpl-matrix\",\"object\":\"chat.completion.chunk\",",
            "\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,",
            "\"delta\":{\"reasoning\":\"cloud-thought\"},\"finish_reason\":null}]}\n\n",
            "data: {"
        ),
        1,
    );
    let mut fixtures = vec![
        ("application/json", Bytes::from(tool_reply.to_string())),
        ("application/json", Bytes::from_static(CHAT_JSON)),
    ];
    fixtures.extend(DOWNSTREAMS.map(|_| ("text/event-stream", Bytes::from(thinking.clone()))));
    let upstream = MockUpstream::spawn_sequence(fixtures).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "ollama-cloud-content.sqlite",
        CHANNEL,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model();
    let tools = json!([{"type":"function","name":"lookup","parameters":{"type":"object"}}]);
    let image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=";
    let user_input = json!({"role":"user","content":[
        {"type":"input_text","text":"Look up the item in the image"},
        {"type":"input_image","image_url":format!("data:image/png;base64,{image}")}
    ]});
    let (response, id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":model,"input":[user_input],"tools":tools,"reasoning":{"effort":"low"}
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("working through the lookup"));
    let function = body["output"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call")
        .unwrap();
    let call_id = function["call_id"].as_str().unwrap();
    assert_eq!(function["name"], "lookup");
    assert_eq!(function["arguments"], "{\"id\":1}");
    fixture
        .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
        .await;
    let first = fixture.committed_terminal(&id).await;
    assert_eq!(first.input().data.primary_input_images.get(), 1);
    let (response, id) = fixture.post_json("/openai/v1/responses", json!({
        "model":model,"tools":tools,"input":[
            user_input,
            {"type":"function_call","call_id":call_id,"name":function["name"],"arguments":function["arguments"]},
            {"type":"function_call_output","call_id":call_id,"output":"local result: item 1"},
            {"role":"user","content":"Summarize the result"}
        ]
    })).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    go_command::assert_text_and_terminal(DownstreamProtocol::Responses, false, &body);
    fixture
        .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
        .await;
    for downstream in DOWNSTREAMS {
        let (response, id) = dispatch_public_conversation(&fixture, downstream, true).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{downstream:?}");
        let raw = body["raw"].as_str().unwrap();
        assert!(raw.contains("cloud-thought"), "{downstream:?}: {raw}");
        assert!(raw.contains("\"ok\""), "{downstream:?}: {raw}");
        fixture
            .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
            .await;
    }
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 6);
    let original: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(original["reasoning_effort"], "low");
    assert!(original.to_string().contains(image));
    let continued: Value = serde_json::from_slice(&requests[1].body).unwrap();
    let returned = continued["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["role"] == "tool")
        .unwrap();
    assert_eq!(returned["tool_call_id"], call_id);
    assert_eq!(returned["content"], "local result: item 1");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn ollama_cloud_errors_truncated_streams_and_cancellation_leave_one_dispatch_without_success()
{
    use futures::StreamExt as _;
    use std::{sync::Arc, time::Duration};
    for (api, protocol) in APIS {
        for upstream_status in [StatusCode::TOO_MANY_REQUESTS, StatusCode::OK] {
            let upstream = MockUpstream::spawn_raw_status(
                upstream_status,
                "application/json",
                Bytes::from_static(
                    br#"{"error":{"code":"upstream_rejected","message":"synthetic refusal"}}"#,
                ),
            )
            .await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "ollama-cloud-http-error.sqlite",
                CHANNEL,
                api,
                &upstream.base_url,
            )
            .await;
            let (response, id) = dispatch_public_conversation(&fixture, protocol, false).await;
            consume(response).await;
            fixture
                .assert_native_terminal(&id, "CONVERSATION", "ERROR", true)
                .await;
            let terminal = fixture.committed_terminal(&id).await;
            assert_eq!(
                terminal.input().record.upstream_http_status,
                Some(upstream_status.as_u16())
            );
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.stop().await;
            fixture.close().await;
        }
        let (_, complete) = upstream_response(api, true);
        let first = std::str::from_utf8(complete)
            .unwrap()
            .split("\n\n")
            .next()
            .unwrap();
        let prefix = Bytes::from(format!("{first}\n\n"));
        for cancel in [false, true] {
            let upstream = if cancel {
                MockUpstream::spawn_pending_stream(
                    "text/event-stream",
                    prefix.clone(),
                    Arc::new(tokio::sync::Notify::new()),
                )
                .await
            } else {
                MockUpstream::spawn_raw("text/event-stream", prefix.clone()).await
            };
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "ollama-cloud-stream-ending.sqlite",
                CHANNEL,
                api,
                &upstream.base_url,
            )
            .await;
            let (response, id) = dispatch_public_conversation(&fixture, protocol, true).await;
            if cancel {
                assert_eq!(response.status(), StatusCode::OK);
                let mut body = response.into_body().into_data_stream();
                assert!(
                    tokio::time::timeout(Duration::from_secs(3), body.next())
                        .await
                        .unwrap()
                        .is_some()
                );
                drop(body);
            } else {
                consume(response).await;
            }
            fixture
                .assert_native_terminal(
                    &id,
                    "CONVERSATION",
                    if cancel { "CANCELLED" } else { "ERROR" },
                    true,
                )
                .await;
            let terminal = fixture.committed_terminal(&id).await;
            let data = &terminal.input().data;
            assert_ne!(
                data.primary_usage_flags.status(),
                Some(cyder_domain::request_evidence::facts::UsageStatus::FinalComplete),
                "{api:?}/cancel={cancel}"
            );
            if api != ChannelApiId::Messages {
                assert!(!data.primary_usage_flags.known(2));
            }
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn ollama_cloud_request_rejections_and_contextual_patch_never_dispatch() {
    use cyder_domain::{
        channel::ChannelParameterRuleId,
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{
            RequestPatchApplicability, RequestPatchRuleInput, RequestPatchVariantInput,
        },
    };

    let upstream =
        MockUpstream::spawn_raw("application/json", Bytes::from_static(MESSAGES_JSON)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "ollama-cloud-rejections.sqlite",
        ChannelType::OllamaCloud,
        ChannelApiId::Messages,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model();
    for (path, input) in [
        (
            "/anthropic/v1/messages",
            json!({
                "model":model,"messages":[{"role":"user","content":"hi"}],"max_tokens":8,
                "tool_choice":{"type":"any"},"tools":[{"name":"lookup","input_schema":{"type":"object"}}]
            }),
        ),
        (
            "/anthropic/v1/messages",
            json!({
                "model":model,"messages":[{"role":"user","content":"hi"}],"max_tokens":8,
                "mcp_servers":[{"type":"url","name":"fixture","url":"https://example.test/mcp"}]
            }),
        ),
        (
            "/openai/v1/chat/completions",
            json!({
                "model":model,"messages":[{"role":"user","content":"hi"}],
                "response_format":{"type":"json_schema","json_schema":{"name":"result","schema":{"type":"object"}}}
            }),
        ),
        (
            "/openai/v1/responses",
            json!({
                "model":model,"input":"hi","store":true
            }),
        ),
        (
            "/openai/v1/responses",
            json!({
                "model":model,"input":"hi","tools":[{"type":"web_search_preview"}]
            }),
        ),
        (
            "/openai/v1/responses",
            json!({
                "model":model,"input":[{"type":"custom_tool_call_output","call_id":"example","output":"text"}]
            }),
        ),
    ] {
        let (response, id) = fixture.post_json(path, input).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        fixture
            .assert_native_terminal(&id, "CONVERSATION", "ERROR", false)
            .await;
    }
    let patch = |target: &str, value| RequestPatchVariantInput {
        provider_id: fixture.provider_id(),
        request_contract: ApiRequestContractId::AnthropicMessages,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: target.to_owned(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(value)),
            description: None,
        }],
    };
    let patches = &fixture.app_state().admin().request_patch;
    let invalid = patches
        .create_variant(
            fixture.provider_id(),
            None,
            patch("/tool_choice", json!({"type":"tool","name":"lookup"})),
        )
        .await
        .unwrap();
    assert_eq!(
        invalid.variant.applicability,
        RequestPatchApplicability::InvalidRules
    );
    assert_eq!(
        invalid.variant.parameter_violations[0].rule_id,
        ChannelParameterRuleId::OllamaCloudForcedToolChoice
    );
    fixture.app_state().catalog().reload().await;
    let variants = fixture
        .app_state()
        .catalog()
        .get_request_patch_variants()
        .await
        .unwrap();
    let explain = crate::service::request_patch::resolve_request_patch_plan(
        variants.as_slice(),
        fixture.provider_id(),
        ChannelType::OllamaCloud,
        ApiRequestContractId::AnthropicMessages,
        None,
        None,
    );
    assert_eq!(
        explain.applicability,
        RequestPatchApplicability::InvalidRules
    );
    assert!(!explain.executable);
    let (response, id) =
        dispatch_public_conversation(&fixture, DownstreamProtocol::Anthropic, false).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    fixture
        .assert_native_terminal(&id, "CONVERSATION", "ERROR", false)
        .await;
    let rejected = fixture.committed_terminal(&id).await;
    let rejected = rejected.input();
    assert_eq!(rejected.record.api_id, None);
    assert_eq!(
        rejected.data.detail_json.request_contract,
        Some(ApiRequestContractId::AnthropicMessages)
    );
    let captured = rejected.data.detail_json.patch.as_ref().unwrap();
    assert_eq!(
        captured.version_ids[0].get(),
        invalid.variant.current_version_id
    );
    assert!(captured.evaluation_issue.is_some());

    // The content block's type is supplied only by the request. A standalone
    // SET on its source can't determine whether it describes an image.
    let contextual = patches
        .replace_variant(
            fixture.provider_id(),
            None,
            invalid.variant.id,
            patch(
                "/messages/0/content/0/source",
                json!({"type":"url","url":"https://example.test/image.png"}),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        contextual.variant.applicability,
        RequestPatchApplicability::Applicable
    );
    fixture.app_state().catalog().reload().await;
    let (response, id) = fixture.post_json("/anthropic/v1/messages", json!({
        "model":model,"max_tokens":8,
        "messages":[{"role":"user","content":[
            {"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}}
        ]}]
    })).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    fixture
        .assert_native_terminal(&id, "CONVERSATION", "ERROR", false)
        .await;
    let rejected = fixture.committed_terminal(&id).await;
    assert_eq!(
        rejected
            .input()
            .data
            .detail_json
            .patch
            .as_ref()
            .unwrap()
            .version_ids[0]
            .get(),
        contextual.variant.current_version_id
    );
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}
