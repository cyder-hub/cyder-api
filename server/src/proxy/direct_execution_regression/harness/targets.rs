fn assert_reasoning_target(
    protocol: DownstreamProtocol,
    target: &Value,
    is_stream: bool,
    case_name: &str,
) {
    assert_eq!(target["model"], UPSTREAM_MODEL, "{case_name}");
    assert_eq!(target["stream"], is_stream, "{case_name}");
    match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(target["thinking"], json!({"type":"adaptive"}));
            assert_eq!(target["output_config"], json!({"effort":"low"}));
        }
        DownstreamProtocol::Responses => {
            assert_eq!(target["thinking"], json!({"type":"adaptive"}));
            assert_eq!(target["output_config"], json!({"effort":"high"}));
        }
        DownstreamProtocol::Anthropic => {
            assert_eq!(
                target["thinking"],
                json!({"type":"enabled","budget_tokens":1024})
            );
            assert_eq!(target["output_config"], json!({"effort":"max"}));
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(target["thinking"], json!({"type":"adaptive"}));
            assert_eq!(target["output_config"], json!({"effort":"medium"}));
        }
    }
}

fn assert_anthropic_reasoning_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for reasoning");
    run_case(test_name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, anthropic_reasoning_response()).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let request = reasoning_downstream_request(protocol, &router.requested_model(), false);

        let response = router.send(&fixture, false, &request).await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("reasoning response should read");
        let body: Value = serde_json::from_slice(&body).expect("reasoning response JSON");
        let encoded = body.to_string();
        assert!(encoded.contains("public answer"), "{test_name}");
        if protocol == DownstreamProtocol::Anthropic {
            assert!(encoded.contains("private direct reasoning"), "{test_name}");
            assert!(encoded.contains("direct-signature-secret"), "{test_name}");
        } else if protocol == DownstreamProtocol::Openai {
            assert_eq!(
                body.pointer("/choices/0/message/reasoning_content"),
                Some(&json!("private direct reasoning")),
                "{test_name}: reasoning uses the dedicated OpenAI field"
            );
            assert!(!encoded.contains("direct-signature-secret"), "{test_name}");
        } else {
            assert!(encoded.contains("private direct reasoning"), "{test_name}");
            assert!(!encoded.contains("direct-signature-secret"), "{test_name}");
        }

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
            serde_json::from_slice(&captured[0].body).expect("reasoning Anthropic target body");
        assert_reasoning_target(protocol, &target, false, test_name);

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(!format!("{log:?}").contains("direct-signature-secret"));
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_reasoning_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_reasoning_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_reasoning_cell_test!(
    openai_to_anthropic_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai
);
anthropic_reasoning_cell_test!(
    responses_to_anthropic_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses
);
anthropic_reasoning_cell_test!(
    anthropic_to_anthropic_reasoning_cell_is_full,
    DownstreamProtocol::Anthropic
);
anthropic_reasoning_cell_test!(
    gemini_to_anthropic_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini
);

fn anthropic_reasoning_stream_events() -> Vec<GoldenEvent> {
    vec![
        GoldenEvent {
            event: Some("message_start".to_string()),
            data: json!({
                "type":"message_start","message":{
                    "id":"msg_reasoning_stream","type":"message","role":"assistant",
                    "content":[],"model":UPSTREAM_MODEL,"stop_reason":null,"stop_sequence":null,
                    "usage":{"input_tokens":11,"output_tokens":0}
                }
            }),
        },
        GoldenEvent {
            event: Some("content_block_start".to_string()),
            data: json!({
                "type":"content_block_start","index":0,
                "content_block":{"type":"thinking","thinking":"","signature":null}
            }),
        },
        GoldenEvent {
            event: Some("content_block_delta".to_string()),
            data: json!({
                "type":"content_block_delta","index":0,
                "delta":{"type":"thinking_delta","thinking":"private direct stream reasoning"}
            }),
        },
        GoldenEvent {
            event: Some("content_block_delta".to_string()),
            data: json!({
                "type":"content_block_delta","index":0,
                "delta":{"type":"signature_delta","signature":"direct-stream-signature-secret"}
            }),
        },
        GoldenEvent {
            event: Some("content_block_stop".to_string()),
            data: json!({"type":"content_block_stop","index":0}),
        },
        GoldenEvent {
            event: Some("content_block_start".to_string()),
            data: json!({
                "type":"content_block_start","index":1,
                "content_block":{"type":"text","text":""}
            }),
        },
        GoldenEvent {
            event: Some("content_block_delta".to_string()),
            data: json!({
                "type":"content_block_delta","index":1,
                "delta":{"type":"text_delta","text":"public answer"}
            }),
        },
        GoldenEvent {
            event: Some("content_block_stop".to_string()),
            data: json!({"type":"content_block_stop","index":1}),
        },
        GoldenEvent {
            event: Some("message_delta".to_string()),
            data: json!({
                "type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},
                "usage":{"output_tokens":7}
            }),
        },
        GoldenEvent {
            event: Some("message_stop".to_string()),
            data: json!({"type":"message_stop"}),
        },
    ]
}

fn assert_anthropic_reasoning_stream_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for reasoning stream");
    run_case(test_name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: anthropic_reasoning_stream_events(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let request = reasoning_downstream_request(protocol, &router.requested_model(), true);

        let response = router.send(&fixture, true, &request).await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        let request_id = assert_downstream_request_identity(&response);
        let body = timeout(
            WAIT_TIMEOUT,
            axum::body::to_bytes(response.into_body(), usize::MAX),
        )
        .await
        .expect("reasoning stream should terminate")
        .expect("reasoning stream should read");
        let encoded = String::from_utf8_lossy(&body);
        assert!(encoded.contains("public answer"), "{test_name}");
        if protocol == DownstreamProtocol::Anthropic {
            assert!(
                encoded.contains("private direct stream reasoning"),
                "{test_name}"
            );
            assert!(
                encoded.contains("direct-stream-signature-secret"),
                "{test_name}"
            );
        } else if protocol == DownstreamProtocol::Openai {
            assert!(
                encoded.contains("private direct stream reasoning"),
                "{test_name}: reasoning uses the dedicated OpenAI delta field"
            );
            assert!(
                !encoded.contains("direct-stream-signature-secret"),
                "{test_name}"
            );
        } else {
            assert!(
                encoded.contains("private direct stream reasoning"),
                "{test_name}"
            );
            assert!(
                !encoded.contains("direct-stream-signature-secret"),
                "{test_name}"
            );
        }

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
        let target: Value = serde_json::from_slice(&captured[0].body)
            .expect("reasoning stream Anthropic target body");
        assert_reasoning_target(protocol, &target, true, test_name);

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(!format!("{log:?}").contains("direct-stream-signature-secret"));
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_reasoning_stream_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_reasoning_stream_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_reasoning_stream_cell_test!(
    openai_to_anthropic_reasoning_stream_is_verified,
    DownstreamProtocol::Openai
);
anthropic_reasoning_stream_cell_test!(
    responses_to_anthropic_reasoning_stream_is_verified,
    DownstreamProtocol::Responses
);
anthropic_reasoning_stream_cell_test!(
    anthropic_to_anthropic_reasoning_stream_is_verified,
    DownstreamProtocol::Anthropic
);
anthropic_reasoning_stream_cell_test!(
    gemini_to_anthropic_reasoning_stream_is_verified,
    DownstreamProtocol::Gemini
);

fn anthropic_structured_downstream_request(
    protocol: DownstreamProtocol,
    requested_model: &str,
) -> Value {
    let schema = json!({
        "type":"object",
        "properties":{"answer":{"type":"string","minLength":2,"x-opaque":{"keep":true}}},
        "required":["answer"],
        "additionalProperties":false
    });
    match protocol {
        DownstreamProtocol::Openai => json!({
            "model":requested_model,"messages":[{"role":"user","content":"answer as JSON"}],
            "max_tokens":128,"reasoning_effort":"low",
            "tools":[{"type":"function","function":{
                "name":"lookup","parameters":{"type":"object"},"strict":true
            }}],
            "response_format":{"type":"json_schema","json_schema":{
                "name":"answer_contract","description":"A stable answer",
                "schema":schema,"strict":true
            }}
        }),
        DownstreamProtocol::Responses => json!({
            "model":requested_model,"input":"answer as JSON","max_output_tokens":128,
            "reasoning":{"effort":"high"},
            "tools":[{"type":"function","name":"lookup",
                "parameters":{"type":"object"},"strict":true}],
            "text":{"format":{"type":"json_schema","name":"answer_contract",
                "description":"A stable answer","schema":schema,"strict":true}}
        }),
        DownstreamProtocol::Anthropic => json!({
            "model":requested_model,"max_tokens":128,
            "messages":[{"role":"user","content":"answer as JSON"}],
            "thinking":{"type":"adaptive"},
            "tools":[{"name":"lookup","input_schema":{"type":"object"},"strict":true}],
            "output_config":{"effort":"max","format":{
                "type":"json_schema","schema":schema
            }}
        }),
        DownstreamProtocol::Gemini => json!({
            "contents":[{"role":"user","parts":[{"text":"answer as JSON"}]}],
            "tools":[{"functionDeclarations":[{
                "name":"lookup","parameters":{"type":"object"}
            }]}],
            "generationConfig":{
                "maxOutputTokens":128,
                "thinkingConfig":{"thinkingLevel":"medium"},
                "responseMimeType":"application/json",
                "responseJsonSchema":{
                    "type":"object","propertyOrdering":["answer"],
                    "properties":{"answer":{"type":"string","minLength":2,
                        "propertyOrdering":[],"x-opaque":{"keep":true}}},
                    "required":["answer"],"additionalProperties":false
                }
            }
        }),
    }
}

fn assert_anthropic_structured_output_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for structured output");
    run_case(test_name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, anthropic_multimodal_response()).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let request = anthropic_structured_downstream_request(protocol, &router.requested_model());

        let transformed = cyder_transform::transform_request_data(
            router.app_state.transform_context(),
            request.clone(),
            protocol,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("structured direct cell must transform");
        let has_controlled_loss = transformed.summary.facts.iter().any(|fact| {
            matches!(
                fact.outcome,
                TransformOutcomeKind::ControlledLossMinor
                    | TransformOutcomeKind::ControlledLossMajor
            )
        });
        assert_eq!(
            has_controlled_loss,
            protocol != DownstreamProtocol::Anthropic,
            "{test_name}"
        );
        assert!(
            transformed
                .summary
                .facts
                .iter()
                .all(|fact| fact.safe_summary.is_none())
        );

        let response = router.send(&fixture, false, &request).await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("structured response should complete");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1, "{test_name}: exactly one upstream call");
        assert_eq!(captured[0].path, "/v1/messages");
        assert!(captured[0].headers.get("anthropic-beta").is_none());
        assert_eq!(
            captured[0]
                .headers
                .get(&X_REQUEST_ID)
                .and_then(|value| value.to_str().ok()),
            Some(request_id.as_str())
        );
        let target: Value =
            serde_json::from_slice(&captured[0].body).expect("structured Anthropic target body");
        assert_eq!(target["model"], UPSTREAM_MODEL, "{test_name}");
        if protocol == DownstreamProtocol::Anthropic {
            assert!(target.get("stream").is_none(), "{test_name}");
        } else {
            assert_eq!(target["stream"], false, "{test_name}");
        }
        assert_eq!(target["tools"][0]["name"], "lookup", "{test_name}");
        assert_eq!(target["thinking"]["type"], "adaptive", "{test_name}");
        let format = &target["output_config"]["format"];
        assert_eq!(format["type"], "json_schema", "{test_name}");
        assert_eq!(
            format["schema"]["properties"]["answer"]["minLength"], 2,
            "{test_name}"
        );
        assert_eq!(
            format["schema"]["properties"]["answer"]["x-opaque"]["keep"], true,
            "{test_name}"
        );
        assert!(!format["schema"].to_string().contains("propertyOrdering"));
        assert!(format.get("name").is_none());
        assert!(format.get("description").is_none());
        assert!(format.get("strict").is_none());

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_structured_output_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_structured_output_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_structured_output_cell_test!(
    openai_to_anthropic_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai
);
anthropic_structured_output_cell_test!(
    responses_to_anthropic_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses
);
anthropic_structured_output_cell_test!(
    anthropic_to_anthropic_structured_output_cell_is_full,
    DownstreamProtocol::Anthropic
);
anthropic_structured_output_cell_test!(
    gemini_to_anthropic_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini
);

fn assert_anthropic_non_stream_base_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for protocol");
    run_case(test_name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK, "{protocol:?}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Anthropic non-stream response should complete");
        let body: Value =
            serde_json::from_slice(&body).expect("downstream response should be JSON");
        assert!(body.to_string().contains("baseline pong"), "{protocol:?}");
        let (pointer, expected) = match protocol {
            DownstreamProtocol::Openai => ("/choices/0/finish_reason", "stop"),
            DownstreamProtocol::Responses => ("/status", "completed"),
            DownstreamProtocol::Anthropic => ("/stop_reason", "end_turn"),
            DownstreamProtocol::Gemini => ("/candidates/0/finishReason", "STOP"),
        };
        assert_eq!(
            body.pointer(pointer).and_then(Value::as_str),
            Some(expected),
            "{protocol:?}: terminal mapping"
        );
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &fixture,
            &captured,
            &fixture.request.upstream_path,
            None,
            &fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(log.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(log.upstream_http_status, Some(200));
        assert_anthropic_usage_fact(
            &router,
            &log,
            [Some(11), Some(2), Some(3), Some(7)],
            UsageFinality::Final,
            test_name,
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

fn assert_anthropic_stream_cache_usage_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Anthropic target fixture for protocol");
    run_case(test_name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, true, &fixture.stream.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK, "{protocol:?}");
        let request_id = assert_downstream_request_identity(&response);
        let body = timeout(
            WAIT_TIMEOUT,
            axum::body::to_bytes(response.into_body(), usize::MAX),
        )
        .await
        .expect("Anthropic stream usage response should terminate")
        .expect("Anthropic stream usage response should read");
        let events = parse_downstream_events(protocol, &body);
        assert_eq!(
            stream_text(protocol, &events),
            "baseline pong",
            "{protocol:?}"
        );
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &fixture,
            &captured,
            &fixture.stream.upstream_path,
            None,
            &fixture.stream.upstream_request,
            &router.requested_model(),
            &request_id,
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        assert_eq!(log.stream_mode, RequestStreamMode::Streaming);
        assert_anthropic_usage_fact(
            &router,
            &log,
            [Some(11), Some(2), Some(3), Some(7)],
            UsageFinality::Final,
            test_name,
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! anthropic_base_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_anthropic_non_stream_base_cell(stringify!($name), $protocol);
            assert_anthropic_stream_cache_usage_cell(stringify!($name), $protocol);
        }
    };
}

anthropic_base_cell_test!(
    openai_to_anthropic_base_cell_success_is_verified,
    DownstreamProtocol::Openai
);
anthropic_base_cell_test!(
    responses_to_anthropic_base_cell_success_is_verified,
    DownstreamProtocol::Responses
);
anthropic_base_cell_test!(
    anthropic_to_anthropic_base_cell_success_is_verified,
    DownstreamProtocol::Anthropic
);
anthropic_base_cell_test!(
    gemini_to_anthropic_base_cell_success_is_verified,
    DownstreamProtocol::Gemini
);

async fn assert_stream_failure_retains_usage_fact(
    router: &RouterFixture,
    log: &RequestRecordRow,
    case_name: &str,
) {
    assert_stream_failure_retains_usage_fact_with_rating(
        router,
        log,
        RatingStatus::NotBillable,
        case_name,
    )
    .await;
}

async fn assert_stream_failure_retains_usage_fact_with_rating(
    router: &RouterFixture,
    log: &RequestRecordRow,
    expected_rating_status: RatingStatus,
    case_name: &str,
) {
    let upstream_protocol = log
        .upstream_protocol
        .expect("a post-dispatch stream failure must retain its upstream wire");
    let profile = UsageProducerProfile::for_request(upstream_protocol, log.operation)
        .expect("a dispatched metered operation must have a Usage producer profile");
    let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &router.app_state.database(),
        log.internal_record_id(),
    )
    .await
    .expect("stream failure UsageFact should load")
    .expect("a post-dispatch stream failure must retain one UsageFact");
    fact.validate_for_profile(profile)
        .expect("stream failure UsageFact must retain its producer applicability");
    let expected_finality = match log.upstream_outcome {
        UpstreamOutcome::Succeeded | UpstreamOutcome::Failed => UsageFinality::Final,
        UpstreamOutcome::Indeterminate => UsageFinality::NonFinal,
        UpstreamOutcome::NotDispatched => {
            panic!("{case_name}: post-dispatch stream failure cannot be NOT_DISPATCHED")
        }
    };
    assert_eq!(fact.finality(), expected_finality, "{case_name}");
    assert_eq!(
        fact.meters().get(UsageMeter::RequestCount),
        UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
        "{case_name}: the exact dispatch count must survive failure",
    );
    assert_initial_cost_evidence(
        &router.app_state,
        log,
        expected_rating_status,
        ReportedCostProfile::None,
        ReportedCostState::Absent,
        case_name,
    )
    .await;
}

async fn assert_anthropic_usage_fact(
    router: &RouterFixture,
    log: &RequestRecordRow,
    expected_tokens: [Option<i64>; 4],
    expected_finality: UsageFinality,
    case_name: &str,
) {
    let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &router.app_state.database(),
        log.internal_record_id(),
    )
    .await
    .expect("Anthropic UsageFact should load")
    .expect("a dispatched Anthropic request must retain one UsageFact");
    assert_eq!(fact.finality(), expected_finality, "{case_name}");
    for (meter, expected) in [
        (UsageMeter::TokenUncachedInput, expected_tokens[0]),
        (UsageMeter::TokenCacheWrite, expected_tokens[1]),
        (UsageMeter::TokenCacheRead, expected_tokens[2]),
        (UsageMeter::TokenOutput, expected_tokens[3]),
    ] {
        let expected = expected.map_or(UsageValue::Unavailable, |quantity| {
            UsageValue::known(quantity, UsageEvidenceSource::ProviderReported).unwrap()
        });
        assert_eq!(fact.meters().get(meter), expected, "{case_name}: {meter}");
    }
    assert_eq!(
        fact.meters().get(UsageMeter::RequestCount),
        UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
        "{case_name}: request count",
    );
}

fn assert_responses_base_success_cell(test_name: &'static str, protocol: DownstreamProtocol) {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Responses target fixture for protocol");

    let non_stream_fixture = fixture.clone();
    let non_stream_name = format!("{test_name}-non-stream");
    run_case(&non_stream_name, move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            non_stream_fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = RouterFixture::new(context, &non_stream_fixture, &upstream.base_url).await;

        let response = router
            .send(
                &non_stream_fixture,
                false,
                &non_stream_fixture.request.downstream,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK, "{protocol:?}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("non-stream response should complete");
        assert!(
            String::from_utf8_lossy(&body).contains("baseline pong"),
            "{protocol:?}"
        );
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
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.request_id, request_id);
        assert_request_record_common(&router, &non_stream_fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(log.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });

    let stream_fixture = fixture;
    let stream_name = format!("{test_name}-stream");
    run_case(&stream_name, move |context| async move {
        let mut upstream_events = stream_fixture.stream.upstream_events.clone();
        let terminal_sequence = upstream_events
            .last()
            .and_then(|event| event.data["sequence_number"].as_u64())
            .expect("terminal sequence");
        upstream_events.last_mut().expect("terminal event").data["sequence_number"] =
            json!(terminal_sequence + 1);
        upstream_events.insert(
            upstream_events.len() - 1,
            GoldenEvent {
                event: Some("response.usage".to_string()),
                data: json!({
                    "type":"response.usage","sequence_number":terminal_sequence,
                    "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}
                }),
            },
        );
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks: vec![events_to_sse_bytes(&upstream_events)],
            hang_after_chunks: true,
            dropped: Some(Arc::clone(&dropped)),
        })
        .await;
        let router = RouterFixture::new(context, &stream_fixture, &upstream.base_url).await;

        let response = router
            .send(
                &stream_fixture,
                true,
                &stream_fixture.stream.downstream_request,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK, "{protocol:?}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = timeout(
            WAIT_TIMEOUT,
            axum::body::to_bytes(response.into_body(), usize::MAX),
        )
        .await
        .expect("completed terminal should close the downstream body")
        .expect("stream body should be readable");
        let events = parse_downstream_events(protocol, &body);
        assert_eq!(
            stream_text(protocol, &events),
            "baseline pong",
            "{protocol:?}"
        );
        let terminal_count = events
            .iter()
            .filter(|event| match protocol {
                DownstreamProtocol::Openai => event.data == json!("[DONE]"),
                DownstreamProtocol::Responses => event.data["type"] == "response.completed",
                DownstreamProtocol::Anthropic => event.event.as_deref() == Some("message_stop"),
                DownstreamProtocol::Gemini => event.data["candidates"][0]["finishReason"]
                    .as_str()
                    .is_some(),
            })
            .count();
        assert_eq!(terminal_count, 1, "{protocol:?}: exactly one terminal");
        dropped.wait().await;
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &stream_fixture,
            &captured,
            &stream_fixture.stream.upstream_path,
            None,
            &stream_fixture.stream.upstream_request,
            &router.requested_model(),
            &request_id,
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.request_id, request_id);
        assert_request_record_common(&router, &stream_fixture, &log);
        assert_request_record_timing_order(&log);
        assert_eq!(log.stream_mode, RequestStreamMode::Streaming);
        assert!(log.first_token_after_ms.is_some());
        assert_eq!(log.upstream_http_status, Some(200));
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

macro_rules! responses_base_success_cell_test {
    ($name:ident, $protocol:expr) => {
        #[test]
        fn $name() {
            assert_responses_base_success_cell(stringify!($name), $protocol);
        }
    };
}

responses_base_success_cell_test!(
    openai_to_responses_base_cell_success_is_verified,
    DownstreamProtocol::Openai
);
responses_base_success_cell_test!(
    responses_to_responses_base_cell_success_is_verified,
    DownstreamProtocol::Responses
);
responses_base_success_cell_test!(
    anthropic_to_responses_base_cell_success_is_verified,
    DownstreamProtocol::Anthropic
);
responses_base_success_cell_test!(
    gemini_to_responses_base_cell_success_is_verified,
    DownstreamProtocol::Gemini
);

fn assert_s3_manifest_projection_equivalent(local: &ArtifactInitialManifestV4, cell_name: &str) {
    assert_eq!(
        local.storage_backend(),
        Some(ArtifactStorageBackendV4::Local),
        "{cell_name}: production matrix fixture must start from Local"
    );
    let s3 = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        request_id: local.request_id().clone(),
        artifact_kind: local.artifact_kind(),
        content_type: local.content_type(),
        content_encoding: local.content_encoding(),
        original_size_bytes: local.original_size_bytes().unwrap(),
        stored_size_bytes: local.stored_size_bytes().unwrap(),
        content_sha256: local.content_sha256().unwrap().to_string(),
        object_sha256: local.object_sha256().unwrap().to_string(),
        storage_backend: ArtifactStorageBackendV4::S3,
        object_key: local.object_key().unwrap().clone(),
        captured_at: local.captured_at(),
    })
    .expect("Local COMPLETE evidence must project to the S3 backend contract");
    let normalize = |manifest: &ArtifactInitialManifestV4| {
        let mut value = serde_json::to_value(manifest).unwrap();
        value.as_object_mut().unwrap().remove("storage_backend");
        value
    };
    assert_eq!(
        normalize(local),
        normalize(&s3),
        "{cell_name}: backend must be the only Local/S3 manifest difference"
    );
    assert_eq!(s3.storage_backend(), Some(ArtifactStorageBackendV4::S3));
}

async fn assert_generation_usage_fact(
    router: &RouterFixture,
    record: &RequestRecordRow,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
    cell_name: &str,
) {
    let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &router.app_state.database(),
        record.internal_record_id(),
    )
    .await
    .expect("generation matrix UsageFact should load")
    .expect("a dispatched generation cell must retain one UsageFact");
    let profile =
        UsageProducerProfile::for_request(upstream_protocol, RequestOperation::Generation)
            .expect("all four generation wires have a fixed producer profile");
    fact.validate_for_profile(profile)
        .expect("generation UsageFact must retain its wire applicability contract");
    assert_eq!(
        fact.billability(),
        UsageBillability::Billable,
        "{cell_name}: generation must be billable"
    );
    assert_eq!(fact.finality(), UsageFinality::Final, "{cell_name}");
    let expected_completeness = match (upstream_protocol, is_stream) {
        (UpstreamProtocol::Openai, _) | (UpstreamProtocol::Gemini, true) => {
            cyder_domain::usage::UsageCompleteness::Partial
        }
        _ => cyder_domain::usage::UsageCompleteness::Complete,
    };
    assert_eq!(
        fact.completeness(),
        expected_completeness,
        "{cell_name}: materialized image evidence must participate in completeness",
    );
    assert_eq!(
        fact.meters().get(UsageMeter::RequestCount),
        UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
        "{cell_name}: request count",
    );
    assert_eq!(
        fact.meters().get(UsageMeter::ImageOutputCount),
        UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        "{cell_name}: text-only materialized response has no output images",
    );

    match upstream_protocol {
        UpstreamProtocol::Openai => {
            assert_eq!(
                fact.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::Unavailable,
                "{cell_name}: missing cache detail must not fabricate uncached input",
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenCacheRead),
                UsageValue::Unavailable,
                "{cell_name}: missing cache detail must stay unknown",
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                "{cell_name}",
            );
            assert_eq!(
                fact.details().get(UsageDetail::ReasoningOutputTokens),
                UsageValue::Unavailable,
                "{cell_name}: reasoning must not be inferred",
            );
        }
        UpstreamProtocol::Responses => {
            assert_eq!(
                fact.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::known(8, UsageEvidenceSource::DerivedExact).unwrap(),
                "{cell_name}",
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenCacheRead),
                UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
                "{cell_name}",
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                "{cell_name}",
            );
            assert_eq!(
                fact.details().get(UsageDetail::ReasoningOutputTokens),
                UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
                "{cell_name}",
            );
        }
        UpstreamProtocol::Anthropic => {
            assert_anthropic_usage_fact(
                router,
                record,
                [Some(11), Some(2), Some(3), Some(7)],
                UsageFinality::Final,
                cell_name,
            )
            .await;
        }
        UpstreamProtocol::Gemini => {
            assert_gemini_usage_fact(router, record, is_stream, cell_name).await;
        }
    }
}

fn assert_projected_number(value: &Value, pointer: &str, expected: Option<i64>, cell_name: &str) {
    assert_eq!(
        value.pointer(pointer).and_then(Value::as_i64),
        expected,
        "{cell_name}: projected {pointer}",
    );
}
