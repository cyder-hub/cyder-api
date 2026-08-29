use super::*;

#[test]
fn test_openai_chunk_to_gemini_streamer_preserves_supported_events() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    );

    let transformed = transformer
        .transform_event(sse(
            "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}",
        ))
        .unwrap()
        .value;
    assert_eq!(transformed.len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&transformed[0].data).unwrap(),
        json!({
            "candidates": [{
                "index": 0,
                "content": {
                    "parts": [{"text": "Hello"}],
                    "role": "model"
                }
            }]
        })
    );

    let transformed_finish = transformer
        .transform_event(sse(
            "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}",
        ))
        .unwrap()
        .value;
    let finish_payload: Value = serde_json::from_str(&transformed_finish[0].data).unwrap();
    assert_eq!(finish_payload["candidates"][0]["finishReason"], "STOP");

    assert!(
        transformer
            .transform_event(sse("[DONE]"))
            .expect("done marker must be explicitly accounted")
            .value
            .is_empty()
    );

    let transformed_tool_start = transformer
        .transform_event(sse(
            "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_123\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"location\\\": \\\"Boston\\\"}\"}}]}}]}",
        ))
        .unwrap()
        .value;
    assert!(transformed_tool_start.is_empty());
    let transformed_tool = transformer
        .transform_event(sse(
            "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}"
        ))
        .unwrap()
        .value;
    assert_eq!(
        serde_json::from_str::<Value>(&transformed_tool[0].data).unwrap(),
        json!({
            "candidates": [{
                "index": 0,
                "content": {
                    "role": "model",
                    "parts": [{
                        "functionCall": {
                            "id": "call_123",
                            "name": "get_weather",
                            "args": {"location": "Boston"}
                        }
                    }]
                }
            }]
        })
    );

    assert!(
        transformer
            .transform_event(sse(
                "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\"}}]}"
            ))
            .expect("empty semantic frame must be explicitly accounted")
            .value
            .is_empty()
    );
}

#[test]
fn openai_strict_stream_usage_is_final_only_and_reads_original_wire() {
    let mut missing_reducer = WireUsageStreamReducer::new(UpstreamProtocol::Openai);
    missing_reducer.observe_event(&sse(json!({
        "id": "c",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "hello"}}]
    })
    .to_string()));

    assert!(missing_reducer.take_observation(false).unwrap().is_none());
    let missing = missing_reducer
        .take_observation(true)
        .unwrap()
        .expect("terminal missing Usage must be a controlled observation");
    assert!(
        missing
            .issues()
            .iter()
            .any(|issue| issue.reason == UsageIssueReason::ExpectedFieldMissing)
    );

    let mut reducer = WireUsageStreamReducer::new(UpstreamProtocol::Openai);
    reducer.observe_event(&sse(json!({
        "id": "c",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "total_tokens": 15,
            "prompt_tokens_details": {"cached_tokens": 3},
            "completion_tokens_details": {"reasoning_tokens": 2}
        }
    })
    .to_string()));

    let observed = reducer
        .take_observation(true)
        .unwrap()
        .expect("final OpenAI Usage snapshot");
    assert_eq!(
        observed.meters().get(UsageMeter::TokenUncachedInput),
        UsageValue::known(7, UsageEvidenceSource::DerivedExact).unwrap(),
    );
    assert_eq!(
        observed.meters().get(UsageMeter::TokenCacheRead),
        UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
    );
    assert_eq!(
        observed.details().get(UsageDetail::ReasoningOutputTokens),
        UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
    );
}

#[test]
fn test_openai_compatible_deepseek_tool_stream_to_responses_emits_arguments_done() {
    let fixture = load_sse_fixture(include_str!(
        "../../testdata/openai_compatible_deepseek_tool_stream.json"
    ));

    let transformed = replay_fixture_through_transformer(
        UpstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        &fixture,
    );

    let arguments_done = transformed.iter().find_map(|event| {
        let value: Value = serde_json::from_str(&event.data).expect("valid responses event");
        (value["type"] == json!("response.function_call_arguments.done")).then_some(value)
    });

    let arguments_done = arguments_done.expect("expected arguments.done event");

    assert_eq!(arguments_done["item_id"], json!("call_compat_1"));
    assert_eq!(arguments_done["output_index"], json!(0));
    assert_eq!(arguments_done["call_id"], json!("call_compat_1"));
    assert_eq!(arguments_done["arguments"], json!("{\"city\":\"Boston\"}"));
}
