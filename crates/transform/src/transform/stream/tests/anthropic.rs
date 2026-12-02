use super::*;

#[test]
fn sensitive_content_matrix_native_anthropic_blocks_project_once_with_stable_responses_identity() {
    let events = vec![
        anthropic_message_start(),
        anthropic_event(
            "content_block_start",
            json!({"index":0,"content_block":{"type":"text","text":""}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index":0,"delta":{"type":"text_delta","text":"first-"}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index":0,"delta":{"type":"text_delta","text":"second"}}),
        ),
        anthropic_event("content_block_stop", json!({"index":0})),
        anthropic_event(
            "content_block_start",
            json!({"index":1,"content_block":{"type":"tool_use","id":"tool-native","name":"lookup","input":{}}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index":1,"delta":{"type":"input_json_delta","partial_json":"{\"value\":\"tool-target\"}"}}),
        ),
        anthropic_event("content_block_stop", json!({"index":1})),
        anthropic_event(
            "content_block_start",
            json!({"index":2,"content_block":{"type":"text","text":""}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index":2,"delta":{"type":"text_delta","text":"third"}}),
        ),
        anthropic_event("content_block_stop", json!({"index":2})),
        anthropic_event(
            "message_delta",
            json!({"delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":2}}),
        ),
        anthropic_event("message_stop", json!({})),
    ];
    let context = crate::test_transform_context();
    let mut transformer = StreamTransformer::new(
        &context,
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Responses,
    );
    let mut frames = Vec::new();
    for event in events {
        frames.extend(
            transformer
                .transform_event(event)
                .unwrap()
                .value
                .events
                .into_iter()
                .map(|frame| serde_json::from_str::<Value>(&frame.data).unwrap()),
        );
    }
    assert_eq!(
        transformer.source_termination(),
        Some(SourceStreamTermination::Succeeded)
    );
    let deltas = frames
        .iter()
        .filter(|frame| frame["type"] == "response.output_text.delta")
        .collect::<Vec<_>>();
    assert_eq!(
        deltas
            .iter()
            .map(|frame| frame["delta"].as_str().unwrap())
            .collect::<String>(),
        "first-secondthird"
    );
    let item_id = deltas[0]["item_id"].as_str().unwrap();
    assert!(deltas.iter().all(|frame| frame["item_id"] == item_id));
    assert_eq!(
        deltas
            .iter()
            .map(|frame| frame["content_index"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![0, 0, 1]
    );
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame["type"] == "response.output_item.added"
                && frame["item"]["type"] == "message")
            .count(),
        1
    );
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame["type"] == "response.output_item.done"
                && frame["item"]["type"] == "message")
            .count(),
        1
    );
    let completed = frames
        .iter()
        .find(|frame| frame["type"] == "response.completed")
        .unwrap();
    let output = completed["response"]["output"].as_array().unwrap();
    assert_eq!(output.len(), 2);
    assert_eq!(output[0]["id"], item_id);
    assert_eq!(output[0]["content"][0]["text"], "first-second");
    assert_eq!(output[0]["content"][1]["text"], "third");
    assert_eq!(output[1]["call_id"], "tool-native");
    assert_eq!(
        serde_json::from_str::<Value>(output[1]["arguments"].as_str().unwrap()).unwrap(),
        json!({"value":"tool-target"})
    );
}

#[test]
fn test_anthropic_stream_event_bridge_matches_legacy_text_delta_output() {
    let raw_event = anthropic::AnthropicEvent::ContentBlockDelta {
        index: 0,
        delta: anthropic::AnthropicContentDelta::TextDelta {
            text: "Hello".to_string(),
        },
    };
    let legacy_chunk: UnifiedChunkResponse = raw_event.into();
    let legacy_openai =
        serde_json::to_value(openai::OpenAiChunkResponse::from(legacy_chunk)).unwrap();

    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Openai,
    );
    transformer
        .transform_event(sse(json!({
            "type": "message_start",
            "message": {
                "id": "msg_bridge",
                "type": "message",
                "role": "assistant",
                "content": [],
                "model": "claude-test"
            }
        })
        .to_string()))
        .unwrap();
    transformer
        .transform_event(sse(json!({
            "type": "content_block_start",
            "index": 0,
            "content_block": {"type": "text", "text": ""}
        })
        .to_string()))
        .unwrap();
    let transformed = transformer
        .transform_event(sse(json!({
            "type": "content_block_delta",
            "index": 0,
            "delta": {"type": "text_delta", "text": "Hello"}
        })
        .to_string()))
        .unwrap()
        .value;

    assert_eq!(transformed.len(), 1);
    let bridged_openai: Value = serde_json::from_str(&transformed[0].data).unwrap();
    assert_eq!(bridged_openai["choices"], legacy_openai["choices"]);
}

#[test]
fn anthropic_core_state_machine_accepts_text_thinking_tool_ping_and_one_terminal() {
    let events = vec![
        anthropic_message_start(),
        anthropic_event("ping", json!({})),
        anthropic_event(
            "content_block_start",
            json!({"index": 0, "content_block": {"type": "text", "text": ""}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "text_delta", "text": "hello"}}),
        ),
        anthropic_event("content_block_stop", json!({"index": 0})),
        anthropic_event(
            "content_block_start",
            json!({
                "index": 1,
                "content_block": {"type": "thinking", "thinking": "", "signature": null}
            }),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 1, "delta": {"type": "thinking_delta", "thinking": "consider"}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 1, "delta": {"type": "signature_delta", "signature": "sig_1"}}),
        ),
        anthropic_event("content_block_stop", json!({"index": 1})),
        anthropic_event(
            "content_block_start",
            json!({
                "index": 2,
                "content_block": {"type": "tool_use", "id": "toolu_1", "name": "lookup", "input": {}}
            }),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"city\":"}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 2, "delta": {"type": "input_json_delta", "partial_json": "\"Paris\"}"}}),
        ),
        anthropic_event("content_block_stop", json!({"index": 2})),
        anthropic_event(
            "message_delta",
            json!({
                "delta": {"stop_reason": "tool_use", "stop_sequence": null},
                "usage": {"output_tokens": 7}
            }),
        ),
        anthropic_event("message_stop", json!({})),
    ];

    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    );
    for event in events {
        let expected = event.clone();
        let output = transformer
            .transform_event(event)
            .expect("legal Anthropic sequence");
        assert_eq!(output.value.events, vec![expected]);
    }

    assert_eq!(
        transformer.source_termination(),
        Some(SourceStreamTermination::Succeeded)
    );
    transformer
        .validate_source_termination()
        .expect("message_stop completes the source stream");
}

#[test]
fn anthropic_thinking_stream_preserves_signature_only_same_wire() {
    const THINKING: &str = "private-stream-reasoning-marker";
    const SIGNATURE: &str = "private-stream-signature-marker";
    let events = vec![
        anthropic_message_start(),
        anthropic_event(
            "content_block_start",
            json!({
                "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": null}
            }),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "thinking_delta", "thinking": THINKING}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "signature_delta", "signature": SIGNATURE}}),
        ),
        anthropic_event("content_block_stop", json!({"index": 0})),
        anthropic_event(
            "message_delta",
            json!({
                "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                "usage": {"output_tokens": 7}
            }),
        ),
        anthropic_event("message_stop", json!({})),
    ];

    let mut same_wire = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    );
    let mut same_wire_output = String::new();
    for event in events.clone() {
        for output in same_wire
            .transform_event(event)
            .expect("same-wire thinking stream")
            .value
            .events
        {
            same_wire_output.push_str(&output.data);
        }
    }
    assert!(same_wire_output.contains(THINKING));
    assert!(same_wire_output.contains(SIGNATURE));
    same_wire
        .validate_source_termination()
        .expect("same-wire thinking stream terminal");

    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let mut transformer = StreamTransformer::new(
            &crate::test_transform_context(),
            UpstreamProtocol::Anthropic,
            downstream,
        );
        let mut output_body = String::new();
        let mut saw_signature_loss = false;
        for event in events.clone() {
            let output = transformer
                .transform_event(event)
                .expect("portable thinking stream must transform");
            output
                .summary
                .facts
                .iter()
                .filter(|fact| {
                    fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                        && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                        && fact.action == TransformAction::Drop
                        && fact.reason_code == TransformReasonCode::UnsupportedReasoning
                })
                .for_each(|fact| {
                    assert!(fact.safe_summary.is_none());
                    saw_signature_loss = true;
                });
            for event in output.value.events {
                output_body.push_str(&event.data);
            }
        }
        assert!(!output_body.contains(SIGNATURE), "{downstream:?}");
        assert!(output_body.contains(THINKING), "{downstream:?}");
        assert!(saw_signature_loss, "{downstream:?}");
        transformer
            .validate_source_termination()
            .expect("portable thinking stream terminal");
    }
}

#[test]
fn anthropic_redacted_and_unknown_thinking_stream_blocks_are_raw_only_same_wire() {
    const PRIVATE_MARKER: &str = "opaque-stream-reasoning-marker";
    for block in [
        json!({"type":"redacted_thinking","data":PRIVATE_MARKER}),
        json!({"type":"future_reasoning","opaque":PRIVATE_MARKER}),
    ] {
        let event = anthropic_event(
            "content_block_start",
            json!({"index":0,"content_block":block}),
        );
        let mut same_wire = StreamTransformer::new(
            &crate::test_transform_context(),
            UpstreamProtocol::Anthropic,
            DownstreamProtocol::Anthropic,
        );
        same_wire
            .transform_event(anthropic_message_start())
            .expect("same-wire opaque thinking start");
        let output = same_wire
            .transform_event(event.clone())
            .expect("same-wire opaque thinking block remains raw");
        assert_eq!(output.value.events, vec![event.clone()]);
        assert_eq!(
            output.value.disposition,
            StreamFrameDisposition::ObservationDegraded
        );
        assert!(output.value.events[0].data.contains(PRIVATE_MARKER));

        for downstream in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Gemini,
        ] {
            let mut transformer = StreamTransformer::new(
                &crate::test_transform_context(),
                UpstreamProtocol::Anthropic,
                downstream,
            );
            transformer
                .transform_event(anthropic_message_start())
                .expect("cross-wire message start");
            let failure = transformer
                .transform_event(event.clone())
                .expect_err("opaque thinking block must fail closed cross-wire");
            assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnknownSemanticUnit
            );
            assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
        }
    }
}

#[test]
fn anthropic_core_state_machine_rejects_illegal_order_index_and_block_completion() {
    let text_start = || {
        anthropic_event(
            "content_block_start",
            json!({"index": 0, "content_block": {"type": "text", "text": ""}}),
        )
    };
    let message_delta = || {
        anthropic_event(
            "message_delta",
            json!({
                "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                "usage": {"output_tokens": 1}
            }),
        )
    };

    let fixtures = vec![
        vec![text_start()],
        vec![anthropic_message_start(), anthropic_message_start()],
        vec![
            anthropic_message_start(),
            anthropic_event(
                "content_block_start",
                json!({"index": 1, "content_block": {"type": "text", "text": ""}}),
            ),
        ],
        vec![anthropic_message_start(), text_start(), message_delta()],
        vec![
            anthropic_message_start(),
            anthropic_event("message_stop", json!({})),
        ],
        vec![anthropic_event("ping", json!({}))],
        vec![anthropic_message_start(), message_delta(), message_delta()],
        vec![
            anthropic_message_start(),
            message_delta(),
            anthropic_event("message_stop", json!({})),
            anthropic_event("message_stop", json!({})),
        ],
        vec![
            anthropic_message_start(),
            message_delta(),
            anthropic_event("message_stop", json!({})),
            anthropic_event("ping", json!({})),
        ],
    ];

    for fixture in fixtures {
        assert_anthropic_lifecycle_failure(fixture);
    }
}

#[test]
fn anthropic_core_state_machine_validates_tool_json_and_thinking_signature() {
    assert_anthropic_lifecycle_failure(vec![
        anthropic_message_start(),
        anthropic_event(
            "content_block_start",
            json!({
                "index": 0,
                "content_block": {"type": "tool_use", "id": "toolu_bad", "name": "lookup", "input": {}}
            }),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "input_json_delta", "partial_json": "{"}}),
        ),
        anthropic_event("content_block_stop", json!({"index": 0})),
    ]);

    assert_anthropic_lifecycle_failure(vec![
        anthropic_message_start(),
        anthropic_event(
            "content_block_start",
            json!({
                "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": null}
            }),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "thinking_delta", "thinking": "draft"}}),
        ),
        anthropic_event("content_block_stop", json!({"index": 0})),
    ]);

    assert_anthropic_lifecycle_failure(vec![
        anthropic_message_start(),
        anthropic_event(
            "content_block_start",
            json!({
                "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": null}
            }),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "signature_delta", "signature": "sig_1"}}),
        ),
        anthropic_event(
            "content_block_delta",
            json!({"index": 0, "delta": {"type": "signature_delta", "signature": "sig_2"}}),
        ),
    ]);
}

#[test]
fn anthropic_sse_event_name_must_match_json_type_on_same_and_cross_wire() {
    let mismatched = SseEvent {
        event: Some("content_block_stop".to_string()),
        data: json!({"type": "message_stop"}).to_string(),
        ..Default::default()
    };
    for downstream in [
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let failure = StreamTransformer::new(
            &crate::test_transform_context(),
            UpstreamProtocol::Anthropic,
            downstream,
        )
        .transform_event(mismatched.clone())
        .expect_err("mismatched Anthropic SSE name and payload type must fail");
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::StreamEventTypeMismatch
        );
        assert!(
            failure
                .summary
                .facts
                .iter()
                .all(|fact| fact.safe_summary.is_some())
        );
    }
}

#[test]
fn anthropic_unknown_and_bad_json_are_raw_only_on_same_wire() {
    let unknown = anthropic_event("vendor_future_event", json!({"opaque": "preserve"}));
    let bad_json = SseEvent {
        event: Some("message_start".to_string()),
        data: "{not-json}".to_string(),
        ..Default::default()
    };

    for event in [unknown.clone(), bad_json.clone()] {
        let output = StreamTransformer::new(
            &crate::test_transform_context(),
            UpstreamProtocol::Anthropic,
            DownstreamProtocol::Anthropic,
        )
        .transform_event(event.clone())
        .expect("same-wire future or undecodable frame must retain raw compatibility");
        assert_eq!(output.value.events, vec![event]);
        assert_eq!(
            output.value.disposition,
            StreamFrameDisposition::ObservationDegraded
        );
    }

    let unknown_failure = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Openai,
    )
    .transform_event(unknown)
    .expect_err("cross-wire unknown Anthropic event must fail");
    assert_eq!(
        unknown_failure.reason_code,
        TransformReasonCode::UnknownSemanticUnit
    );

    let bad_json_failure = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Openai,
    )
    .transform_event(bad_json)
    .expect_err("cross-wire undecodable Anthropic event must fail");
    assert_eq!(
        bad_json_failure.reason_code,
        TransformReasonCode::SourceDecodeFailed
    );
}

#[test]
fn anthropic_error_is_a_unique_failed_terminal_and_eof_is_not_success() {
    let mut partial = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    );
    partial
        .transform_event(anthropic_message_start())
        .expect("message start");
    let eof_failure = partial
        .validate_source_termination()
        .expect_err("Anthropic EOF without message_stop must fail");
    assert_eq!(
        eof_failure.reason_code,
        TransformReasonCode::IllegalUpstreamTerminal
    );

    let mut errored = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    );
    errored
        .transform_event(anthropic_message_start())
        .expect("message start");
    let error = anthropic_event(
        "error",
        json!({"error": {"type": "overloaded_error", "message": "safe fixture"}}),
    );
    assert_eq!(
        errored
            .transform_event(error.clone())
            .expect("same-wire error must be emitted unchanged")
            .value
            .events,
        vec![error]
    );
    assert_eq!(
        errored.source_termination(),
        Some(SourceStreamTermination::Failed)
    );
    let post_error = errored
        .transform_event(anthropic_event("ping", json!({})))
        .expect_err("events after an Anthropic error terminal must fail");
    assert_eq!(
        post_error.reason_code,
        TransformReasonCode::InvalidProtocolShape
    );
}

#[test]
fn anthropic_strict_stream_usage_merges_start_and_cumulative_delta_fields() {
    let mut reducer = WireUsageStreamReducer::new(UpstreamProtocol::Anthropic);
    for event in [
        json!({"type":"message_start","message":{"usage":{
            "input_tokens":11,
            "cache_creation_input_tokens":2,
            "cache_read_input_tokens":3,
            "output_tokens":0
        }}}),
        json!({"type":"message_delta","usage":{"output_tokens":4}}),
        json!({"type":"message_delta","usage":{"output_tokens":7}}),
        json!({"type":"message_stop"}),
    ] {
        reducer.observe_event(&sse(event.to_string()));
    }

    let observed = reducer
        .take_observation(true)
        .unwrap()
        .expect("Anthropic field reducer observation");
    assert_eq!(
        observed.meters().get(WireMeter::TokenUncachedInput),
        WireValue::known(11, WireEvidenceSource::ProviderReported).unwrap(),
    );
    assert_eq!(
        observed.meters().get(WireMeter::TokenCacheWrite),
        WireValue::known(2, WireEvidenceSource::ProviderReported).unwrap(),
    );
    assert_eq!(
        observed.meters().get(WireMeter::TokenCacheRead),
        WireValue::known(3, WireEvidenceSource::ProviderReported).unwrap(),
    );
    assert_eq!(
        observed.meters().get(WireMeter::TokenOutput),
        WireValue::known(7, WireEvidenceSource::ProviderReported).unwrap(),
    );
}

#[test]
fn test_anthropic_unsupported_thinking_fixture_yields_typed_failure() {
    let fixture = load_sse_fixture(include_str!(
        "../../testdata/anthropic_unsupported_thinking_stream.json"
    ));

    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Responses,
    );
    let failure = transformer
        .transform_event(fixture[0].clone())
        .expect_err("unsupported thinking must fail explicitly");

    assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(failure.phase, TransformPhase::StreamDecode);
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::InvalidProtocolShape
    );
    assert_eq!(failure.summary.total_fact_count, 1);
    assert_eq!(
        failure.summary.facts[0].outcome,
        TransformOutcomeKind::FatalError
    );
    assert_eq!(
        failure.summary.facts[0]
            .safe_summary
            .as_ref()
            .expect("safe summary")
            .sha256
            .len(),
        64
    );
}
