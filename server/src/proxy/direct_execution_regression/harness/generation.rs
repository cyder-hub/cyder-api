fn assert_gemini_base_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Gemini target fixture for base cell");

    let non_stream_fixture = fixture.clone();
    let case_name = format!("{test_name}-non-stream");
    let runtime_name = case_name.clone();
    run_case(&runtime_name, move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            non_stream_fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = RouterFixture::new(context, &non_stream_fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(
                &non_stream_fixture,
                false,
                &non_stream_fixture.request.downstream,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK, "{case_name}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Gemini base non-stream response should read");
        let body: Value =
            serde_json::from_slice(&body).expect("Gemini base non-stream response should be JSON");
        assert_eq!(
            gemini_non_stream_text(protocol, &body),
            Some("baseline pong"),
            "{case_name}"
        );
        let (pointer, terminal) = match protocol {
            DownstreamProtocol::Openai => ("/choices/0/finish_reason", "stop"),
            DownstreamProtocol::Responses => ("/status", "completed"),
            DownstreamProtocol::Anthropic => ("/stop_reason", "end_turn"),
            DownstreamProtocol::Gemini => ("/candidates/0/finishReason", "STOP"),
        };
        assert_eq!(
            body.pointer(pointer).and_then(Value::as_str),
            Some(terminal),
            "{case_name}: normal terminal"
        );
        assert_gemini_non_stream_usage(protocol, &body, &case_name);
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &non_stream_fixture,
            &captured,
            &non_stream_fixture.request.upstream_path,
            None,
            &non_stream_fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        assert_eq!(
            router.app_state.secret_encryption().decrypt_call_count(),
            1,
            "{case_name}: one credential resolution"
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.request_id, request_id, "{case_name}");
        assert_request_record_common(&router, &non_stream_fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(
            log.stream_mode,
            RequestStreamMode::NonStreaming,
            "{case_name}"
        );
        assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
        assert!(log.error_code.is_none(), "{case_name}");
        assert_gemini_usage_fact(&router, &log, false, &case_name).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1, "{case_name}");
        assert_eq!(persisted_sink.contexts.lock().await.len(), 1, "{case_name}");
        assert_eq!(captured.len(), 1, "{case_name}: no retry");
        upstream.shutdown().await;
    });

    let stream_fixture = fixture.clone();
    let case_name = format!("{test_name}-stream");
    let runtime_name = case_name.clone();
    run_case(&runtime_name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: stream_fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &stream_fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(
                &stream_fixture,
                true,
                &stream_fixture.stream.downstream_request,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK, "{case_name}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = timeout(
            WAIT_TIMEOUT,
            axum::body::to_bytes(response.into_body(), usize::MAX),
        )
        .await
        .expect("Gemini base stream should terminate")
        .expect("Gemini base stream should read");
        let events = parse_downstream_events(protocol, &body);
        assert_eq!(
            stream_text(protocol, &events),
            "baseline pong",
            "{case_name}"
        );
        assert_gemini_success_stream_terminal(
            protocol,
            &events,
            &body,
            &stream_fixture.stream.upstream_events,
            &case_name,
        );
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &stream_fixture,
            &captured,
            &stream_fixture.stream.upstream_path,
            stream_fixture.stream.upstream_query.as_deref(),
            &stream_fixture.stream.upstream_request,
            &router.requested_model(),
            &request_id,
        );
        assert_eq!(
            router.app_state.secret_encryption().decrypt_call_count(),
            1,
            "{case_name}: one credential resolution"
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.request_id, request_id, "{case_name}");
        assert_request_record_common(&router, &stream_fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(log.stream_mode, RequestStreamMode::Streaming, "{case_name}");
        assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
        assert!(log.error_code.is_none(), "{case_name}");
        assert_gemini_usage_fact(&router, &log, true, &case_name).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1, "{case_name}");
        assert_eq!(persisted_sink.contexts.lock().await.len(), 1, "{case_name}");
        assert_eq!(captured.len(), 1, "{case_name}: no retry");
        upstream.shutdown().await;
    });

    let error_fixture = fixture.clone();
    let error_response = gemini_target_golden().error.http_429.response;
    let case_name = format!("{test_name}-upstream-error");
    let runtime_name = case_name.clone();
    run_case(&runtime_name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::TOO_MANY_REQUESTS, error_response.clone()).await;
        let router = RouterFixture::new(context, &error_fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(
                &error_fixture,
                false,
                &error_fixture.error.downstream_request,
            )
            .await;

        assert_eq!(
            response.status(),
            StatusCode::TOO_MANY_REQUESTS,
            "{case_name}"
        );
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Gemini 429 envelope should read");
        let body: Value = serde_json::from_slice(&body).expect("Gemini 429 envelope JSON");
        assert_eq!(
            downstream_error_code(&body, protocol),
            Some("upstream_rate_limit_error"),
            "{case_name}"
        );
        assert_eq!(
            body.pointer("/upstream_error/body"),
            Some(&error_response),
            "{case_name}: authentic bounded Gemini error"
        );
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &error_fixture,
            &captured,
            &error_fixture.request.upstream_path,
            None,
            &error_fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        assert_eq!(
            router.app_state.secret_encryption().decrypt_call_count(),
            1,
            "{case_name}: one credential resolution"
        );
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.request_id, request_id, "{case_name}");
        assert_request_record_common(&router, &error_fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(log.upstream_http_status, Some(429), "{case_name}");
        assert_eq!(
            log.error_code.as_deref(),
            Some("upstream_rate_limit_error"),
            "{case_name}"
        );
        assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
        router.wait_for_api_key_lease_release().await;
        router.assert_no_api_key_usage_charge(&case_name).await;
        assert_eq!(router.request_records().await.len(), 1, "{case_name}");
        assert_eq!(persisted_sink.contexts.lock().await.len(), 1, "{case_name}");
        assert_eq!(captured.len(), 1, "{case_name}: no retry");
        upstream.shutdown().await;
    });

    let cancellation_fixture = fixture;
    let case_name = format!("{test_name}-cancellation");
    let runtime_name = case_name.clone();
    run_case(&runtime_name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: cancellation_fixture
                .cancellation
                .first_upstream_event
                .clone(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &cancellation_fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(
                &cancellation_fixture,
                true,
                &cancellation_fixture.cancellation.downstream_request,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK, "{case_name}");
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        let first = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("Gemini cancellation first frame deadline")
            .expect("Gemini cancellation first frame")
            .expect("Gemini cancellation first frame should read");
        assert!(!first.is_empty(), "{case_name}");
        drop(body);
        dropped.wait().await;
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &cancellation_fixture,
            &captured,
            &cancellation_fixture.cancellation.upstream_path,
            cancellation_fixture.cancellation.upstream_query.as_deref(),
            &cancellation_fixture.cancellation.upstream_request,
            &router.requested_model(),
            &request_id,
        );
        assert_eq!(
            router.app_state.secret_encryption().decrypt_call_count(),
            1,
            "{case_name}: one credential resolution"
        );
        let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
        assert_eq!(log.request_id, request_id, "{case_name}");
        assert_request_record_common(&router, &cancellation_fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
        assert_eq!(
            log.error_code.as_deref(),
            Some("client_cancelled_error"),
            "{case_name}"
        );
        assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
        router.wait_for_api_key_lease_release().await;
        router.assert_no_api_key_usage_charge(&case_name).await;
        assert_eq!(router.request_records().await.len(), 1, "{case_name}");
        assert_eq!(captured.len(), 1, "{case_name}: no retry");
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::DownstreamSend,
            ResponseVisibility::BodyStarted,
        )
        .await;
        upstream.shutdown().await;
    });
}

macro_rules! gemini_base_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_gemini_base_cell(stringify!($name), $protocol);
        }
    };
}

gemini_base_cell_test!(
    openai_to_gemini_base_cell_is_verified,
    DownstreamProtocol::Openai
);
gemini_base_cell_test!(
    responses_to_gemini_base_cell_is_verified,
    DownstreamProtocol::Responses
);
gemini_base_cell_test!(
    anthropic_to_gemini_base_cell_is_verified,
    DownstreamProtocol::Anthropic
);
gemini_base_cell_test!(
    gemini_to_gemini_base_cell_is_verified,
    DownstreamProtocol::Gemini
);

fn assert_anthropic_base_request_cell(fixture_name: &'static str) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == fixture_name)
        .unwrap_or_else(|| panic!("{fixture_name}: Anthropic target fixture"));

    for is_stream in [false, true] {
        let fixture = fixture.clone();
        let case_name = format!(
            "{fixture_name}-to-anthropic-base-request-{}",
            if is_stream { "stream" } else { "non-stream" }
        );
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::TOO_MANY_REQUESTS,
                body: fixture.error.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    RequestPatchVariantInput {
                        provider_id: router.provider_id,
                        request_contract: router.request_contract,
                        model_id: None,
                        suffix: None,
                        enabled: true,
                        expose_in_models: false,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Header,
                            target: "anthropic-beta".to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!("direct-execution-evidence"))),
                            description: Some(
                                "Anthropic request evidence Source Patch".to_string(),
                            ),
                        }],
                    },
                )
                .await
                .expect("Anthropic evidence Patch should save");
            router
                .app_state
                .catalog()
                .invalidate_models_catalog()
                .await
                .expect("Anthropic evidence Patch should invalidate catalog");
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let mut downstream_request = if is_stream {
                fixture.stream.downstream_request.clone()
            } else {
                fixture.request.downstream.clone()
            };
            let mut expected_body = if is_stream {
                fixture.stream.upstream_request.clone()
            } else {
                fixture.request.upstream.clone()
            };
            if fixture.protocol == DownstreamProtocol::Anthropic {
                let extension = json!({"preserved": true});
                downstream_request["vendor_extension"] = extension.clone();
                expected_body["vendor_extension"] = extension;
            }

            let response = router.send(&fixture, is_stream, &downstream_request).await;

            assert_eq!(
                response.status(),
                StatusCode::TOO_MANY_REQUESTS,
                "{case_name}"
            );
            let request_id = assert_downstream_request_identity(&response);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Anthropic upstream error response should be consumed");
            let response_body: Value = serde_json::from_slice(&response_body)
                .expect("Anthropic downstream error should remain JSON");
            assert_eq!(
                downstream_error_code(&response_body, fixture.protocol),
                Some("upstream_rate_limit_error"),
                "{case_name}: external response"
            );

            let captured = upstream.requests().await;
            let expected_path = if is_stream {
                &fixture.stream.upstream_path
            } else {
                &fixture.request.upstream_path
            };
            assert_upstream(
                fixture_name,
                &fixture,
                &captured,
                expected_path,
                None,
                &expected_body,
                &router.requested_model(),
                &request_id,
            );
            let request = &captured[0];
            assert_eq!(
                request
                    .headers
                    .get("anthropic-version")
                    .and_then(|value| value.to_str().ok()),
                Some("2023-06-01"),
                "{case_name}: fixed version"
            );
            assert_eq!(
                request
                    .headers
                    .get("anthropic-beta")
                    .and_then(|value| value.to_str().ok()),
                Some("direct-execution-evidence"),
                "{case_name}: Source Patch"
            );
            assert_eq!(
                request
                    .headers
                    .get("x-api-key")
                    .and_then(|value| value.to_str().ok()),
                Some(PROVIDER_SECRET),
                "{case_name}: Anthropic credential"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                1,
                "{case_name}: exactly one Provider Key resolution"
            );

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.upstream_http_status, Some(429), "{case_name}");
            assert_eq!(log.error_code.as_deref(), Some("upstream_rate_limit_error"));
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

fn portable_tools_downstream_request(protocol: DownstreamProtocol, requested_model: &str) -> Value {
    match protocol {
        DownstreamProtocol::Openai => json!({
            "model":requested_model,
            "messages":[
                {"role":"assistant","tool_calls":[
                    {"id":"call-weather","type":"function","function":{"name":"weather","arguments":"{\"city\":\"Paris\"}"}},
                    {"id":"call-time","type":"function","function":{"name":"time","arguments":"{\"zone\":\"UTC\"}"}}
                ]},
                {"role":"tool","tool_call_id":"call-weather","content":"21"},
                {"role":"tool","tool_call_id":"call-time","content":"12:00"}
            ],
            "tools":[
                {"type":"function","function":{"name":"weather","description":"weather lookup","parameters":{"type":"object"},"strict":true}},
                {"type":"function","function":{"name":"time","description":"time lookup","parameters":{"type":"object"},"strict":false}}
            ],
            "tool_choice":{"type":"function","function":{"name":"weather"}},
            "parallel_tool_calls":false
        }),
        DownstreamProtocol::Responses => json!({
            "model":requested_model,
            "input":[
                {"type":"function_call","id":"fc-weather","call_id":"response-weather","name":"weather","arguments":"{\"city\":\"Paris\"}"},
                {"type":"function_call","id":"fc-time","call_id":"response-time","name":"time","arguments":"{\"zone\":\"UTC\"}"},
                {"type":"function_call_output","id":"fco-weather","call_id":"response-weather","output":{"temp":21}},
                {"type":"function_call_output","id":"fco-time","call_id":"response-time","output":"12:00"}
            ],
            "tools":[
                {"type":"function","name":"weather","description":"weather lookup","parameters":{"type":"object"},"strict":true},
                {"type":"function","name":"time","description":"time lookup","parameters":{"type":"object"},"strict":false}
            ],
            "tool_choice":{"type":"allowed_tools","mode":"required","tools":[
                {"type":"function","name":"weather"},{"type":"function","name":"time"}
            ]},
            "parallel_tool_calls":false
        }),
        DownstreamProtocol::Anthropic => json!({
            "model":requested_model,"max_tokens":64,
            "messages":[
                {"role":"assistant","content":[
                    {"type":"tool_use","id":"anthropic-weather","name":"weather","input":{"city":"Paris"}},
                    {"type":"tool_use","id":"anthropic-time","name":"time","input":{"zone":"UTC"}}
                ]},
                {"role":"user","content":[
                    {"type":"tool_result","tool_use_id":"anthropic-weather","content":"{\"temp\":21}"},
                    {"type":"tool_result","tool_use_id":"anthropic-time","content":"12:00"},
                    {"type":"text","text":"summarize"}
                ]}
            ],
            "tools":[
                {"name":"weather","description":"weather lookup","input_schema":{"type":"object"},"strict":true},
                {"name":"time","description":"time lookup","input_schema":{"type":"object"},"strict":false}
            ],
            "tool_choice":{"type":"any","disable_parallel_tool_use":true}
        }),
        DownstreamProtocol::Gemini => json!({
            "contents":[
                {"role":"model","parts":[
                    {"functionCall":{"name":"weather","args":{"city":"Paris"}}},
                    {"functionCall":{"name":"time","args":{"zone":"UTC"}}}
                ]},
                {"role":"user","parts":[
                    {"text":"summarize"},
                    {"functionResponse":{"name":"weather","response":{"temp":21}}},
                    {"functionResponse":{"name":"time","response":{"result":"12:00"}}}
                ]}
            ],
            "tools":[{"functionDeclarations":[
                {"name":"weather","description":"weather lookup","parameters":{"type":"object"}},
                {"name":"time","description":"time lookup","parameters":{"type":"object"}}
            ]}],
            "toolConfig":{"functionCallingConfig":{"mode":"ANY","allowedFunctionNames":["weather","time"]}}
        }),
    }
}

fn anthropic_portable_tools_response() -> Value {
    json!({
        "id":"msg_portable_tools",
        "type":"message",
        "role":"assistant",
        "content":[
            {"type":"text","text":"calling tools"},
            {"type":"tool_use","id":"up-call-weather","name":"weather","input":{"city":"Berlin"}},
            {"type":"tool_use","id":"up-call-time","name":"time","input":{"zone":"UTC"}}
        ],
        "model":UPSTREAM_MODEL,
        "stop_reason":"tool_use",
        "stop_sequence":null,
        "usage":{"input_tokens":11,"output_tokens":7}
    })
}

fn assert_portable_tool_response(protocol: DownstreamProtocol, body: &Value, case_name: &str) {
    match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(
                body["choices"][0]["finish_reason"], "tool_calls",
                "{case_name}"
            );
            assert_eq!(
                body["choices"][0]["message"]["tool_calls"][0]["id"],
                "up-call-weather"
            );
            assert_eq!(
                body["choices"][0]["message"]["tool_calls"][1]["id"],
                "up-call-time"
            );
        }
        DownstreamProtocol::Responses => {
            let output = body["output"].as_array().expect("Responses tool output");
            let call_ids = output
                .iter()
                .filter(|item| item["type"] == "function_call")
                .filter_map(|item| item["call_id"].as_str())
                .collect::<Vec<_>>();
            assert_eq!(
                call_ids,
                vec!["up-call-weather", "up-call-time"],
                "{case_name}"
            );
        }
        DownstreamProtocol::Anthropic => {
            assert_eq!(body["stop_reason"], "tool_use", "{case_name}");
            assert_eq!(body["content"][1]["id"], "up-call-weather");
            assert_eq!(body["content"][2]["id"], "up-call-time");
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(body["candidates"][0]["finishReason"], "STOP", "{case_name}");
            assert_eq!(
                body["candidates"][0]["content"]["parts"][1]["functionCall"]["name"],
                "weather"
            );
            assert_eq!(
                body["candidates"][0]["content"]["parts"][2]["functionCall"]["name"],
                "time"
            );
        }
    }
}

fn assert_anthropic_portable_tools_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for portable tools");
    run_case(test_name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, anthropic_portable_tools_response()).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let request = portable_tools_downstream_request(protocol, &router.requested_model());

        let response = router.send(&fixture, false, &request).await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("portable tools response should read");
        let body: Value = serde_json::from_slice(&body).expect("portable tools response JSON");
        assert_portable_tool_response(protocol, &body, test_name);

        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1, "{test_name}: exactly one upstream call");
        assert_eq!(captured[0].method, Method::POST);
        assert_eq!(captured[0].path, "/v1/messages");
        assert_eq!(captured[0].query, None);
        assert_eq!(
            captured[0]
                .headers
                .get("anthropic-version")
                .and_then(|value| value.to_str().ok()),
            Some("2023-06-01")
        );
        assert_eq!(
            captured[0]
                .headers
                .get(&X_REQUEST_ID)
                .and_then(|value| value.to_str().ok()),
            Some(request_id.as_str())
        );
        let target: Value =
            serde_json::from_slice(&captured[0].body).expect("portable Anthropic target body");
        assert_eq!(target["model"], UPSTREAM_MODEL);
        assert_eq!(
            target["max_tokens"],
            if protocol == DownstreamProtocol::Anthropic {
                64
            } else {
                4096
            }
        );
        assert!(target.get("stream").is_none_or(|stream| stream == false));
        assert_eq!(target["tools"].as_array().map(Vec::len), Some(2));
        assert_eq!(target["tools"][0]["name"], "weather");
        assert_eq!(target["tools"][0]["description"], "weather lookup");
        assert_eq!(target["tools"][0]["input_schema"], json!({"type":"object"}));
        assert_eq!(target["tools"][0]["strict"], true);
        assert_eq!(target["tools"][1]["name"], "time");
        assert_eq!(
            target["tool_choice"]["type"],
            if protocol == DownstreamProtocol::Openai {
                "tool"
            } else {
                "any"
            }
        );
        if protocol == DownstreamProtocol::Openai {
            assert_eq!(target["tool_choice"]["name"], "weather");
        }
        if protocol == DownstreamProtocol::Gemini {
            assert!(
                target["tool_choice"]
                    .get("disable_parallel_tool_use")
                    .is_none()
            );
        } else {
            assert_eq!(target["tool_choice"]["disable_parallel_tool_use"], true);
        }

        let messages = target["messages"]
            .as_array()
            .expect("portable target messages");
        let call_ids = messages
            .iter()
            .flat_map(|message| message["content"].as_array().into_iter().flatten())
            .filter(|block| block["type"] == "tool_use")
            .filter_map(|block| block["id"].as_str())
            .collect::<Vec<_>>();
        let result_ids = messages
            .iter()
            .flat_map(|message| message["content"].as_array().into_iter().flatten())
            .filter(|block| block["type"] == "tool_result")
            .filter_map(|block| block["tool_use_id"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            call_ids, result_ids,
            "{test_name}: stable call/result correlation"
        );
        for message in messages {
            if let Some(blocks) = message["content"].as_array() {
                let first_text = blocks.iter().position(|block| block["type"] == "text");
                let last_result = blocks
                    .iter()
                    .rposition(|block| block["type"] == "tool_result");
                assert!(
                    first_text
                        .zip(last_result)
                        .is_none_or(|(text, result)| result < text)
                );
            }
        }

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_portable_tools_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_portable_tools_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_portable_tools_cell_test!(
    openai_to_anthropic_tools_cell_is_full,
    DownstreamProtocol::Openai
);
anthropic_portable_tools_cell_test!(
    responses_to_anthropic_tools_cell_is_full,
    DownstreamProtocol::Responses
);
anthropic_portable_tools_cell_test!(
    anthropic_to_anthropic_tools_cell_is_full,
    DownstreamProtocol::Anthropic
);
anthropic_portable_tools_cell_test!(
    gemini_to_anthropic_tools_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini
);

fn anthropic_multimodal_downstream_request(
    protocol: DownstreamProtocol,
    requested_model: &str,
) -> Value {
    match protocol {
        DownstreamProtocol::Openai => json!({
            "model":requested_model,
            "messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":"https://images.example.com/photo.webp","detail":"high"}},
                {"type":"image_url","image_url":{"url":"data:image/gif;base64,ZmFrZQ=="}},
                {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}},
                {"type":"file","file":{"filename":"notes.md","file_data":"IyBub3Rlcw=="}}
            ]}]
        }),
        DownstreamProtocol::Responses => json!({
            "model":requested_model,
            "input":[{"type":"message","role":"user","content":[
                {"type":"input_image","image_url":"data:image/webp;base64,ZmFrZQ==","detail":"low"},
                {"type":"input_file","filename":"remote.pdf","file_url":"https://files.example.com/remote.pdf"},
                {"type":"input_file","filename":"data.json","file_data":"eyJvayI6dHJ1ZX0="}
            ]}]
        }),
        DownstreamProtocol::Anthropic => json!({
            "model":requested_model,
            "max_tokens":64,
            "messages":[{"role":"user","content":[
                {"type":"image","source":{"type":"url","url":"https://images.example.com/photo.png"}},
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}},
                {"type":"document","title":"report.pdf","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="}},
                {"type":"document","title":"notes.txt","source":{"type":"text","media_type":"text/plain","data":"native text"}}
            ]}]
        }),
        DownstreamProtocol::Gemini => json!({
            "contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"image/jpeg","data":"ZmFrZQ=="}},
                {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0=","displayName":"inline.pdf"}},
                {"inlineData":{"mimeType":"text/markdown","data":"IyBub3Rlcw==","displayName":"notes.md"}},
                {"fileData":{"mimeType":"application/pdf","fileUri":"https://files.example.com/remote.pdf","displayName":"remote.pdf"}}
            ]}]
        }),
    }
}

fn anthropic_multimodal_response() -> Value {
    json!({
        "id":"msg_multimodal",
        "type":"message",
        "role":"assistant",
        "content":[{"type":"text","text":"media received"}],
        "model":UPSTREAM_MODEL,
        "stop_reason":"end_turn",
        "stop_sequence":null,
        "usage":{"input_tokens":11,"output_tokens":7}
    })
}

fn assert_anthropic_multimodal_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for multimodal input");
    run_case(test_name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, anthropic_multimodal_response()).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let request = anthropic_multimodal_downstream_request(protocol, &router.requested_model());

        let response = router.send(&fixture, false, &request).await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let _body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("multimodal response should read");

        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1, "{test_name}: exactly one upstream call");
        assert_eq!(captured[0].path, "/v1/messages");
        assert_eq!(
            captured[0]
                .headers
                .get(&X_REQUEST_ID)
                .and_then(|value| value.to_str().ok()),
            Some(request_id.as_str())
        );
        let target: Value =
            serde_json::from_slice(&captured[0].body).expect("multimodal Anthropic target body");
        assert_eq!(target["model"], UPSTREAM_MODEL, "{test_name}");
        assert_eq!(
            target["max_tokens"],
            if protocol == DownstreamProtocol::Anthropic {
                json!(64)
            } else {
                json!(4096)
            },
            "{test_name}"
        );
        let blocks = target["messages"]
            .as_array()
            .expect("Anthropic messages")
            .iter()
            .flat_map(|message| message["content"].as_array().into_iter().flatten())
            .collect::<Vec<_>>();
        assert!(
            blocks.iter().any(|block| block["type"] == "image"),
            "{test_name}"
        );
        assert!(
            blocks.iter().any(|block| block["type"] == "document"),
            "{test_name}"
        );
        assert!(blocks.iter().all(|block| {
            block["type"] != "image"
                || matches!(block["source"]["type"].as_str(), Some("url" | "base64"))
        }));
        assert!(blocks.iter().all(|block| {
            block["type"] != "document"
                || matches!(
                    block["source"]["type"].as_str(),
                    Some("url" | "base64" | "text")
                )
        }));
        let serialized = target.to_string();
        assert!(!serialized.contains("image_url:"), "{test_name}");
        assert!(!serialized.contains("file_url:"), "{test_name}");
        assert!(!serialized.contains("file_data:"), "{test_name}");
        assert!(!serialized.contains("detail"), "{test_name}");

        match protocol {
            DownstreamProtocol::Openai => {
                assert!(blocks.iter().any(|block| {
                    block["type"] == "image" && block["source"]["media_type"] == "image/gif"
                }));
                assert!(blocks.iter().any(|block| {
                    block["type"] == "document"
                        && block["title"] == "notes.md"
                        && block["source"]["type"] == "text"
                        && block["source"]["media_type"] == "text/plain"
                        && block["source"]["data"] == "# notes"
                }));
            }
            DownstreamProtocol::Responses => {
                assert!(blocks.iter().any(|block| {
                    block["type"] == "document"
                        && block["title"] == "remote.pdf"
                        && block["source"]
                            == json!({"type":"url","url":"https://files.example.com/remote.pdf"})
                }));
                assert!(blocks.iter().any(|block| {
                    block["type"] == "document"
                        && block["title"] == "data.json"
                        && block["source"]["data"] == "{\"ok\":true}"
                }));
            }
            DownstreamProtocol::Anthropic => {
                assert!(blocks.iter().any(|block| {
                    block["type"] == "document"
                        && block["source"]["type"] == "text"
                        && block["source"]["data"] == "native text"
                }));
            }
            DownstreamProtocol::Gemini => {
                assert!(blocks.iter().any(|block| {
                    block["type"] == "document"
                        && block["title"] == "notes.md"
                        && block["source"]["data"] == "# notes"
                }));
                assert!(blocks.iter().any(|block| {
                    block["type"] == "document"
                        && block["title"] == "remote.pdf"
                        && block["source"]["type"] == "url"
                }));
            }
        }

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_multimodal_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_multimodal_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_multimodal_cell_test!(
    openai_to_anthropic_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai
);
anthropic_multimodal_cell_test!(
    responses_to_anthropic_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses
);
anthropic_multimodal_cell_test!(
    anthropic_to_anthropic_multimodal_cell_is_full,
    DownstreamProtocol::Anthropic
);
anthropic_multimodal_cell_test!(
    gemini_to_anthropic_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini
);

fn anthropic_portable_tool_stream_events() -> Vec<GoldenEvent> {
    vec![
        GoldenEvent {
            event: Some("message_start".to_string()),
            data: json!({
                "type":"message_start",
                "message":{
                    "id":"msg_portable_tool_stream","type":"message","role":"assistant",
                    "content":[],"model":UPSTREAM_MODEL,"stop_reason":null,"stop_sequence":null,
                    "usage":{"input_tokens":11,"output_tokens":0}
                }
            }),
        },
        GoldenEvent {
            event: Some("content_block_start".to_string()),
            data: json!({
                "type":"content_block_start","index":0,
                "content_block":{"type":"tool_use","id":"up-stream-weather","name":"weather","input":{}}
            }),
        },
        GoldenEvent {
            event: Some("content_block_delta".to_string()),
            data: json!({
                "type":"content_block_delta","index":0,
                "delta":{"type":"input_json_delta","partial_json":"{\"city\":\"Berlin\"}"}
            }),
        },
        GoldenEvent {
            event: Some("content_block_stop".to_string()),
            data: json!({"type":"content_block_stop","index":0}),
        },
        GoldenEvent {
            event: Some("message_delta".to_string()),
            data: json!({
                "type":"message_delta",
                "delta":{"stop_reason":"tool_use","stop_sequence":null},
                "usage":{"output_tokens":7}
            }),
        },
        GoldenEvent {
            event: Some("message_stop".to_string()),
            data: json!({"type":"message_stop"}),
        },
    ]
}

fn assert_anthropic_portable_tools_stream_cell(
    test_name: &'static str,
    protocol: DownstreamProtocol,
) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for portable tool stream");
    run_case(test_name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: anthropic_portable_tool_stream_events(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let mut request = portable_tools_downstream_request(protocol, &router.requested_model());
        if protocol != DownstreamProtocol::Gemini {
            request["stream"] = Value::Bool(true);
        }

        let response = router.send(&fixture, true, &request).await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        let request_id = assert_downstream_request_identity(&response);
        let body = timeout(
            WAIT_TIMEOUT,
            axum::body::to_bytes(response.into_body(), usize::MAX),
        )
        .await
        .expect("portable tool stream should terminate")
        .expect("portable tool stream should read");
        let stream_body = String::from_utf8_lossy(&body);
        assert!(stream_body.contains("weather"), "{test_name}: tool name");
        assert!(
            stream_body.matches("up-stream-weather").count() >= 1,
            "{test_name}: tool stream keeps the source correlation ID"
        );

        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1, "{test_name}: exactly one upstream call");
        assert_eq!(captured[0].path, "/v1/messages");
        assert_eq!(
            captured[0]
                .headers
                .get(&X_REQUEST_ID)
                .and_then(|value| value.to_str().ok()),
            Some(request_id.as_str())
        );
        let target: Value =
            serde_json::from_slice(&captured[0].body).expect("portable tool stream target body");
        assert_eq!(target["model"], UPSTREAM_MODEL);
        assert_eq!(target["stream"], true);
        assert_eq!(target["tools"].as_array().map(Vec::len), Some(2));

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_portable_tools_stream_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_portable_tools_stream_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_portable_tools_stream_cell_test!(
    openai_to_anthropic_portable_tools_stream_is_verified,
    DownstreamProtocol::Openai
);
anthropic_portable_tools_stream_cell_test!(
    responses_to_anthropic_portable_tools_stream_is_verified,
    DownstreamProtocol::Responses
);
anthropic_portable_tools_stream_cell_test!(
    anthropic_to_anthropic_portable_tools_stream_is_verified,
    DownstreamProtocol::Anthropic
);
anthropic_portable_tools_stream_cell_test!(
    gemini_to_anthropic_portable_tools_stream_is_verified,
    DownstreamProtocol::Gemini
);

fn reasoning_downstream_request(
    protocol: DownstreamProtocol,
    requested_model: &str,
    is_stream: bool,
) -> Value {
    match protocol {
        DownstreamProtocol::Openai => json!({
            "model":requested_model,"messages":[{"role":"user","content":"reason"}],
            "reasoning_effort":"minimal","stream":is_stream
        }),
        DownstreamProtocol::Responses => json!({
            "model":requested_model,"input":"reason",
            "reasoning":{"effort":"high","summary":"detailed"},"stream":is_stream
        }),
        DownstreamProtocol::Anthropic => json!({
            "model":requested_model,"max_tokens":2048,
            "messages":[{"role":"user","content":"reason"}],
            "thinking":{"type":"enabled","budget_tokens":1024},
            "output_config":{"effort":"max"},"stream":is_stream
        }),
        DownstreamProtocol::Gemini => json!({
            "contents":[{"role":"user","parts":[{"text":"reason"}]}],
            "generationConfig":{"thinkingConfig":{
                "thinkingLevel":"medium","includeThoughts":true
            }}
        }),
    }
}

fn anthropic_reasoning_response() -> Value {
    json!({
        "id":"msg_reasoning","type":"message","role":"assistant",
        "content":[
            {"type":"thinking","thinking":"private direct reasoning","signature":"direct-signature-secret"},
            {"type":"text","text":"public answer"}
        ],
        "model":UPSTREAM_MODEL,"stop_reason":"end_turn","stop_sequence":null,
        "usage":{"input_tokens":11,"output_tokens":7}
    })
}
