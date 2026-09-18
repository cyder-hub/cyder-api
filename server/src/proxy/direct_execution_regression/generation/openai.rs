use super::*;

#[test]
fn ollama_openai_compatible_recipe_targets_v1_chat_with_placeholder_bearer() {
    let fixture = ollama_openai_compatible_fixture();
    run_case("ollama-openai-compatible-chat", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.replace_provider_secret("ollama-local").await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("OpenAI-compatible Chat response should be readable");
        let actual: Value = serde_json::from_slice(&response_body)
            .expect("OpenAI-compatible Chat response should be JSON");
        assert_eq!(
            normalized(actual),
            normalized(fixture.non_stream.downstream_response.clone())
        );

        let captured = upstream.requests().await;
        assert_upstream(
            "ollama-openai-compatible-chat",
            &fixture,
            &captured,
            "/v1/chat/completions",
            None,
            &fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        assert_eq!(
            captured[0].headers.get_all("authorization").iter().count(),
            1
        );
        assert_eq!(
            captured[0]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some("Bearer ollama-local")
        );

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.upstream_protocol, Some(UpstreamProtocol::Openai));
        assert_eq!(
            log.channel_type_for_test(),
            Some(ChannelType::OpenaiCompatible)
        );
        assert_eq!(log.model_kind, Some(ModelKind::Chat));
        let serialized_log = serde_json::to_string(&log).expect("RequestRecord should serialize");
        assert!(!serialized_log.contains("ollama-local"));
        assert!(!serialized_log.contains("ollama-openai-compatible"));
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn ollama_openai_compatible_recipe_streams_v1_chat_once() {
    let fixture = ollama_openai_compatible_fixture();
    run_case(
        "ollama-openai-compatible-stream",
        move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: fixture.stream.upstream_events.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router.replace_provider_secret("ollama-local").await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(
                response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.starts_with("text/event-stream"))
            );
            let request_id = assert_downstream_request_identity(&response);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("OpenAI-compatible Chat stream should be readable");
            let actual_events = parse_downstream_events(fixture.protocol, &response_body);
            assert_eq!(
                normalized_events(actual_events),
                normalized_events(fixture.stream.downstream_events.clone())
            );

            let captured = upstream.requests().await;
            assert_upstream(
                "ollama-openai-compatible-stream",
                &fixture,
                &captured,
                "/v1/chat/completions",
                None,
                &fixture.stream.upstream_request,
                &router.requested_model(),
                &request_id,
            );
            assert_eq!(
                captured[0].headers.get_all("authorization").iter().count(),
                1
            );
            assert_eq!(
                captured[0]
                    .headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok()),
                Some("Bearer ollama-local")
            );
            let upstream_body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI-compatible stream request should be JSON");
            assert_eq!(upstream_body["stream"], true);

            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.upstream_protocol, Some(UpstreamProtocol::Openai));
            assert_eq!(
                log.channel_type_for_test(),
                Some(ChannelType::OpenaiCompatible)
            );
            assert_eq!(log.stream_mode, RequestStreamMode::Streaming);
            let serialized_log = serde_json::to_string(&log).expect("stream log should serialize");
            assert!(!serialized_log.contains("ollama-local"));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn all_public_downstream_reasoning_controls_reach_the_openai_target() {
    let openai_response = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.non_stream.upstream_response)
        .expect("openai response fixture");

    for (name, fixture) in fixtures() {
        let upstream_response = openai_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: upstream_response,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.channel_type != ChannelType::OpenaiCompatible {
                router
                    .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
                    .await;
            }

            let mut request = fixture.request.downstream.clone();
            let expected_effort = match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["reasoning_effort"] = json!("medium");
                    "medium"
                }
                DownstreamProtocol::Responses => {
                    request["reasoning"] = json!({
                        "effort": "medium",
                        "summary": "detailed"
                    });
                    "medium"
                }
                DownstreamProtocol::Anthropic => {
                    request["thinking"] = json!({
                        "type": "enabled",
                        "budget_tokens": 1024
                    });
                    "high"
                }
                DownstreamProtocol::Gemini => {
                    request["generationConfig"]["thinkingConfig"] = json!({
                        "thinkingLevel": "medium",
                        "includeThoughts": true
                    });
                    "medium"
                }
            };

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("reasoning response should complete");
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI target request should be JSON");
            assert_eq!(
                body.get("reasoning_effort"),
                Some(&json!(expected_effort)),
                "{name}"
            );
            let serialized = serde_json::to_string(&body).expect("JSON should serialize");
            assert!(!serialized.contains("summary"), "{name}");
            assert!(!serialized.contains("display"), "{name}");
            assert!(!serialized.contains("includeThoughts"), "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstream_multimodal_inputs_reach_the_openai_target() {
    let openai_response = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.non_stream.upstream_response)
        .expect("openai response fixture");

    for (name, fixture) in fixtures() {
        let upstream_response = openai_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: upstream_response,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.channel_type != ChannelType::OpenaiCompatible {
                router
                    .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
                    .await;
            }

            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["messages"] = json!([{
                        "role": "user",
                        "content": [
                            {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ==","detail":"high"}},
                            {"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}},
                            {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}}
                        ]
                    }]);
                }
                DownstreamProtocol::Responses => {
                    request["input"] = json!([{
                        "type": "message",
                        "role": "user",
                        "content": [
                            {"type":"input_image","image_url":"https://example.com/image.png","detail":"high"},
                            {"type":"input_audio","input_audio":{"data":"SUQz","format":"mp3"}},
                            {"type":"input_file","filename":"report.pdf","file_data":"JVBERi0="},
                            {"type":"input_image","file_id":"file_same_target"}
                        ]
                    }]);
                }
                DownstreamProtocol::Anthropic => {
                    request["messages"] = json!([{
                        "role": "user",
                        "content": [
                            {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"ZmFrZQ=="}},
                            {"type":"image","source":{"type":"url","url":"https://example.com/image.webp"}},
                            {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="},"title":"report.pdf"}
                        ]
                    }]);
                }
                DownstreamProtocol::Gemini => {
                    request["contents"] = json!([{
                        "role": "user",
                        "parts": [
                            {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ=="}},
                            {"inlineData":{"mimeType":"audio/wav","data":"UklGRg=="}},
                            {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0=","displayName":"report.pdf"}}
                        ]
                    }]);
                }
            }

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("multimodal response should complete");
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: no retry or upload call");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI target request should be JSON");
            let parts = body["messages"][0]["content"]
                .as_array()
                .expect("OpenAI target should receive typed content parts");
            assert!(
                parts.iter().any(|part| part["type"] == "image_url"),
                "{name}: image input"
            );
            if name != "anthropic" {
                assert!(
                    parts.iter().any(|part| part["type"] == "input_audio"),
                    "{name}: audio input"
                );
            }
            assert!(
                parts.iter().any(|part| part["type"] == "file"),
                "{name}: file input"
            );
            let serialized = serde_json::to_string(&body).expect("JSON should serialize");
            assert!(!serialized.contains("file_data: "), "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstream_structured_outputs_reach_the_openai_target() {
    let openai_response = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.non_stream.upstream_response)
        .expect("openai response fixture");

    for (name, fixture) in fixtures() {
        let upstream_response = openai_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.channel_type != ChannelType::OpenaiCompatible {
                router
                    .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
                    .await;
            }

            let schema = json!({
                "type":"object",
                "properties":{"answer":{"type":"string","minLength":2}},
                "required":["answer"],
                "additionalProperties":false
            });
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["response_format"] = json!({
                        "type":"json_schema",
                        "json_schema":{
                            "name":"answer_contract",
                            "description":"An answer",
                            "schema":schema,
                            "strict":true
                        }
                    });
                }
                DownstreamProtocol::Responses => {
                    request["text"] = json!({"format":{
                        "type":"json_schema",
                        "name":"answer_contract",
                        "description":"An answer",
                        "schema":schema,
                        "strict":true
                    }});
                }
                DownstreamProtocol::Anthropic => {
                    request["output_config"] = json!({"format":{
                        "type":"json_schema",
                        "schema":schema
                    }});
                }
                DownstreamProtocol::Gemini => {
                    request["generationConfig"] = json!({
                        "responseMimeType":"application/json",
                        "responseJsonSchema":schema
                    });
                }
            }

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("structured response should complete");
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: exactly one generation call");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI target request should be JSON");
            let definition = &body["response_format"]["json_schema"];
            assert_eq!(
                body["response_format"]["type"],
                json!("json_schema"),
                "{name}"
            );
            assert!(
                definition["name"]
                    .as_str()
                    .is_some_and(|value| !value.is_empty()),
                "{name}: explicit or stable synthesized name"
            );
            assert_eq!(
                definition["schema"]["properties"]["answer"]["minLength"],
                json!(2),
                "{name}"
            );
            assert_eq!(
                definition["schema"]["additionalProperties"],
                json!(false),
                "{name}"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn portable_tool_lifecycles_reach_openai_and_gemini_json_result_rejects() {
    let openai_response = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.non_stream.upstream_response)
        .expect("openai response fixture");

    for (name, fixture) in fixtures() {
        let upstream_response = openai_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.channel_type != ChannelType::OpenaiCompatible {
                router
                    .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
                    .await;
            }

            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["messages"] = json!([
                        {"role":"assistant","content":null,"tool_calls":[{
                            "id":"call_lookup","type":"function",
                            "function":{"name":"lookup","arguments":"{\"city\":\"Paris\"}"}
                        }]},
                        {"role":"tool","tool_call_id":"call_lookup","content":"{\"ok\":true}"}
                    ]);
                    request["tools"] = json!([{"type":"function","function":{
                        "name":"lookup","parameters":{"type":"object"},"strict":true
                    }}]);
                    request["tool_choice"] =
                        json!({"type":"function","function":{"name":"lookup"}});
                    request["parallel_tool_calls"] = json!(false);
                }
                DownstreamProtocol::Responses => {
                    request["input"] = json!([
                        {"type":"function_call","call_id":"call_lookup","name":"lookup","arguments":"{\"city\":\"Paris\"}"},
                        {"type":"function_call_output","call_id":"call_lookup","output":"{\"ok\":true}"}
                    ]);
                    request["tools"] = json!([{
                        "type":"function","name":"lookup","parameters":{"type":"object"},"strict":true
                    }]);
                    request["tool_choice"] = json!({"type":"function","name":"lookup"});
                    request["parallel_tool_calls"] = json!(false);
                }
                DownstreamProtocol::Anthropic => {
                    request["messages"] = json!([
                        {"role":"assistant","content":[{"type":"tool_use","id":"call_lookup","name":"lookup","input":{"city":"Paris"}}]},
                        {"role":"user","content":[{"type":"tool_result","tool_use_id":"call_lookup","content":"{\"ok\":true}"}]}
                    ]);
                    request["tools"] = json!([{
                        "name":"lookup","input_schema":{"type":"object"},"strict":true
                    }]);
                    request["tool_choice"] = json!({
                        "type":"tool","name":"lookup","disable_parallel_tool_use":true
                    });
                }
                DownstreamProtocol::Gemini => {
                    request["contents"] = json!([
                        {"role":"model","parts":[{"functionCall":{"name":"lookup","args":{"city":"Paris"}}}]},
                        {"role":"user","parts":[{"functionResponse":{"name":"lookup","response":{"ok":true}}}]}
                    ]);
                    request["tools"] = json!([{"functionDeclarations":[{
                        "name":"lookup","parameters":{"type":"object"}
                    }]}]);
                    request["toolConfig"] = json!({"functionCallingConfig":{
                        "mode":"VALIDATED","allowedFunctionNames":["lookup"]
                    }});
                }
            }

            let response = router.send(&fixture, false, &request).await;
            let status = response.status();
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("tool lifecycle response should complete");
            if fixture.protocol == DownstreamProtocol::Gemini {
                assert_eq!(status, StatusCode::BAD_REQUEST, "{name}");
                assert!(String::from_utf8_lossy(&response_body).contains("invalid_request_error"));
                assert!(
                    upstream.requests().await.is_empty(),
                    "major-loss Gemini tool results must stop before dispatch"
                );
                let record = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_eq!(record.terminal_stage, ExecutionStage::Transform);
                router.wait_for_api_key_lease_release().await;
                upstream.shutdown().await;
                return;
            }
            assert_eq!(
                status,
                StatusCode::OK,
                "{name}: {}",
                String::from_utf8_lossy(&response_body)
            );
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: exactly one generation call");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI target request should be JSON");
            assert_eq!(body["tools"][0]["function"]["strict"], true, "{name}");
            let assistant = body["messages"]
                .as_array()
                .and_then(|messages| {
                    messages
                        .iter()
                        .find(|message| message["role"] == "assistant")
                })
                .expect("assistant tool call message");
            let tool = body["messages"]
                .as_array()
                .and_then(|messages| messages.iter().find(|message| message["role"] == "tool"))
                .expect("tool result message");
            assert_eq!(
                assistant["tool_calls"][0]["id"], tool["tool_call_id"],
                "{name}: call/result correlation"
            );
            assert_eq!(
                assistant["tool_calls"][0]["function"]["name"], "lookup",
                "{name}"
            );
            if fixture.protocol != DownstreamProtocol::Gemini {
                assert_eq!(body["parallel_tool_calls"], false, "{name}");
            }
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_openai_done_closes_upstream_and_finalizes_once() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: Value::String("[DONE]".to_string()),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("[DONE] should terminate the downstream stream cleanly");
        assert_eq!(body, Bytes::from_static(b"data: [DONE]\n\n"));
        dropped.wait().await;
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(log.error_code.is_none());
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        let contexts = persisted_sink.contexts.lock().await;
        assert_eq!(contexts.len(), 1);
        drop(contexts);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn clinepass_non_stream_transport_and_writer_keep_inner_usage_for_success_and_failure() {
    for success in [true, false] {
        let mut fixture = fixtures()
            .into_iter()
            .find(|(name, _)| *name == "openai")
            .unwrap()
            .1;
        fixture.channel_type = ChannelType::Clinepass;
        let name = format!("clinepass-production-envelope-{success}");
        run_case(&name, move |context| async move {
            let completion = json!({
                "id":"gen_sample", "object":"chat.completion", "created":1, "model":"vendor/deepseek",
                "choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"Hello!"}}],
                "usage":{"prompt_tokens":38,"completion_tokens":42,"total_tokens":80,
                    "prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":32}}
            });
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"data":completion,"success":success}),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .update_model_upstream_name("cline-pass/test-model".into())
                .await
                .unwrap();
            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status().is_success(), success);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            if success {
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(
                    body.pointer("/choices/0/message/content"),
                    Some(&json!("Hello!"))
                );
                assert_eq!(body.pointer("/usage/completion_tokens"), Some(&json!(42)));
                assert!(body.get("data").is_none());
                assert!(body.get("success").is_none());
            }
            let log = router
                .wait_for_record(if success {
                    RequestRecordStatus::Success
                } else {
                    RequestRecordStatus::Error
                })
                .await;
            assert_eq!(
                log.upstream_outcome,
                if success {
                    UpstreamOutcome::Succeeded
                } else {
                    UpstreamOutcome::Failed
                }
            );
            assert_eq!(log.channel_type_for_test(), Some(ChannelType::Clinepass));
            assert_eq!(
                log.channel_api_selection_reason_for_test(),
                Some(cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch)
            );
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .unwrap()
            .unwrap();
            fact.validate_for_profile(UsageProducerProfile::ClinepassChatGeneration)
                .unwrap();
            assert_eq!(
                fact.meters().get(UsageMeter::TokenOutput).quantity(),
                Some(42)
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenUncachedInput).quantity(),
                Some(38)
            );
            assert_eq!(
                fact.details()
                    .get(UsageDetail::ReasoningOutputTokens)
                    .quantity(),
                Some(32)
            );
            assert_eq!(
                fact.meters().get(UsageMeter::ImageOutputCount),
                UsageValue::NotApplicable
            );
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].path, "/api/v1/chat/completions");
            let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
            assert_eq!(sent["model"], "cline-pass/test-model");
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        });
    }
}

#[test]
fn deepseek_three_production_apis_persist_their_dedicated_usage_profiles() {
    for (name, mut fixture) in fixtures()
        .into_iter()
        .filter(|(_, fixture)| fixture.protocol != DownstreamProtocol::Gemini)
    {
        let native_fixtures = match fixture.protocol {
            DownstreamProtocol::Openai => openai_target_fixtures(),
            DownstreamProtocol::Responses => responses_target_fixtures(),
            DownstreamProtocol::Anthropic => anthropic_target_fixtures(),
            DownstreamProtocol::Gemini => unreachable!(),
        };
        fixture.non_stream.upstream_response = native_fixtures
            .into_iter()
            .find(|(_, native)| native.protocol == fixture.protocol)
            .unwrap()
            .1
            .non_stream
            .upstream_response;
        fixture.channel_type = ChannelType::Deepseek;
        let case = format!("deepseek-production-{name}");
        run_case(&case, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.channel_type_for_test(), Some(ChannelType::Deepseek));
            let (profile, path) = match fixture.protocol {
                DownstreamProtocol::Openai => (
                    UsageProducerProfile::DeepseekChatGeneration,
                    "/chat/completions",
                ),
                DownstreamProtocol::Responses => (
                    UsageProducerProfile::DeepseekResponsesGeneration,
                    "/responses",
                ),
                DownstreamProtocol::Anthropic => (
                    UsageProducerProfile::DeepseekMessagesGeneration,
                    "/anthropic/v1/messages",
                ),
                DownstreamProtocol::Gemini => unreachable!(),
            };
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .unwrap()
            .unwrap();
            fact.validate_for_profile(profile).unwrap();
            assert_eq!(
                fact.meters().get(UsageMeter::TokenOutput).quantity(),
                Some(7)
            );
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].path, path);
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn generation_policy_mutation_keeps_inflight_and_historical_selection_and_disables_dispatch() {
    let mut fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .unwrap()
        .1;
    fixture.channel_type = ChannelType::Openai;
    run_case(
        "generation-policy-inflight-freeze",
        move |context| async move {
            let (old_upstream, gate) = TestUpstream::spawn_gated_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let next_upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                responses_target_golden().non_stream_response,
            )
            .await;
            let router =
                Arc::new(RouterFixture::new(context, &fixture, &old_upstream.base_url).await);
            let provider = cyder_database::provider::ProviderVersionedRepository::get(
                &router.app_state.database(),
                router.provider_id,
            )
            .await
            .unwrap();
            let old_version = provider.current.id;
            let old_policy = provider
                .current
                .channel_config
                .generation_api_policy()
                .clone();
            let pending_router = Arc::clone(&router);
            let pending_fixture = fixture.clone();
            let pending = tokio::spawn(async move {
                let response = pending_router
                    .send(&pending_fixture, false, &pending_fixture.request.downstream)
                    .await;
                assert_eq!(response.status(), StatusCode::OK);
                let id = assert_downstream_request_identity(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                id
            });
            gate.wait_arrived().await;
            let policy = cyder_domain::channel::GenerationApiPolicy::try_new(
                ChannelType::Openai,
                cyder_domain::channel::ChannelApiId::Responses,
                [cyder_domain::channel::ChannelApiId::ChatCompletions],
            )
            .unwrap();
            let mut config =
                RouterFixture::channel_config(ChannelType::Openai, &next_upstream.base_url, false);
            config.set_generation_api_policy(policy.clone()).unwrap();
            router
                .app_state
                .admin()
                .provider
                .update_provider(
                    router.provider_id,
                    ProviderUpdateInput {
                        expected_revision: provider.root.revision,
                        name: provider.current.name,
                        is_enabled: true,
                        credential_selection_mode: provider.current.credential_selection_mode,
                        channel_type: ChannelType::Openai,
                        channel_config: config,
                        balance_query_config: None,
                    },
                )
                .await
                .unwrap();
            gate.release();
            let old_request = pending.await.unwrap();
            router.wait_for_record(RequestRecordStatus::Success).await;
            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            let next_request = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.app_state.flush_request_records().await;
            let old = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &old_request,
            )
            .await
            .unwrap();
            let next = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &next_request,
            )
            .await
            .unwrap();
            let old_api = old.target.as_ref().unwrap().channel_api.as_ref().unwrap();
            let next_api = next.target.as_ref().unwrap().channel_api.as_ref().unwrap();
            assert_eq!(old_api.identity.provider_version_id(), old_version);
            assert_ne!(next_api.identity.provider_version_id(), old_version);
            assert_eq!(
                old_api.generation_api_policy.as_ref().unwrap().policy(),
                &old_policy
            );
            assert_eq!(
                next_api.generation_api_policy.as_ref().unwrap().policy(),
                &policy
            );
            assert_eq!(
                old_api.identity.api().api_id,
                cyder_domain::channel::ChannelApiId::ChatCompletions
            );
            assert_eq!(
                next_api.identity.api().api_id,
                cyder_domain::channel::ChannelApiId::Responses
            );
            // Manager projections must retain each request's frozen policy after the update.
            for (request_id, historical_api) in [(&old_request, old_api), (&next_request, next_api)]
            {
                let detail = router
                    .app_state
                    .admin()
                    .request_record
                    .get(request_id)
                    .await
                    .unwrap();
                let detail = serde_json::to_value(detail).unwrap();
                assert_eq!(
                    detail["target"]["channel_api"],
                    serde_json::to_value(historical_api).unwrap()
                );
                let timeline = router
                    .app_state
                    .admin()
                    .request_record
                    .diagnostics(request_id)
                    .await
                    .unwrap();
                let timeline = serde_json::to_value(timeline).unwrap();
                let selected = timeline["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|event| event["kind"] == "CHANNEL_API_SELECTED")
                    .unwrap();
                assert!(selected["detail"]["generation_selection"].is_object());
            }
            assert_eq!(old_upstream.requests().await.len(), 1);
            assert_eq!(next_upstream.requests().await.len(), 1);
            assert_eq!(
                old_upstream.requests().await[0].path,
                "/v1/chat/completions"
            );
            assert_eq!(next_upstream.requests().await[0].path, "/v1/responses");
            let mut chat_only = fixture.request.downstream.clone();
            chat_only["messages"][0]["name"] = json!("caller-name");
            let rejected = router.send(&fixture, false, &chat_only).await;
            assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
            axum::body::to_bytes(rejected.into_body(), usize::MAX)
                .await
                .unwrap();
            let failure = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(failure.upstream_outcome, UpstreamOutcome::NotDispatched);
            assert_eq!(old_upstream.requests().await.len(), 1);
            assert_eq!(next_upstream.requests().await.len(), 1);
            router.wait_for_api_key_lease_release().await;
            old_upstream.shutdown().await;
            next_upstream.shutdown().await;
        },
    );
}
