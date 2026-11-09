use super::*;
use crate::wire_usage::WireUsageProfile;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
fn identity() -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    }
}
fn transformer(target: DownstreamProtocol) -> StreamTransformer {
    StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity(),
        target,
        Some("public-model"),
    )
    .unwrap()
}
fn frame(delta: Value, finish: Value) -> SseEvent {
    sse(
        json!({"id":"gen-cline","choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
            .to_string(),
    )
}
fn usage() -> Value {
    json!({"prompt_tokens":38,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens":42,"completion_tokens_details":{"reasoning_tokens":32}})
}
fn terminal(finish: &str) -> SseEvent {
    let mut value: Value = serde_json::from_str(&frame(json!({}), json!(finish)).data).unwrap();
    value["usage"] = usage();
    sse(value.to_string())
}
fn known(observation: &crate::wire_usage::WireUsageObservation, meter: WireMeter) -> Option<i64> {
    match observation.meters().get(meter) {
        WireValue::Known { quantity, .. } => Some(quantity.get()),
        _ => None,
    }
}
const TARGETS: [DownstreamProtocol; 4] = [
    DownstreamProtocol::Openai,
    DownstreamProtocol::Responses,
    DownstreamProtocol::Anthropic,
    DownstreamProtocol::Gemini,
];
#[test]
fn clinepass_sparse_stream_keeps_native_frames_and_plain_reasoning_once_with_terminal_choice_usage()
{
    let frames = vec![
        frame(json!({"role":"assistant"}), Value::Null),
        frame(
            json!({"reasoning":"plan once","reasoning_details":[{"type":"reasoning.text","text":"plan once","format":"unknown","index":0}]}),
            Value::Null,
        ),
        frame(json!({"content":"hello once"}), Value::Null),
        terminal("stop"),
        sse("[DONE]"),
    ];
    for target in TARGETS {
        let mut stream = transformer(target);
        let mut delivered = Vec::new();
        for frame in frames.clone() {
            delivered.extend(
                stream
                    .transform_event(frame)
                    .unwrap_or_else(|error| panic!("{target:?}: {error:?}"))
                    .value
                    .events,
            );
        }
        stream.validate_source_termination().unwrap();
        assert_eq!(
            stream.source_termination(),
            Some(SourceStreamTermination::Succeeded)
        );
        if target == DownstreamProtocol::Openai {
            assert_eq!(delivered, frames);
        }
        let body = delivered
            .iter()
            .map(|frame| frame.data.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(body.contains("hello once"));
        // Native body includes both text and its native detail carrier; other
        // protocols receive one semantic reasoning trace.
        if target != DownstreamProtocol::Openai {
            let count = delivered
                .iter()
                .filter_map(|frame| serde_json::from_str::<Value>(&frame.data).ok())
                .map(|value| match target {
                    DownstreamProtocol::Responses => usize::from(
                        value["type"] == "response.reasoning_summary_text.delta"
                            && value["delta"] == "plan once",
                    ),
                    DownstreamProtocol::Anthropic => usize::from(
                        value.pointer("/delta/thinking").and_then(Value::as_str)
                            == Some("plan once"),
                    ),
                    DownstreamProtocol::Gemini => value
                        .pointer("/candidates/0/content/parts")
                        .and_then(Value::as_array)
                        .map_or(0, |parts| {
                            parts
                                .iter()
                                .filter(|part| {
                                    part["thought"] == true && part["text"] == "plan once"
                                })
                                .count()
                        }),
                    _ => 0,
                })
                .sum::<usize>();
            assert_eq!(count, 1, "{target:?}: {body}");
        }
        if target == DownstreamProtocol::Responses {
            let terminal = delivered
                .iter()
                .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                .find(|value| value["type"] == "response.completed")
                .unwrap();
            let output = terminal["response"]["output"].as_array().unwrap();
            assert_eq!(output.len(), 2);
            assert!(output.iter().any(
                |item| item["type"] == "reasoning" && item["summary"][0]["text"] == "plan once"
            ));
            assert!(output.iter().any(
                |item| item["type"] == "message" && item["content"][0]["text"] == "hello once"
            ));
            let added = delivered
                .iter()
                .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                .filter(|value| value["type"] == "response.output_item.added")
                .collect::<Vec<_>>();
            for (index, item) in output.iter().enumerate() {
                assert!(added.iter().any(
                    |added| added["output_index"] == index && added["item"]["id"] == item["id"]
                ));
            }
        }
        let observed = take_usage(&mut stream, true);
        assert_eq!(
            observed.profile(),
            WireUsageProfile::ClinepassChatConversation
        );
        assert_eq!(
            (
                known(&observed, WireMeter::TokenUncachedInput),
                known(&observed, WireMeter::TokenCacheRead),
                known(&observed, WireMeter::TokenOutput)
            ),
            (Some(38), Some(0), Some(42))
        );
        assert!(stream.observe_usage_fact(true).unwrap().is_none());
    }
}

#[test]
fn clinepass_stream_allows_unknown_extensions_but_rejects_malformed_known_fields() {
    let extended_terminal = sse(json!({
        "id": "gen-cline",
        "generationId": "gen-cline",
        "object": "chat.completion.chunk",
        "created": 1789898578_i64,
        "model": "public-model",
        "future_root_extension": {"enabled": true},
        "choices": [{
            "index": 0,
            "delta": {
                "provider_metadata": {
                    "deepseek": {"choiceIndex": 0, "messageRole": "assistant"},
                    "gateway": {"generationId": "gen-cline", "cost": "0.0000315"}
                },
                "future_delta_extension": ["opaque"]
            },
            "finish_reason": "stop",
            "logprobs": null,
            "future_choice_extension": 1
        }],
        "usage": {
            "prompt_tokens": 38,
            "completion_tokens": 43,
            "total_tokens": 81,
            "prompt_tokens_details": {"cached_tokens": 0, "video_tokens": 0},
            "completion_tokens_details": {"reasoning_tokens": 33, "image_tokens": 0},
            "gateway_cost": 0.0000315,
            "future_usage_extension": {"opaque": true}
        }
    })
    .to_string());

    for target in TARGETS {
        let mut stream = transformer(target);
        let delivered = stream
            .transform_event(extended_terminal.clone())
            .unwrap_or_else(|error| panic!("{target:?}: {error:?}"))
            .value
            .events;
        stream.transform_event(sse("[DONE]")).unwrap();
        stream.validate_source_termination().unwrap();

        if target == DownstreamProtocol::Openai {
            assert_eq!(delivered, vec![extended_terminal.clone()]);
        }

        let mut malformed = transformer(target);
        let mut malformed_terminal: Value = serde_json::from_str(&extended_terminal.data).unwrap();
        malformed_terminal["choices"][0]["delta"]["content"] =
            json!({"unexpected": "known content must remain a string"});
        let failure = malformed
            .transform_event(sse(malformed_terminal.to_string()))
            .unwrap_err();
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
        assert_eq!(failure.semantic_unit, TransformSemanticUnit::Text);
    }
}
#[test]
fn clinepass_stream_tools_keep_two_call_ids_and_business_argument_bytes_for_all_targets() {
    let frames = vec![
        frame(
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"call-a","type":"function","function":{"name":"lookup","arguments":"{\"conversation\":"}},{"index":1,"id":"call-b","type":"function","function":{"name":"lookup","arguments":"{\"signature\":"}}]}),
            Value::Null,
        ),
        frame(
            json!({"tool_calls":[{"index":0,"function":{"arguments":"\"business\"}"}},{"index":1,"function":{"arguments":"\"opaque-business\"}"}}]}),
            Value::Null,
        ),
        terminal("tool_calls"),
        sse("[DONE]"),
    ];
    for target in TARGETS {
        let mut stream = transformer(target);
        let mut delivered = Vec::new();
        for frame in frames.clone() {
            delivered.extend(
                stream
                    .transform_event(frame)
                    .unwrap_or_else(|error| panic!("{target:?}: {error:?}"))
                    .value
                    .events,
            );
        }
        stream.validate_source_termination().unwrap();
        let body = delivered
            .iter()
            .map(|frame| frame.data.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for needle in [
            "call-a",
            "call-b",
            "conversation",
            "signature",
            "opaque-business",
        ] {
            assert!(body.contains(needle), "{target:?}: {needle}");
        }
        if target == DownstreamProtocol::Responses {
            let terminal = delivered
                .iter()
                .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                .find(|value| value["type"] == "response.completed")
                .unwrap();
            let output = terminal["response"]["output"].as_array().unwrap();
            for (id, arguments) in [
                ("call-a", json!({"conversation":"business"})),
                ("call-b", json!({"signature":"opaque-business"})),
            ] {
                let call = output
                    .iter()
                    .find(|item| item["type"] == "function_call" && item["call_id"] == id)
                    .unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(call["arguments"].as_str().unwrap()).unwrap(),
                    arguments
                );
            }
            let added = delivered
                .iter()
                .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                .filter(|value| value["type"] == "response.output_item.added")
                .collect::<Vec<_>>();
            for (index, item) in output.iter().enumerate() {
                assert!(added.iter().any(
                    |added| added["output_index"] == index && added["item"]["id"] == item["id"]
                ));
            }
        }
        if target == DownstreamProtocol::Openai {
            assert_eq!(delivered, frames);
        }
        assert_eq!(
            known(&take_usage(&mut stream, true), WireMeter::TokenOutput),
            Some(42)
        );
    }
}
#[test]
fn clinepass_bare_done_eof_error_and_post_terminal_frames_cannot_become_success() {
    for target in TARGETS {
        let mut bare = transformer(target);
        assert!(bare.transform_event(sse("[DONE]")).is_err());
        assert_eq!(
            bare.source_termination(),
            Some(SourceStreamTermination::Failed)
        );
        let mut eof = transformer(target);
        eof.transform_event(frame(
            json!({"role":"assistant","content":"prefix"}),
            Value::Null,
        ))
        .unwrap();
        assert!(eof.validate_source_termination().is_err());
        assert_eq!(eof.source_termination(), None);
        for error in [
            sse(json!({"error":{"message":"PRIVATE_ERROR"},"usage":usage()}).to_string()),
            terminal("error"),
        ] {
            let mut stream = transformer(target);
            stream
                .transform_event(frame(json!({"role":"assistant"}), Value::Null))
                .unwrap();
            let failure = stream.transform_event(error).unwrap_err();
            assert!(!format!("{failure:?}").contains("PRIVATE_ERROR"));
            assert_eq!(
                stream.source_termination(),
                Some(SourceStreamTermination::Failed)
            );
            assert_eq!(
                known(&take_usage(&mut stream, true), WireMeter::TokenOutput),
                Some(42)
            );
            assert!(stream.transform_event(sse("[DONE]")).is_err());
        }
        let mut stream = transformer(target);
        stream
            .transform_event(frame(json!({"role":"assistant"}), Value::Null))
            .unwrap();
        stream.transform_event(terminal("stop")).unwrap();
        assert!(
            stream
                .transform_event(frame(json!({"content":"late"}), Value::Null))
                .is_err()
        );
        let mut stream = transformer(target);
        stream
            .transform_event(frame(json!({"role":"assistant"}), Value::Null))
            .unwrap();
        stream.transform_event(terminal("stop")).unwrap();
        stream.transform_event(sse("[DONE]")).unwrap();
        assert!(stream.transform_event(terminal("stop")).is_err());
    }
}
#[test]
fn clinepass_stream_opaque_details_are_native_and_refused_cross_wire_without_leaking() {
    let opaque = frame(
        json!({"reasoning_details":[{"type":"reasoning.encrypted","data":"PRIVATE_OPAQUE"}]}),
        Value::Null,
    );
    for target in TARGETS {
        let mut stream = transformer(target);
        stream
            .transform_event(frame(json!({"role":"assistant"}), Value::Null))
            .unwrap();
        if target == DownstreamProtocol::Openai {
            let observed = stream.transform_event(opaque.clone()).unwrap().value;
            assert!(observed.meaningful_output_observed);
            assert_eq!(observed.events, vec![opaque.clone()]);
            stream.transform_event(terminal("stop")).unwrap();
            stream.transform_event(sse("[DONE]")).unwrap();
            stream.validate_source_termination().unwrap();
        } else {
            let error = stream.transform_event(opaque.clone()).unwrap_err();
            assert_eq!(error.reason_code, TransformReasonCode::UnsupportedReasoning);
            assert!(!format!("{error:?}").contains("PRIVATE_OPAQUE"));
        }
    }
}

#[test]
fn clinepass_stream_and_non_stream_producers_agree_without_total_and_missing_cache_stays_unknown() {
    for missing_cache in [false, true] {
        let mut wrapped: Value = serde_json::from_str(include_str!(
            "../../testdata/channel_contracts/clinepass_non_stream_wrapped.json"
        ))
        .unwrap();
        wrapped["data"]["usage"]
            .as_object_mut()
            .unwrap()
            .remove("total_tokens");
        if missing_cache {
            wrapped["data"]["usage"]
                .as_object_mut()
                .unwrap()
                .remove("prompt_tokens_details");
        }
        let raw = serde_json::to_vec(&wrapped).unwrap();
        let non_stream =
            crate::observe_channel_non_stream_generation_usage_bytes(&raw, &identity(), true)
                .unwrap()
                .unwrap();
        for target in TARGETS {
            let mut stream = transformer(target);
            stream
                .transform_event(frame(
                    json!({"role":"assistant","content":"hello"}),
                    Value::Null,
                ))
                .unwrap();
            let mut last: Value = serde_json::from_str(&terminal("stop").data).unwrap();
            last["usage"] = wrapped["data"]["usage"].clone();
            let mut delivered = stream
                .transform_event(sse(last.to_string()))
                .unwrap()
                .value
                .events;
            delivered.extend(stream.transform_event(sse("[DONE]")).unwrap().value.events);
            stream.validate_source_termination().unwrap();
            assert_eq!(take_usage(&mut stream, true), non_stream);
            if target == DownstreamProtocol::Responses {
                let finals = delivered
                    .iter()
                    .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                    .filter(|value| value["type"] == "response.completed")
                    .collect::<Vec<_>>();
                assert_eq!(finals.len(), 1);
                if missing_cache {
                    assert!(finals[0]["response"]["usage"].is_null());
                }
                assert!(!delivered.iter().any(|event| event.data == "[DONE]"));
            }
        }
    }
}
#[test]
fn clinepass_cumulative_stream_snapshots_replace_and_regression_cannot_recover_false_trust() {
    for target in TARGETS {
        for regress in [false, true] {
            let mut stream = transformer(target);
            let mut snapshot: Value =
                serde_json::from_str(&frame(json!({"role":"assistant"}), Value::Null).data)
                    .unwrap();
            snapshot["usage"] = usage();
            stream.transform_event(sse(snapshot.to_string())).unwrap();
            if regress {
                snapshot["usage"]["completion_tokens"] = json!(40);
            }
            snapshot["choices"][0]["delta"] = json!({});
            stream.transform_event(sse(snapshot.to_string())).unwrap();
            stream.transform_event(terminal("stop")).unwrap();
            stream.transform_event(sse("[DONE]")).unwrap();
            stream.validate_source_termination().unwrap();
            let observed = take_usage(&mut stream, true);
            assert_eq!(known(&observed, WireMeter::TokenUncachedInput), Some(38));
            assert_eq!(
                known(&observed, WireMeter::TokenOutput),
                if regress { None } else { Some(42) }
            );
            if regress {
                assert!(
                    observed
                        .issues()
                        .iter()
                        .any(|issue| issue.reason == WireIssueReason::SnapshotRegression)
                );
            }
        }
    }
}
#[test]
fn clinepass_stream_duplicate_usage_and_invalid_values_keep_independent_fields_without_poisoning_content()
 {
    for target in TARGETS {
        for usage in [
            r#"{"prompt_tokens":38,"prompt_tokens_details":{"cached_tokens":0,"cached_tokens":38},"completion_tokens":42}"#,
            r#"{"prompt_tokens":38,"prompt_tokens_details":{"cached_tokens":"0"},"completion_tokens":42}"#,
        ] {
            let mut stream = transformer(target);
            stream
                .transform_event(frame(
                    json!({"role":"assistant","content":"hello"}),
                    Value::Null,
                ))
                .unwrap();
            let raw = format!(
                r#"{{"id":"gen-cline","choices":[{{"index":0,"delta":{{}},"finish_reason":"stop"}}],"usage":{usage}}}"#
            );
            stream.transform_event(sse(raw)).unwrap();
            stream.transform_event(sse("[DONE]")).unwrap();
            stream.validate_source_termination().unwrap();
            let observed = take_usage(&mut stream, true);
            assert_eq!(known(&observed, WireMeter::TokenUncachedInput), None);
            assert_eq!(known(&observed, WireMeter::TokenCacheRead), None);
            assert_eq!(known(&observed, WireMeter::TokenOutput), Some(42));
        }
    }
}
#[test]
fn clinepass_sse_keeps_business_json_opaque_and_does_not_unwrap_response_envelopes() {
    let business = r#"{"data":{"choices":[]},"success":true}"#;
    for target in TARGETS {
        let mut stream = transformer(target);
        let delivered = stream
            .transform_event(frame(
                json!({"role":"assistant","content":business}),
                Value::Null,
            ))
            .unwrap()
            .value
            .events;
        assert!(
            delivered
                .iter()
                .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                .any(|value| serde_json::to_string(&value).unwrap().contains("success"))
        );
        stream.transform_event(terminal("stop")).unwrap();
        stream.transform_event(sse("[DONE]")).unwrap();
        stream.validate_source_termination().unwrap();
        let mut wrapped = transformer(target);
        assert!(wrapped.transform_event(sse(json!({"success":true,"data":{"id":"gen-cline","choices":[{"index":0,"delta":{"content":"wrong"}}]}}).to_string())).is_err());
    }
}
#[test]
fn clinepass_tool_argument_limit_and_invalid_history_finish_fail_safely() {
    for target in TARGETS {
        for delta in [
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"lookup","arguments":"{"}}]}),
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"lookup","arguments":"x".repeat(crate::transform::stream::session::MAX_STREAM_TOOL_ARGUMENT_BYTES+1)}}]}),
        ] {
            let mut stream = transformer(target);
            if stream.transform_event(frame(delta, Value::Null)).is_ok() {
                assert!(stream.transform_event(terminal("tool_calls")).is_err());
            }
            assert_eq!(
                stream.source_termination(),
                Some(SourceStreamTermination::Failed)
            );
            assert!(stream.validate_source_termination().is_err());
        }
    }
}

#[test]
fn clinepass_thinking_and_two_tools_survive_responses_terminal_snapshot_together() {
    for target in TARGETS {
        let mut stream = transformer(target);
        let frames = vec![
            frame(json!({"role":"assistant"}), Value::Null),
            frame(json!({"reasoning":"plan"}), Value::Null),
            frame(
                json!({"tool_calls":[{"index":0,"id":"call-a","type":"function","function":{"name":"lookup","arguments":"{}"}},{"index":1,"id":"call-b","type":"function","function":{"name":"lookup","arguments":"{}"}}]}),
                Value::Null,
            ),
            terminal("tool_calls"),
            sse("[DONE]"),
        ];
        let mut delivered = Vec::new();
        for frame in frames {
            delivered.extend(stream.transform_event(frame).unwrap().value.events);
        }
        stream.validate_source_termination().unwrap();
        let body = delivered
            .iter()
            .map(|event| event.data.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for text in ["plan", "call-a", "call-b"] {
            assert!(body.contains(text), "{target:?}: {text}");
        }
        if target == DownstreamProtocol::Anthropic {
            let frames = delivered
                .iter()
                .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
                .collect::<Vec<_>>();
            let starts = frames
                .iter()
                .filter(|frame| frame["type"] == "content_block_start")
                .collect::<Vec<_>>();
            assert_eq!(starts.len(), 3);
            for (index, start) in starts.iter().enumerate() {
                assert_eq!(start["index"], index);
                assert_eq!(
                    frames
                        .iter()
                        .filter(|frame| frame["type"] == "content_block_stop"
                            && frame["index"] == index)
                        .count(),
                    1
                );
            }
            assert_eq!(starts[0]["content_block"]["type"], "thinking");
            for (index, id) in [(1, "call-a"), (2, "call-b")] {
                assert_eq!(starts[index]["content_block"]["id"], id);
            }
        }
        if target != DownstreamProtocol::Responses {
            continue;
        }
        let reasoning_frames = delivered
            .iter()
            .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
            .collect::<Vec<_>>();
        let deltas = reasoning_frames
            .iter()
            .filter(|value| value["type"] == "response.reasoning_summary_text.delta")
            .collect::<Vec<_>>();
        assert!(!deltas.is_empty());
        for delta in deltas {
            assert_eq!(delta["summary_index"], 0);
            assert!(reasoning_frames.iter().any(|done| done["type"]
                == "response.reasoning_summary_part.done"
                && done["item_id"] == delta["item_id"]
                && done["output_index"] == delta["output_index"]
                && done["summary_index"] == delta["summary_index"]));
        }
        let finals = delivered
            .iter()
            .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
            .filter(|value| value["type"] == "response.completed")
            .collect::<Vec<_>>();
        assert_eq!(finals.len(), 1);
        let output = finals[0]["response"]["output"].as_array().unwrap();
        assert!(
            output
                .iter()
                .any(|item| item["type"] == "reasoning" && item["summary"][0]["text"] == "plan")
        );
        for id in ["call-a", "call-b"] {
            assert_eq!(
                output
                    .iter()
                    .filter(|item| item["type"] == "function_call" && item["call_id"] == id)
                    .count(),
                1
            );
        }
        let added = delivered
            .iter()
            .filter_map(|event| serde_json::from_str::<Value>(&event.data).ok())
            .filter(|value| value["type"] == "response.output_item.added")
            .collect::<Vec<_>>();
        for (index, item) in output.iter().enumerate() {
            assert!(
                added.iter().any(
                    |added| added["output_index"] == index && added["item"]["id"] == item["id"]
                )
            );
        }
    }
}

#[test]
fn clinepass_native_opaque_history_and_multiple_tool_results_round_trip_without_state_reconstruction()
 {
    let request = json!({"model":"public","messages":[
        {"role":"user","content":"lookup"},
        {"role":"assistant","content":null,"reasoning_details":[{"type":"reasoning.encrypted","data":"opaque-native-state"}],"tool_calls":[
            {"id":"call-a","type":"function","function":{"name":"lookup","arguments":"{\"signature\":\"business\"}"}},
            {"id":"call-b","type":"function","function":{"name":"lookup","arguments":"{}"}}]},
        {"role":"tool","tool_call_id":"call-b","content":"{\"data\":{},\"success\":true}"},
        {"role":"tool","tool_call_id":"call-a","content":"done"},
        {"role":"assistant","content":"results"},
        {"role":"user","content":"continue"}
    ]});
    let proof = crate::assess_generation_request(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Openai,
        identity(),
        "cline-pass/unknown-provider/future-model",
        true,
        cyder_domain::channel::ChannelRequestPolicy::default(),
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["messages"], request["messages"]);
    proof.validate_after_patch(proof.payload()).unwrap();
    let mut stream = transformer(DownstreamProtocol::Openai);
    let opaque = frame(
        json!({"role":"assistant","reasoning_details":[{"type":"reasoning.encrypted","data":"next-opaque-state"}]}),
        Value::Null,
    );
    assert_eq!(
        stream.transform_event(opaque.clone()).unwrap().value.events,
        vec![opaque]
    );
    stream
        .transform_event(frame(json!({"content":"next answer"}), Value::Null))
        .unwrap();
    stream.transform_event(terminal("stop")).unwrap();
    stream.transform_event(sse("[DONE]")).unwrap();
    stream.validate_source_termination().unwrap();
}

#[test]
fn clinepass_source_calls_must_have_distinct_ids_before_future_history_can_be_valid() {
    for target in TARGETS {
        let mut stream = transformer(target);
        assert!(stream.transform_event(frame(json!({"role":"assistant","tool_calls":[
            {"index":0,"id":"same","type":"function","function":{"name":"lookup","arguments":"{}"}},
            {"index":1,"id":"same","type":"function","function":{"name":"lookup","arguments":"{}"}}
        ]}),Value::Null)).is_err());
        assert_eq!(
            stream.source_termination(),
            Some(SourceStreamTermination::Failed)
        );
    }
}
