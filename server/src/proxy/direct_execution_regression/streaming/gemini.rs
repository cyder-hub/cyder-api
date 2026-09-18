use super::*;

#[test]
fn r3_19_four_downstreams_materialize_native_gemini_nonstream_and_stream_once() {
    for (name, fixture) in gemini_target_fixtures() {
        for is_stream in [false, true] {
            let fixture = fixture.clone();
            let case_name = format!(
                "r3-19-{name}-to-gemini-materializer-{}",
                if is_stream { "stream" } else { "nonstream" }
            );
            run_case(&case_name, move |context| async move {
                let upstream = if is_stream {
                    TestUpstream::spawn(ScriptedReply::Sse {
                        events: fixture.stream.upstream_events.clone(),
                    })
                    .await
                } else {
                    TestUpstream::spawn_json(
                        StatusCode::OK,
                        fixture.non_stream.upstream_response.clone(),
                    )
                    .await
                };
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
                            rules: vec![
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Query,
                                    target: "trace".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!("materializer-safe"))),
                                    description: Some(
                                        "Gemini materializer query capture".to_string(),
                                    ),
                                },
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Header,
                                    target: "x-r3-19-materializer".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!("enabled"))),
                                    description: Some(
                                        "Gemini materializer header capture".to_string(),
                                    ),
                                },
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Body,
                                    target: "/requestTag".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!("patched"))),
                                    description: Some(
                                        "Gemini materializer body capture".to_string(),
                                    ),
                                },
                            ],
                        },
                    )
                    .await
                    .expect("safe generation Patch should save");
                router
                    .app_state
                    .catalog()
                    .invalidate_models_catalog()
                    .await
                    .expect("Patch catalog should invalidate");
                router
                    .app_state
                    .secret_encryption()
                    .reset_decrypt_call_count();

                let downstream_body = if is_stream {
                    &fixture.stream.downstream_request
                } else {
                    &fixture.request.downstream
                };
                let response = router.send(&fixture, is_stream, downstream_body).await;

                assert_eq!(
                    response.status(),
                    StatusCode::OK,
                    "{name} stream={is_stream}"
                );
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("downstream response should complete");
                wait_for_artifact_success(&router.app_state, if is_stream { 2 } else { 4 }).await;
                let captured = upstream.requests().await;
                assert_eq!(captured.len(), 1, "{name} stream={is_stream}");
                let request = &captured[0];
                assert_eq!(request.method, Method::POST);
                assert_eq!(
                    request.path,
                    if is_stream {
                        format!("/v1beta/models/{UPSTREAM_MODEL}:streamGenerateContent")
                    } else {
                        format!("/v1beta/models/{UPSTREAM_MODEL}:generateContent")
                    }
                );
                let query = request
                    .query
                    .as_deref()
                    .map(|query| {
                        query
                            .split('&')
                            .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
                            .map(|(key, value)| (key.to_string(), value.to_string()))
                            .collect::<BTreeMap<_, _>>()
                    })
                    .unwrap_or_default();
                assert_eq!(
                    query.get("trace").map(String::as_str),
                    Some("materializer-safe")
                );
                assert_eq!(
                    query.get("alt").map(String::as_str),
                    is_stream.then_some("sse")
                );
                assert_eq!(query.len(), if is_stream { 2 } else { 1 });
                assert_eq!(
                    request
                        .headers
                        .get("x-goog-api-key")
                        .and_then(|value| value.to_str().ok()),
                    Some(PROVIDER_SECRET)
                );
                assert_eq!(
                    request
                        .headers
                        .get("x-r3-19-materializer")
                        .and_then(|value| value.to_str().ok()),
                    Some("enabled")
                );
                assert!(request.headers.contains_key(CONTENT_TYPE));
                assert!(request.headers.contains_key(&X_REQUEST_ID));
                let actual_body: Value = serde_json::from_slice(&request.body)
                    .expect("captured Gemini request should be JSON");
                let mut expected_body = render_value(
                    if is_stream {
                        &fixture.stream.upstream_request
                    } else {
                        &fixture.request.upstream
                    },
                    &router.requested_model(),
                );
                expected_body["requestTag"] = json!("patched");
                assert_eq!(actual_body, expected_body, "{name} stream={is_stream}");
                if fixture.protocol == DownstreamProtocol::Gemini {
                    assert_eq!(actual_body["futureRoot"], json!({"preserve":true}));
                    assert_eq!(actual_body["generationConfig"]["candidateCount"], 2);
                } else {
                    assert_eq!(actual_body["generationConfig"]["candidateCount"], 1);
                }

                let deadline = Instant::now() + WAIT_TIMEOUT;
                let log = loop {
                    if let Some(log) = router.request_records().await.into_iter().next() {
                        break log;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "{name} stream={is_stream}: RequestRecord should persist"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                };
                assert_request_record_common(&router, &fixture, &log);
                assert_eq!(log.provider_id, Some(router.provider_id));
                assert_eq!(
                    log.channel_type_for_test(),
                    Some(ChannelType::GeminiCompatible)
                );
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn r3_19_gemini_nonstream_and_stream_usage_normalize_to_same_usage_once() {
    let target = gemini_target_golden();
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini usage fixture");

    for is_stream in [false, true] {
        let fixture = fixture.clone();
        let non_stream_response = target.non_stream_response.clone();
        let stream_events = target.stream_events.clone();
        let case_name = format!(
            "r3-19-gemini-usage-{}",
            if is_stream { "stream" } else { "nonstream" }
        );
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = if is_stream {
                TestUpstream::spawn(ScriptedReply::Sse {
                    events: stream_events,
                })
                .await
            } else {
                TestUpstream::spawn_json(StatusCode::OK, non_stream_response).await
            };
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let request = if is_stream {
                &fixture.stream.downstream_request
            } else {
                &fixture.request.downstream
            };

            let response = router.send(&fixture, is_stream, request).await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Gemini usage response should complete");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_gemini_usage_fact(&router, &log, is_stream, &case_name).await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_same_wire_stream_usage_regression_is_raw_and_degrades_fact() {
    const PRIVATE_MARKER: &str = "private-gemini-regressed-usage";
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .expect("native Gemini stream usage fixture");
    run_case(
        "r3-19-gemini-stream-usage-regression",
        move |context| async move {
            let events = vec![
                GoldenEvent {
                    event: None,
                    data: json!({
                        "responseId":"gemini-regression",
                        "candidates":[{"index":0,"content":{"role":"model","parts":[
                            {"text":"ok"}
                        ]},"finishReason":"STOP"}],
                        "usageMetadata":{
                            "promptTokenCount":11,"candidatesTokenCount":7,
                            "thoughtsTokenCount":2,"toolUsePromptTokenCount":1,
                            "totalTokenCount":21
                        }
                    }),
                },
                GoldenEvent {
                    event: None,
                    data: json!({
                        "usageMetadata":{
                            "promptTokenCount":11,"candidatesTokenCount":6,
                            "thoughtsTokenCount":2,"toolUsePromptTokenCount":1,
                            "totalTokenCount":20,
                            "futureUsageField":PRIVATE_MARKER
                        }
                    }),
                },
            ];
            let upstream = TestUpstream::spawn(ScriptedReply::Sse { events }).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("same-wire regressed usage stream should complete");
            let body = String::from_utf8_lossy(&body);
            assert!(body.contains(PRIVATE_MARKER));
            assert!(!body.contains("[DONE]"));
            assert_eq!(upstream.requests().await.len(), 1);
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_gemini_usage_fact_values(
                &router,
                &log,
                [UsageValue::Unavailable; 3],
                [
                    UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
                    UsageValue::Unavailable,
                    UsageValue::Unavailable,
                ],
                UsageFinality::Final,
                "r3-19-gemini-stream-usage-regression",
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r3_19_gemini_stream_state_machine_completes_four_targets_once_after_chunk_split_eof() {
    let events = vec![
        GoldenEvent {
            event: None,
            data: json!({
                "responseId":"gemini-direct-state-machine",
                "candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"text":"hello "},{"text":"world"}
                ]}}]
            }),
        },
        GoldenEvent {
            event: None,
            data: json!({
                "responseId":"gemini-direct-state-machine",
                "candidates":[{"index":0,"finishReason":"STOP"}]
            }),
        },
        GoldenEvent {
            event: None,
            data: json!({
                "responseId":"gemini-direct-state-machine",
                "usageMetadata":{
                    "promptTokenCount":3,
                    "candidatesTokenCount":2,
                    "totalTokenCount":5
                }
            }),
        },
    ];

    for (name, fixture) in gemini_target_fixtures() {
        let case_name = format!("r3-19-gemini-stream-state-machine-{name}");
        let runtime_name = case_name.clone();
        let events = events.clone();
        run_case(&runtime_name, move |context| async move {
            let wire = events_to_sse_bytes(&events);
            let chunks = wire.chunks(7).map(<[u8]>::to_vec).collect::<Vec<_>>();
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks,
                hang_after_chunks: false,
                dropped: None,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("legal Gemini stream should complete after EOF");
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    assert_eq!(
                        downstream_events
                            .iter()
                            .filter(|event| event.data == json!("[DONE]"))
                            .count(),
                        1,
                        "{case_name}: exactly one OpenAI done marker"
                    );
                    assert_eq!(
                        downstream_events
                            .iter()
                            .filter(|event| {
                                event.data.pointer("/choices/0/finish_reason")
                                    == Some(&json!("stop"))
                            })
                            .count(),
                        1,
                        "{case_name}: exactly one OpenAI stop"
                    );
                }
                DownstreamProtocol::Responses => assert_eq!(
                    downstream_events
                        .iter()
                        .filter(|event| event.data["type"] == "response.completed")
                        .count(),
                    1,
                    "{case_name}: exactly one Responses terminal"
                ),
                DownstreamProtocol::Anthropic => assert_eq!(
                    downstream_events
                        .iter()
                        .filter(|event| event.event.as_deref() == Some("message_stop"))
                        .count(),
                    1,
                    "{case_name}: exactly one Anthropic terminal"
                ),
                DownstreamProtocol::Gemini => {
                    assert_eq!(downstream_events, events, "{case_name}: raw Gemini events");
                    assert!(
                        !String::from_utf8_lossy(&body).contains("[DONE]"),
                        "{case_name}: Gemini must not receive an OpenAI marker"
                    );
                }
            }
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.request_id, request_id, "{case_name}");
            assert!(log.error_code.is_none(), "{case_name}");
            assert_complete_stream_response_artifacts(&router.app_state, &request_id, &wire, &body)
                .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_stream_prompt_block_completes_four_targets_with_one_safety_terminal() {
    let prompt_block = GoldenEvent {
        event: None,
        data: json!({
            "responseId":"gemini-direct-prompt-block",
            "promptFeedback":{"blockReason":"SAFETY","safetyRatings":[]},
            "usageMetadata":{"promptTokenCount":3,"totalTokenCount":3}
        }),
    };

    for (name, fixture) in gemini_target_fixtures() {
        let case_name = format!("r3-19-gemini-stream-prompt-block-{name}");
        let runtime_name = case_name.clone();
        let prompt_block = prompt_block.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: vec![prompt_block.clone()],
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Gemini prompt block stream should complete at EOF");
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    assert_eq!(
                        downstream_events
                            .iter()
                            .filter(|event| {
                                event.data.pointer("/choices/0/finish_reason")
                                    == Some(&json!("content_filter"))
                            })
                            .count(),
                        1,
                        "{case_name}"
                    );
                    assert_eq!(
                        downstream_events
                            .iter()
                            .filter(|event| event.data == "[DONE]")
                            .count(),
                        1,
                        "{case_name}"
                    );
                }
                DownstreamProtocol::Responses => assert_eq!(
                    downstream_events
                        .iter()
                        .filter(|event| event.data["type"] == "response.incomplete")
                        .count(),
                    1,
                    "{case_name}"
                ),
                DownstreamProtocol::Anthropic => {
                    assert_eq!(
                        downstream_events
                            .iter()
                            .filter(|event| event.event.as_deref() == Some("message_stop"))
                            .count(),
                        1,
                        "{case_name}"
                    );
                    assert!(
                        downstream_events
                            .iter()
                            .any(|event| event.data["delta"]["stop_reason"] == "refusal"),
                        "{case_name}"
                    );
                }
                DownstreamProtocol::Gemini => {
                    assert_eq!(downstream_events, vec![prompt_block], "{case_name}");
                    assert!(!String::from_utf8_lossy(&body).contains("[DONE]"));
                }
            }
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert!(log.error_code.is_none(), "{case_name}");
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_cross_wire_illegal_stream_sequences_emit_one_fatal_without_success_terminal() {
    const PRIVATE_MARKER: &str = "private-gemini-illegal-stream-marker";
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini stream state fixture");
    let finish = GoldenEvent {
        event: None,
        data: json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
    };
    let content = GoldenEvent {
        event: None,
        data: json!({"candidates":[{"index":0,"content":{"role":"model","parts":[
            {"text":"partial"}
        ]}}]}),
    };
    let cases = vec![
        ("empty-stream", Vec::new()),
        ("missing-terminal-eof", vec![content.clone()]),
        ("duplicate-terminal", vec![finish.clone(), finish.clone()]),
        ("post-terminal-content", vec![finish.clone(), content]),
        (
            "multiple-candidates",
            vec![GoldenEvent {
                event: None,
                data: json!({"candidates":[{"index":0},{"index":1}]}),
            }],
        ),
        (
            "candidate-index-conflict",
            vec![GoldenEvent {
                event: None,
                data: json!({"candidates":[{"index":1,"finishReason":"STOP"}]}),
            }],
        ),
        (
            "unknown-finish",
            vec![GoldenEvent {
                event: None,
                data: json!({"candidates":[{"index":0,"finishReason":"FUTURE_STOP"}]}),
            }],
        ),
        (
            "unknown-part",
            vec![GoldenEvent {
                event: None,
                data: json!({"candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"futurePart":{"private":PRIVATE_MARKER}}
                ]}}]}),
            }],
        ),
        (
            "malformed-json",
            vec![GoldenEvent {
                event: None,
                data: json!("{not-json}"),
            }],
        ),
        (
            "openai-done-marker",
            vec![GoldenEvent {
                event: None,
                data: json!("[DONE]"),
            }],
        ),
    ];

    for (case, events) in cases {
        let fixture = fixture.clone();
        let case_name = format!("r3-19-gemini-illegal-stream-{case}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse { events }).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("guarded stream failure should close the body");
            assert_payload_free_transform_bytes(&body, PRIVATE_MARKER);
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            let terminal = downstream_events.last().expect("native fatal terminal");
            assert_native_fatal_stream_event(fixture.protocol, terminal, &request_id);
            assert_eq!(
                downstream_events
                    .iter()
                    .filter(|event| event.data["error"]["code"] == "upstream_response_error")
                    .count(),
                1,
                "{case_name}: exactly one failure terminal"
            );
            assert!(
                downstream_events.iter().all(|event| event.data != "[DONE]"
                    && event
                        .data
                        .pointer("/choices/0/finish_reason")
                        .is_none_or(Value::is_null)),
                "{case_name}: illegal sequence must not commit a success terminal"
            );
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER),
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(&case_name).await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_same_wire_unknown_stream_is_raw_then_fails_once() {
    const PRIVATE_MARKER: &str = "private-gemini-same-wire-stream-marker";
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .expect("native Gemini stream state fixture");
    run_case(
        "r3-19-gemini-same-wire-unknown-stream",
        move |context| async move {
            let events = vec![
                GoldenEvent {
                    event: None,
                    data: json!({"candidates":[{"index":0,"content":{"role":"model","parts":[
                        {"futurePart":{"private":PRIVATE_MARKER}}
                    ]}}]}),
                },
                GoldenEvent {
                    event: None,
                    data: json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
                },
            ];
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: events.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("same-wire degraded stream should close with one native error");
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            assert_eq!(&downstream_events[..2], events.as_slice());
            assert!(String::from_utf8_lossy(&body).contains(PRIVATE_MARKER));
            assert!(!String::from_utf8_lossy(&body).contains("[DONE]"));
            assert_eq!(downstream_events.len(), 3);
            assert_native_fatal_stream_event(
                fixture.protocol,
                downstream_events.last().expect("one fatal tail"),
                &request_id,
            );
            assert_eq!(upstream.requests().await.len(), 1);
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_stream_failure_retains_usage_fact(
                &router,
                &log,
                "r3-19-gemini-same-wire-unknown-stream",
            )
            .await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER)
            );
            router.wait_for_api_key_lease_release().await;
            router
                .assert_no_api_key_usage_charge("same-wire unknown Gemini stream")
                .await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r3_19_gemini_stream_application_failures_are_raw_same_wire_and_safe_cross_wire() {
    const PRIVATE_MARKER: &str = "private-gemini-stream-application-marker";
    for (name, fixture) in gemini_target_fixtures() {
        let case_name = format!("r3-19-gemini-stream-application-failure-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let failed = GoldenEvent {
                event: None,
                data: json!({
                    "responseId":"gemini-stream-application-failure",
                    "candidates":[{"index":0,"finishReason":"OTHER"}],
                    "private":PRIVATE_MARKER
                }),
            };
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: vec![failed.clone()],
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("application failure stream should close");
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            if fixture.protocol == DownstreamProtocol::Gemini {
                assert_eq!(
                    downstream_events,
                    vec![failed],
                    "{case_name}: raw same-wire"
                );
                assert!(String::from_utf8_lossy(&body).contains(PRIVATE_MARKER));
            } else {
                assert_eq!(downstream_events.len(), 1, "{case_name}");
                assert_native_fatal_stream_event(
                    fixture.protocol,
                    &downstream_events[0],
                    &request_id,
                );
                assert_payload_free_transform_bytes(&body, PRIVATE_MARKER);
            }
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            assert_stream_response_facts_with_registered_response_artifacts(
                &router.app_state,
                &request_id,
                200,
                ExpectedStreamArtifact::Complete,
                ExpectedStreamArtifact::Complete,
            )
            .await;
            assert_eq!(
                read_artifact_identity(
                    &router.app_state,
                    &request_id,
                    ArtifactKindV4::DownstreamResponse,
                )
                .await,
                body,
                "{case_name}: downstream Artifact must equal produced SSE bytes"
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER),
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(&case_name).await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_base_cells_body_and_stream_reader_errors_release_once() {
    for (name, fixture) in gemini_target_fixtures() {
        let non_stream_fixture = fixture.clone();
        let case_name = format!("r3-19-gemini-body-interruption-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::InterruptedBody {
                content_type: "application/json".to_string(),
                first_chunk: br#"{"responseId":"private-partial""#.to_vec(),
            })
            .await;
            let router = RouterFixture::new(context, &non_stream_fixture, &upstream.base_url).await;

            let response = router
                .send(
                    &non_stream_fixture,
                    false,
                    &non_stream_fixture.request.downstream,
                )
                .await;

            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Gemini body interruption envelope should read");
            let body: Value = serde_json::from_slice(&body)
                .expect("Gemini body interruption envelope should be JSON");
            assert_eq!(
                downstream_error_code(&body, non_stream_fixture.protocol),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert!(!body.to_string().contains("private-partial"), "{case_name}");
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &non_stream_fixture,
                &captured,
                &non_stream_fixture.request.upstream_path,
                None,
                &non_stream_fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.request_id, request_id, "{case_name}");
            assert_request_record_common(&router, &non_stream_fixture, &log);
            assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(&case_name).await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}: no retry");
            upstream.shutdown().await;
        });

        let case_name = format!("r3-19-gemini-stream-reader-interruption-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::InterruptedSse {
                first_event: fixture.cancellation.first_upstream_event.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let mut successful = Vec::new();
            let mut saw_body_error = false;
            loop {
                match timeout(WAIT_TIMEOUT, body.next())
                    .await
                    .expect("Gemini stream interruption deadline")
                {
                    Some(Ok(chunk)) => successful.extend_from_slice(&chunk),
                    Some(Err(_)) => {
                        saw_body_error = true;
                        break;
                    }
                    None => break,
                }
            }
            assert!(saw_body_error, "{case_name}: reader error reaches Body");
            let events = parse_downstream_events(fixture.protocol, &successful);
            assert_eq!(
                stream_text(fixture.protocol, &events),
                "baseline ",
                "{case_name}: already committed text remains visible"
            );
            assert!(
                events.iter().all(|event| {
                    event.data != "[DONE]"
                        && event.data["type"] != "response.completed"
                        && event.event.as_deref() != Some("message_stop")
                        && event
                            .data
                            .pointer("/choices/0/finish_reason")
                            .is_none_or(Value::is_null)
                        && event.data.pointer("/candidates/0/finishReason").is_none()
                }),
                "{case_name}: interrupted stream has no success terminal"
            );
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.cancellation.upstream_path,
                fixture.cancellation.upstream_query.as_deref(),
                &fixture.cancellation.upstream_request,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.request_id, request_id, "{case_name}");
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(&case_name).await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}: no retry");
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::BodyStarted,
            )
            .await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_and_vertex_profiles_execute_equivalent_generate_and_stream_contracts() {
    let (_, native_fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .expect("native Gemini profile-equivalence fixture");

    for (channel_type, profile_name, access_token) in [
        (ChannelType::Gemini, "gemini", PROVIDER_SECRET),
        (
            ChannelType::VertexAi,
            "vertex",
            "vertex-profile-equivalence-token",
        ),
    ] {
        for is_stream in [false, true] {
            let mut fixture = native_fixture.clone();
            fixture.channel_type = channel_type.clone();
            fixture.upstream_headers = match channel_type {
                ChannelType::Gemini => {
                    BTreeMap::from([("x-goog-api-key".to_string(), PROVIDER_SECRET.to_string())])
                }
                ChannelType::VertexAi => BTreeMap::from([(
                    "authorization".to_string(),
                    format!("Bearer {access_token}"),
                )]),
                _ => unreachable!(),
            };
            let case_name = format!(
                "r3-19-profile-equivalence-{profile_name}-{}",
                if is_stream { "stream" } else { "generate" }
            );
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let upstream = if is_stream {
                    TestUpstream::spawn(ScriptedReply::Sse {
                        events: fixture.stream.upstream_events.clone(),
                    })
                    .await
                } else {
                    TestUpstream::spawn_json(
                        StatusCode::OK,
                        fixture.non_stream.upstream_response.clone(),
                    )
                    .await
                };
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let (runtime_source_id, runtime_provider_key_id) =
                    if channel_type == ChannelType::VertexAi {
                        let source_id = router
                            .replace_channel_type(&upstream.base_url, ChannelType::VertexAi)
                            .await;
                        let provider_key_id =
                            router.prepare_cached_vertex_credential(access_token).await;
                        (source_id, provider_key_id)
                    } else {
                        (router.provider_id, router.provider_key_id)
                    };
                router
                    .app_state
                    .admin()
                    .request_patch
                    .create_variant(
                        runtime_source_id,
                        None,
                        RequestPatchVariantInput {
                            provider_id: runtime_source_id,
                            request_contract: router.request_contract,
                            model_id: None,
                            suffix: None,
                            enabled: true,
                            expose_in_models: false,
                            rules: vec![
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Query,
                                    target: "trace".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!("profile-equivalent"))),
                                    description: Some(
                                        "Gemini/Vertex profile-equivalence query".to_string(),
                                    ),
                                },
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Header,
                                    target: "x-r3-19-profile".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!("equivalent"))),
                                    description: Some(
                                        "Gemini/Vertex profile-equivalence header".to_string(),
                                    ),
                                },
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Body,
                                    target: "/profileEvidence".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!(true))),
                                    description: Some(
                                        "Gemini/Vertex profile-equivalence body".to_string(),
                                    ),
                                },
                            ],
                        },
                    )
                    .await
                    .expect("profile-equivalence Patch should save");
                router
                    .app_state
                    .catalog()
                    .invalidate_models_catalog()
                    .await
                    .expect("profile-equivalence Patch cache should invalidate");
                router
                    .app_state
                    .secret_encryption()
                    .reset_decrypt_call_count();
                let request = if is_stream {
                    &fixture.stream.downstream_request
                } else {
                    &fixture.request.downstream
                };

                let response = router.send(&fixture, is_stream, request).await;

                if response.status() != StatusCode::OK {
                    let status = response.status();
                    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .expect("profile-equivalence failure response should complete");
                    panic!(
                        "{case_name}: expected 200, got {status}; body={}",
                        String::from_utf8_lossy(&body)
                    );
                }
                assert_no_public_transform_diagnostics(&response);
                let request_id = assert_downstream_request_identity(&response);
                let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("profile-equivalence response should complete");
                if is_stream {
                    assert_eq!(
                        parse_downstream_events(fixture.protocol, &response_body),
                        fixture.stream.upstream_events,
                        "{case_name}: same Gemini SSE semantics"
                    );
                    assert!(!String::from_utf8_lossy(&response_body).contains("[DONE]"));
                } else {
                    assert_eq!(
                        serde_json::from_slice::<Value>(&response_body)
                            .expect("profile-equivalence non-stream JSON"),
                        fixture.non_stream.upstream_response,
                        "{case_name}: same Gemini response semantics"
                    );
                }

                let captured = upstream.requests().await;
                assert_eq!(captured.len(), 1, "{case_name}: exactly one call");
                let request = &captured[0];
                assert_eq!(request.method, Method::POST, "{case_name}");
                assert_eq!(
                    request.path,
                    match (channel_type.clone(), is_stream) {
                        (ChannelType::Gemini, false) => {
                            format!("/v1beta/models/{UPSTREAM_MODEL}:generateContent")
                        }
                        (ChannelType::Gemini, true) => {
                            format!("/v1beta/models/{UPSTREAM_MODEL}:streamGenerateContent")
                        }
                        (ChannelType::VertexAi, false) => format!(
                            "/v1/projects/project-fixture/locations/us-central1/publishers/google/models/{UPSTREAM_MODEL}:generateContent"
                        ),
                        (ChannelType::VertexAi, true) => format!(
                            "/v1/projects/project-fixture/locations/us-central1/publishers/google/models/{UPSTREAM_MODEL}:streamGenerateContent"
                        ),
                        _ => unreachable!(),
                    },
                    "{case_name}: collection URL is the only path difference"
                );
                let query = request
                    .query
                    .as_deref()
                    .unwrap_or_default()
                    .split('&')
                    .filter(|pair| !pair.is_empty())
                    .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
                    .collect::<BTreeMap<_, _>>();
                assert_eq!(query.get("trace"), Some(&"profile-equivalent"));
                assert_eq!(query.get("alt"), is_stream.then_some(&"sse"));
                assert_eq!(query.len(), if is_stream { 2 } else { 1 });
                assert_eq!(
                    request
                        .headers
                        .get("x-r3-19-profile")
                        .and_then(|value| value.to_str().ok()),
                    Some("equivalent"),
                    "{case_name}"
                );
                match channel_type {
                    ChannelType::Gemini => {
                        assert_eq!(
                            request
                                .headers
                                .get("x-goog-api-key")
                                .and_then(|value| value.to_str().ok()),
                            Some(PROVIDER_SECRET),
                            "{case_name}"
                        );
                        assert!(!request.headers.contains_key("authorization"));
                    }
                    ChannelType::VertexAi => {
                        assert_eq!(
                            request
                                .headers
                                .get("authorization")
                                .and_then(|value| value.to_str().ok()),
                            Some("Bearer vertex-profile-equivalence-token"),
                            "{case_name}"
                        );
                        assert!(!request.headers.contains_key("x-goog-api-key"));
                        assert!(vertex_token_is_cached_for_test(runtime_provider_key_id));
                    }
                    _ => unreachable!(),
                }
                assert_eq!(
                    ["authorization", "x-goog-api-key"]
                        .into_iter()
                        .map(|name| request.headers.get_all(name).iter().count())
                        .sum::<usize>(),
                    1,
                    "{case_name}: exactly one auth header"
                );
                assert_eq!(
                    request
                        .headers
                        .get(&X_REQUEST_ID)
                        .and_then(|value| value.to_str().ok()),
                    Some(request_id.as_str()),
                    "{case_name}"
                );
                let mut expected_body = render_value(
                    if is_stream {
                        &fixture.stream.upstream_request
                    } else {
                        &fixture.request.upstream
                    },
                    &router.requested_model(),
                );
                expected_body["profileEvidence"] = json!(true);
                assert_eq!(
                    serde_json::from_slice::<Value>(&request.body)
                        .expect("profile-equivalence upstream body JSON"),
                    expected_body,
                    "{case_name}: identical Gemini wire body"
                );
                assert_eq!(
                    router.app_state.secret_encryption().decrypt_call_count(),
                    1,
                    "{case_name}: one credential resolution"
                );
                let log = router.wait_for_record(RequestRecordStatus::Success).await;
                assert_eq!(log.request_id, request_id, "{case_name}");
                assert_request_record_common_with_runtime_ids(
                    &router,
                    &fixture,
                    &log,
                    runtime_provider_key_id,
                    runtime_source_id,
                    cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch,
                );
                assert_eq!(log.channel_type_for_test(), Some(channel_type));
                assert_gemini_usage_fact(&router, &log, is_stream, &case_name).await;
                assert!(log.error_code.is_none(), "{case_name}");
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn gemini_stream_preserves_openai_reasoning_as_native_thought_parts() {
    let mut upstream_events = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.stream.upstream_events)
        .expect("OpenAI stream fixture");
    upstream_events.insert(
        0,
        GoldenEvent {
            event: None,
            data: json!({
                "id": "chatcmpl-reasoning",
                "object": "chat.completion.chunk",
                "created": 1700000000,
                "model": "baseline-upstream-model",
                "choices": [{
                    "index": 0,
                    "delta": {
                        "role": "assistant",
                        "reasoning_content": "considering the answer"
                    },
                    "finish_reason": null
                }]
            }),
        },
    );
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .expect("Gemini fixture");

    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: upstream_events,
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let source_id = router
            .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
            .await;

        let response = router
            .send(&fixture, true, &fixture.stream.downstream_request)
            .await;

        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Gemini reasoning stream should complete");
        assert_eq!(
            status,
            StatusCode::OK,
            "Gemini reasoning stream body={}",
            String::from_utf8_lossy(&body)
        );
        let events = parse_downstream_events(DownstreamProtocol::Gemini, &body);
        assert!(events.iter().any(|event| {
            event.data.pointer("/candidates/0/content/parts/0/text")
                == Some(&json!("considering the answer"))
                && event.data.pointer("/candidates/0/content/parts/0/thought") == Some(&json!(true))
        }));
        assert!(events.iter().any(|event| {
            event.data.pointer("/candidates/0/content/parts/0/text") == Some(&json!("baseline "))
        }));
        router
            .wait_for_record_for_provider(source_id, RequestRecordStatus::Success)
            .await;
        upstream.shutdown().await;
    });
}
