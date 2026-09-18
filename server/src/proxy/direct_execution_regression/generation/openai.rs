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
