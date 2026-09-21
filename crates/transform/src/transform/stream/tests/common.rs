use super::*;

#[test]
fn meaningful_output_observation_is_shared_by_four_source_protocols_and_targets() {
    let openai_text = "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}";
    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut transformer = StreamTransformer::new(
            &crate::test_transform_context(),
            UpstreamProtocol::Openai,
            downstream,
        );
        let output = transformer
            .transform_event_with_observation(sse(openai_text))
            .expect("same-wire observation must succeed");
        assert!(output.value.meaningful_output_observed);
    }

    for (upstream, source_frame) in [
        (UpstreamProtocol::Openai, openai_text),
        (
            UpstreamProtocol::Responses,
            "{\"type\":\"response.content_block.delta\",\"index\":0,\"text\":\"hello\",\"sequence_number\":1}",
        ),
        (
            UpstreamProtocol::Anthropic,
            "{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}",
        ),
        (
            UpstreamProtocol::Gemini,
            "{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"hello\"}]},\"index\":0}]}",
        ),
    ] {
        let mut transformer = StreamTransformer::new(
            &crate::test_transform_context(),
            upstream,
            DownstreamProtocol::Openai,
        );
        if upstream == UpstreamProtocol::Anthropic {
            transformer
                .transform_event(sse("{\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-test\"}}"))
                .expect("Anthropic message lifecycle must start");
            transformer
                .transform_event(sse("{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}"))
                .expect("Anthropic text block lifecycle must start");
        }
        let output = transformer
            .transform_event_with_observation(sse(source_frame))
            .expect("cross-wire observation must succeed");
        assert!(
            output.value.meaningful_output_observed,
            "source protocol {upstream:?} must classify text at the typed source layer"
        );
    }
}

#[test]
fn meaningful_output_observation_ignores_passthrough_lifecycle_and_decode_failure() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    );
    let role_only = transformer
        .transform_event_with_observation(sse(
            "{\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"}}]}",
        ))
        .expect("same-wire role observation must succeed");
    assert!(!role_only.value.meaningful_output_observed);

    let invalid = transformer
        .transform_event_with_observation(sse("{not-json}"))
        .expect("same-wire observation failure must preserve the event");
    assert!(!invalid.value.meaningful_output_observed);
    assert_eq!(invalid.value.events[0].data, "{not-json}");
    assert_eq!(
        invalid.value.disposition,
        StreamFrameDisposition::ObservationDegraded
    );
    assert_eq!(
        invalid.summary.facts[0].outcome,
        TransformOutcomeKind::ObservationDegraded
    );
}

#[test]
fn materialized_stream_output_image_count_tracks_images_and_text_only_zero() {
    let mut gemini = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Gemini,
    );
    gemini
        .transform_event_with_observation(sse(json!({
            "responseId": "gemini-images",
            "candidates": [{
                "index": 0,
                "content": {"role": "model", "parts": [
                    {"inlineData": {"mimeType": "image/png", "data": "YQ=="}},
                    {"inlineData": {"mimeType": "image/jpeg", "data": "Yg=="}}
                ]}
            }]
        })
        .to_string()))
        .expect("valid Gemini image chunk must materialize");
    assert_eq!(gemini.materialized_output_image_count().unwrap(), Some(2));

    let mut openai = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    );
    openai
        .transform_event_with_observation(sse(
            r#"{"id":"text","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"text only"}}]}"#,
        ))
        .expect("valid OpenAI text chunk must materialize");
    assert_eq!(openai.materialized_output_image_count().unwrap(), Some(0));

    let mut responses = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Responses,
        DownstreamProtocol::Responses,
    );
    responses
        .transform_event_with_observation(responses_event(
            "response.created",
            Some(1),
            json!({
                "response": responses_response_value(
                    "in_progress",
                    json!([]),
                    Value::Null,
                    None,
                )
            }),
        ))
        .expect("valid Responses stream must establish its source identity");
    responses
        .transform_event_with_observation(responses_event(
            "response.completed",
            Some(2),
            json!({
                "response": responses_response_value(
                    "completed",
                    json!([{
                        "type": "image_generation_call",
                        "id": "ig_1",
                        "status": "completed",
                        "result": "aW1hZ2U="
                    }]),
                    Value::Null,
                    None,
                )
            }),
        ))
        .expect("valid Responses terminal image must materialize");
    assert_eq!(
        responses.materialized_output_image_count().unwrap(),
        Some(1)
    );
}

#[test]
fn same_wire_openai_done_is_a_clean_lifecycle_marker() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    );

    let output = transformer
        .transform_event(sse("[DONE]"))
        .expect("same-wire OpenAI completion marker must pass through");

    assert_eq!(output.value.events, vec![sse("[DONE]")]);
    assert_eq!(
        output.value.disposition,
        StreamFrameDisposition::LifecycleSent
    );
    assert!(
        !output
            .summary
            .outcome_counts
            .contains_key(&TransformOutcomeKind::ObservationDegraded)
    );
    assert!(output.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::Lifecycle
            && fact.reason_code == TransformReasonCode::LosslessConversion
    }));
}

#[test]
fn test_stream_session_records_usage_finish_and_bounded_windows() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );

    for index in 0..40 {
        transformer.transform_event(sse(format!(
            "{{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{}\"}}}}]}}",
            index
        ))).expect("bounded window fixture must transform");
    }

    assert_eq!(
        transformer.session.original_events_len(),
        STREAM_DIAGNOSTIC_WINDOW
    );
    assert_eq!(
        transformer.session.transformed_events_len(),
        STREAM_DIAGNOSTIC_WINDOW
    );
    assert!(
        transformer
            .session
            .original_events_front()
            .unwrap()
            .data
            .contains("\"8\"")
    );

    let mut usage_transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Openai,
    );
    let start = usage_transformer
        .transform_event(sse(json!({
            "type": "message_start",
            "message": {
                "id": "msg_usage",
                "type": "message",
                "role": "assistant",
                "content": [],
                "model": "claude-test",
                "usage": {
                    "input_tokens": 11,
                    "output_tokens": 0,
                    "cache_read_input_tokens": 3,
                    "cache_creation_input_tokens": 2
                }
            }
        })
        .to_string()))
        .expect("Anthropic usage lifecycle must start with a message")
        .value;
    assert_eq!(start.len(), 1);
    assert!(
        serde_json::from_str::<Value>(&start[0].data)
            .expect("OpenAI start chunk")
            .get("usage")
            .is_none()
    );
    let transformed = usage_transformer
        .transform_event(sse(json!({
            "type": "message_delta",
            "delta": {
                "stop_reason": "end_turn",
                "stop_sequence": null,
                "usage": {
                    "output_tokens": 7
                }
            }
        })
        .to_string()))
        .unwrap()
        .value;

    assert_eq!(transformed.len(), 2);
    let usage_frames = transformed
        .iter()
        .filter_map(|event| {
            let value = serde_json::from_str::<Value>(&event.data).ok()?;
            value.get("usage").cloned()
        })
        .collect::<Vec<_>>();
    assert_eq!(usage_frames.len(), 1);
    assert_eq!(usage_frames[0]["prompt_tokens"], 16);
    assert_eq!(usage_frames[0]["completion_tokens"], 7);
    assert_eq!(usage_frames[0]["total_tokens"], 23);
    assert_eq!(
        usage_transformer.session.finish_reason_cache(),
        Some("stop")
    );
    let observed = take_usage(&mut usage_transformer, false);
    for (meter, expected) in [
        (WireMeter::TokenUncachedInput, 11),
        (WireMeter::TokenCacheWrite, 2),
        (WireMeter::TokenCacheRead, 3),
        (WireMeter::TokenOutput, 7),
    ] {
        assert_eq!(
            observed.meters().get(meter),
            WireValue::known(expected, WireEvidenceSource::ProviderReported).unwrap(),
            "{meter}",
        );
    }
}

#[test]
fn test_stream_transformer_deserialize_failure_is_typed_and_payload_free() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );

    let failure = transformer
        .transform_event(sse("{not-json}"))
        .expect_err("cross-wire source decode must fail");

    assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(failure.phase, TransformPhase::StreamDecode);
    assert_eq!(failure.summary.total_fact_count, 1);
    let fact = &failure.summary.facts[0];
    assert_eq!(fact.phase, TransformPhase::StreamDecode);
    assert_eq!(fact.outcome, TransformOutcomeKind::FatalError);
    assert_eq!(fact.action, TransformAction::Terminate);
    assert_eq!(fact.reason_code, TransformReasonCode::SourceDecodeFailed);
    assert_eq!(fact.safe_summary.as_ref().unwrap().sha256.len(), 64);
    assert_ne!(fact.safe_summary.as_ref().unwrap().sha256, "{not-json}");
}

#[test]
fn stream_batch_accounts_every_input_without_defaulting_failures() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );
    let output = transformer
        .transform_events(vec![
            sse(""),
            sse("{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}"),
            sse("[DONE]"),
        ])
        .expect("valid batch must transform");

    assert_eq!(output.value.input_event_count, 3);
    assert_eq!(output.value.accounted_input_count, 3);
    assert_eq!(
        output.value.accounted_input_count,
        output.value.disposition_counts.values().sum::<usize>()
    );
    assert_eq!(
        output.value.disposition_counts[&StreamFrameDisposition::EmptyFrame],
        1
    );
    assert_eq!(
        output.value.disposition_counts[&StreamFrameDisposition::Sent],
        1
    );
    assert_eq!(
        output.value.disposition_counts[&StreamFrameDisposition::LifecycleNoOutput],
        1
    );
    assert!(!output.value.events.is_empty());
}

#[test]
fn fatal_stream_failure_rolls_back_session_and_refuses_follow_up_frames() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );
    let first = transformer
        .transform_event(sse("{not-json}"))
        .expect_err("invalid source frame must fail");

    assert!(transformer.session.original_events_is_empty());
    assert!(transformer.observe_usage_fact(false).unwrap().is_none());
    assert!(transformer.session.finish_reason_cache().is_none());

    let second = transformer
        .transform_event(sse(
            "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"must-not-send\"}}]}",
        ))
        .expect_err("terminal transformer must reject follow-up frames");
    assert_eq!(second.origin, first.origin);
    assert_eq!(second.reason_code, first.reason_code);
    assert!(transformer.session.original_events_is_empty());
    assert!(transformer.observe_usage_fact(false).unwrap().is_none());
}

#[test]
fn semantic_stream_failure_rolls_back_partially_inferred_tool_state() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );
    let failure = transformer
        .transform_event(sse(
            r#"{"id":"c","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"city\":"}}]},"finish_reason":"tool_calls"}]}"#,
        ))
        .expect_err("malformed terminal tool arguments must reject");

    assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolCallDelta);
    assert!(transformer.session.original_events_is_empty());
    assert!(transformer.session.openai_source_tool_calls().is_empty());
}

#[test]
fn tool_argument_delta_accumulation_is_bounded() {
    let oversized_arguments = "x".repeat(super::session::MAX_STREAM_TOOL_ARGUMENT_BYTES + 1);
    let raw = json!({
        "id": "c",
        "object": "chat.completion.chunk",
        "created": 1,
        "model": "m",
        "choices": [{
            "index": 0,
            "delta": {"tool_calls": [{
                "index": 0,
                "id": "call_1",
                "type": "function",
                "function": {"name": "lookup", "arguments": oversized_arguments}
            }]}
        }]
    });
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );
    let failure = transformer
        .transform_event(sse(raw.to_string()))
        .expect_err("oversized cumulative tool arguments must reject");

    assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolCallDelta);
    assert!(transformer.session.openai_source_tool_calls().is_empty());
}

#[test]
fn same_wire_observation_failure_rolls_back_inference_but_preserves_frame() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    );
    let raw = r#"{"id":"c","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"city\":"}}]},"finish_reason":"tool_calls"}]}"#;
    let output = transformer
        .transform_event(sse(raw))
        .expect("same-wire observation failure must pass the original frame through");

    assert_eq!(output.value.events[0].data, raw);
    assert_eq!(
        output.value.disposition,
        StreamFrameDisposition::ObservationDegraded
    );
    assert!(transformer.session.openai_source_tool_calls().is_empty());
    assert_eq!(transformer.session.original_events().len(), 1);
}

#[test]
fn disposition_classification_separates_controlled_loss_from_no_output() {
    let mut collector = crate::transform::TransformDiagnosticCollector::default();
    collector.record(crate::transform::TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::StreamEncode,
        semantic_unit: TransformSemanticUnit::ImageDelta,
        outcome: TransformOutcomeKind::ControlledLossMinor,
        action: TransformAction::Drop,
        reason_code: TransformReasonCode::UnsupportedImageDelta,
        safe_summary: None,
    });
    assert_eq!(
        super::transformer::classify_stream_disposition(
            false,
            false,
            &[],
            &collector.into_summary(),
        ),
        StreamFrameDisposition::ControlledLoss
    );
}

#[test]
fn test_update_session_from_item_lifecycle_events_tracks_item_and_part_indices() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Responses,
        DownstreamProtocol::Openai,
    );
    transformer.update_session_from_stream_events(&[
        UnifiedStreamEvent::ItemAdded {
            item_index: Some(3),
            item_id: Some("msg_1".to_string()),
            item: UnifiedItem::Message(UnifiedMessageItem {
                role: UnifiedRole::Assistant,
                content: Vec::new(),
                annotations: Vec::new(),
            }),
        },
        UnifiedStreamEvent::ContentPartAdded {
            item_index: Some(3),
            item_id: Some("msg_1".to_string()),
            part_index: 2,
            part: None,
        },
        UnifiedStreamEvent::ReasoningSummaryPartAdded {
            item_index: Some(4),
            item_id: Some("rs_1".to_string()),
            part_index: 1,
            part: None,
        },
    ]);

    assert_eq!(transformer.session.current_item_index(), Some(4));
    assert_eq!(transformer.session.current_content_part_index(), Some(2));
    assert_eq!(transformer.session.current_reasoning_part_index(), Some(1));
    assert_eq!(
        transformer.session.tool_call_id("msg_1"),
        Some(&"msg_1".to_string())
    );
}

#[test]
fn r104_r107_chat_image_deltas_count_as_output_images() {
    let mut openai = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    );
    openai
        .transform_event_with_observation(sse(json!({
            "id": "chatcmpl-images",
            "object": "chat.completion.chunk",
            "created": 1,
            "model": "example-vendor/example-chat-model",
            "choices": [{
                "index": 0,
                "delta": {"images": [
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,YQ=="}}
                ]}
            }]
        })
        .to_string()))
        .expect("a native chat image delta must not fail the stream");
    assert_eq!(openai.materialized_output_image_count().unwrap(), Some(1));

    // A text-only chunk still reports an exact zero rather than unknown.
    let mut text_only = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    );
    text_only
        .transform_event_with_observation(sse(
            r#"{"id":"chatcmpl-text","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"hi"}}]}"#,
        ))
        .unwrap();
    assert_eq!(
        text_only.materialized_output_image_count().unwrap(),
        Some(0)
    );
}
