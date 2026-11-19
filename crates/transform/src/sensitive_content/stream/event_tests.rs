use super::super::JsonOutputMode;
use super::tests::request_map;

#[test]
fn sensitive_content_stream_raw_wire_preserves_unmatched_encoding_and_unknown_fields_during_replacement()
 {
    let raw = r#"{ "large":184467440737095516161, "opaque":"\u0061", "choices":[{"index":0,"delta":{"content":"hello"}}] }"#;
    let mut state = stream(DownstreamProtocol::Openai);
    let result = state
        .process_event(
            SseEvent {
                data: raw.into(),
                ..SseEvent::default()
            },
            || false,
        )
        .unwrap();
    assert_eq!(result.events[0].data, raw);
    let raw = raw.replace("hello", "PUBLIC_MARKER");
    let mut state = stream(DownstreamProtocol::Openai);
    let result = state
        .process_event(
            SseEvent {
                data: raw.clone(),
                ..SseEvent::default()
            },
            || false,
        )
        .unwrap();
    assert_eq!(
        result.events[0].data,
        raw.replace("PUBLIC_MARKER", "original-secret")
    );
}

#[test]
fn native_chat_reasoning_aliases_stay_intact_when_restoring_answer_text() {
    let raw = r#"{"id":"synthetic","choices":[{"index":0,"delta":{"content":"PUBLIC_MARKER","reasoning":"PUBLIC_MARKER","reasoning_details":[{"type":"reasoning.text","text":"PUBLIC_MARKER","index":0,"format":"unknown"}]}}]}"#;
    let restored = stream(DownstreamProtocol::Openai)
        .process_event(
            SseEvent {
                data: raw.into(),
                ..Default::default()
            },
            || false,
        )
        .unwrap();
    assert_eq!(
        restored.events[0].data,
        raw.replacen("PUBLIC_MARKER", "original-secret", 1)
    );
}
#[test]
fn sensitive_content_stream_native_and_signed_gemini_parts_keep_numeric_and_escape_lexemes() {
    let part = r#"{"functionCall":{"id":"call-a","name":"tool","args":{"text":"PUBLIC_MARKER","n":184467440737095516161,"raw":"\u0061"}}}"#;
    for signed in [false, true] {
        let raw_part = if signed {
            format!(
                "{},\"thoughtSignature\":\"synthetic-signature\"}}",
                &part[..part.len() - 1]
            )
        } else {
            part.into()
        };
        let raw =
            format!("{{\"candidates\":[{{\"index\":0,\"content\":{{\"parts\":[{raw_part}]}}}}]}}");
        let mut state = stream(DownstreamProtocol::Gemini);
        state
            .process_event(
                SseEvent {
                    data: raw,
                    ..SseEvent::default()
                },
                || false,
            )
            .unwrap();
        let end = apply(&mut state, gemini(0, json!([]), Some("STOP")));
        assert_eq!(
            end[0]["candidates"][0]["content"]["parts"][0]["functionCall"]["args"]["text"],
            if signed {
                "PUBLIC_MARKER"
            } else {
                "original-secret"
            }
        );
        // Inspect wire bytes as Value alone cannot represent this integer.
        let mut state = stream(DownstreamProtocol::Gemini);
        let raw =
            format!("{{\"candidates\":[{{\"index\":0,\"content\":{{\"parts\":[{raw_part}]}}}}]}}");
        state
            .process_event(
                SseEvent {
                    data: raw,
                    ..SseEvent::default()
                },
                || false,
            )
            .unwrap();
        let end = state.finish_source(|| false).unwrap();
        assert!(end.events[0].data.contains("184467440737095516161"));
        assert!(end.events[0].data.contains(r#""raw":"\u0061""#));
        if signed {
            assert!(end.events[0].data.contains(&raw_part));
        }
    }
    let raw = r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call-a","name":"tool","input":{"text":"PUBLIC_MARKER","n":184467440737095516161,"raw":"\u0061"}}}"#;
    let mut state = stream(DownstreamProtocol::Anthropic);
    let result = state
        .process_event(
            SseEvent {
                data: raw.into(),
                ..SseEvent::default()
            },
            || false,
        )
        .unwrap();
    assert_eq!(
        result.events[0].data,
        raw.replace("PUBLIC_MARKER", "original-secret")
    );
}
#[test]
fn sensitive_content_stream_native_tool_wire_limit_includes_preserved_numeric_lexemes() {
    let padding = format!("0.{}1", "0".repeat(1024 * 1024 - 128));
    let args = format!("{{\"n\":{padding},\"text\":\"PUBLIC_MARKER\"}}");
    let original = "\"".repeat(256);
    let map = Arc::new(request_map(&[(&original, "PUBLIC_MARKER")]));
    for protocol in [DownstreamProtocol::Gemini, DownstreamProtocol::Anthropic] {
        let mut state =
            SensitiveStreamRestorer::new(protocol, map.clone(), JsonOutputMode::Plain, limits());
        let raw = if protocol == DownstreamProtocol::Gemini {
            format!(
                "{{\"candidates\":[{{\"index\":0,\"finishReason\":\"STOP\",\"content\":{{\"parts\":[{{\"functionCall\":{{\"name\":\"tool\",\"args\":{args}}}}}]}}}}]}}"
            )
        } else {
            format!(
                "{{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"call-a\",\"name\":\"tool\",\"input\":{args}}}}}"
            )
        };
        assert_eq!(
            state
                .process_event(
                    SseEvent {
                        data: raw,
                        ..SseEvent::default()
                    },
                    || false
                )
                .unwrap_err(),
            StreamRestoreError::ToolBytes
        );
        assert_eq!(state.buffered_bytes(), 0);
    }
}

#[test]
fn sensitive_content_stream_gemini_tool_ids_remain_independent_when_parts_reuse_or_change_positions()
 {
    let mut state = stream(DownstreamProtocol::Gemini);
    let call_a =
        json!({"functionCall":{"id":"call-a","name":"tool","args":{"name":"PUBLIC_MARKER"}}});
    let call_b = json!({"functionCall":{"id":"call-b","name":"tool","args":{"name":"PUBLIC_MARKER"}},"thoughtSignature":"synthetic-signature"});
    apply(&mut state, gemini(0, json!([call_a]), None));
    apply(&mut state, gemini(0, json!([call_b]), None));
    assert_eq!(state.active_units(), 2);
    let end = apply(&mut state, gemini(0, json!([]), Some("STOP")));
    assert_eq!(
        end[0]["candidates"][0]["content"]["parts"][0]["functionCall"]["args"]["name"],
        "original-secret"
    );
    assert_eq!(end[1]["candidates"][0]["content"]["parts"][0], call_b);
    assert_eq!(state.restorations(), 1);
    let mut state = stream(DownstreamProtocol::Gemini);
    apply(
        &mut state,
        gemini(0, json!([{"text":"before"},call_a]), None),
    );
    let signed_a = json!({"functionCall":{"id":"call-a","name":"tool","args":{"name":"PUBLIC_MARKER"}},"thoughtSignature":"synthetic-signature"});
    apply(&mut state, gemini(0, json!([signed_a]), None));
    assert_eq!(state.active_units(), 2); // one answer and one logical tool
    let end = apply(&mut state, gemini(0, json!([]), Some("STOP")));
    assert!(
        end.iter()
            .all(|v| !v.to_string().contains("original-secret"))
    );
    assert_eq!(state.restorations(), 0);
}
#[test]
fn sensitive_content_stream_gemini_ambiguous_signature_binding_fails_and_tool_ids_count_toward_limit()
 {
    let mut state = stream(DownstreamProtocol::Gemini);
    for id in ["call-a", "call-b"] {
        apply(
            &mut state,
            gemini(
                0,
                json!([{"functionCall":{"id":id,"name":"tool","args":{"name":"PUBLIC_MARKER"}}}]),
                None,
            ),
        );
    }
    assert_eq!(
        state
            .process_event(
                event(gemini(
                    0,
                    json!([{"thoughtSignature":"synthetic-signature"}]),
                    None
                )),
                || false
            )
            .unwrap_err(),
        StreamRestoreError::Inconsistent
    );
    assert_eq!(state.buffered_bytes(), 0);
    let mut state = stream(DownstreamProtocol::Gemini);
    for id in 0..1024 {
        apply(
            &mut state,
            gemini(
                0,
                json!([{"functionCall":{"id":format!("call-{id}"),"name":"tool","args":{}}}]),
                None,
            ),
        );
    }
    assert_eq!(state.active_units(), 1024);
    assert_eq!(
        state
            .process_event(
                event(gemini(
                    0,
                    json!([{"functionCall":{"id":"call-next","name":"tool","args":{}}}]),
                    None
                )),
                || false
            )
            .unwrap_err(),
        StreamRestoreError::Units
    );
    assert_eq!(state.buffered_bytes(), 0);
}

#[test]
fn sensitive_content_stream_event_reservation_accounts_for_all_escaping_and_compensating_fields() {
    let original = "\"".repeat(256);
    let target = "A".repeat(256);
    let map = Arc::new(request_map(&[
        (&original, "GROW_MARKER"),
        ("shrinkme", &target),
    ]));
    let input = json!({"choices":[
        {"index":0,"delta":{"content":"GROW_MARKER"}},
        {"index":1,"delta":{"content":target}},
        {"index":2,"delta":{"content":target}},
    ]});
    let mut expected = input.clone();
    expected["choices"][0]["delta"]["content"] = json!(original);
    expected["choices"][1]["delta"]["content"] = json!("shrinkme");
    expected["choices"][2]["delta"]["content"] = json!("shrinkme");
    let mut budget = limits();
    budget.line_limit_bytes = expected.to_string().len().max(input.to_string().len()) + 6;
    let mut state = SensitiveStreamRestorer::new(
        DownstreamProtocol::Openai,
        map.clone(),
        JsonOutputMode::Plain,
        budget,
    );
    assert_eq!(apply(&mut state, input), vec![expected]);
    assert_eq!(state.restorations(), 3);
    let input = json!({"choices":[{"index":0,"delta":{"content":"GROW_MARKER"}}]});
    let mut state = SensitiveStreamRestorer::new(
        DownstreamProtocol::Openai,
        map,
        JsonOutputMode::Plain,
        budget,
    );
    state.limits.line_limit_bytes = input.to_string().len() + 6;
    assert!(state.process_event(event(input), || false).is_err());
    assert_eq!(state.buffered_bytes(), 0);
}
#[test]
fn sensitive_content_stream_json_allocator_budget_releases_safe_values_and_rejects_pending_prefixes()
 {
    let map = request_map(&[("original-secret", "PUBLIC_MARKER")]);
    let mut json = JsonFragments::new(true, 4096);
    json.set_memory_limit(128).unwrap();
    let output = json
        .push(&format!("\"{}\"", "x".repeat(10000)), &map, 20000, || false)
        .unwrap();
    assert_eq!(output.text.expose().len(), 10002);
    json.finish(&map, 20000, || false).unwrap();
    let mut json = JsonFragments::new(true, 4096);
    json.set_memory_limit(128).unwrap();
    assert_eq!(
        json.push("\"PUBLIC_", &map, 20000, || false).unwrap_err(),
        StreamRestoreError::TemporaryBytes
    );
    assert_eq!(json.memory_usage(), 0);
}
use super::*;
use crate::SseEvent;
use cyder_domain::enums::DownstreamProtocol;
use serde_json::{Value, json};
use std::sync::Arc;

fn limits() -> StreamLimits {
    StreamLimits {
        line_limit_bytes: 4 * 1024 * 1024,
        event_limit_bytes: 8 * 1024 * 1024,
        buffer_limit_bytes: 16 * 1024 * 1024,
        frame_count_limit: 100000,
        upstream_body_limit_bytes: 64 * 1024 * 1024,
        downstream_body_limit_bytes: 64 * 1024 * 1024,
    }
}
fn stream(protocol: DownstreamProtocol) -> SensitiveStreamRestorer {
    SensitiveStreamRestorer::new(
        protocol,
        Arc::new(request_map(&[("original-secret", "PUBLIC_MARKER")])),
        JsonOutputMode::Plain,
        limits(),
    )
}
fn event(value: Value) -> SseEvent {
    SseEvent {
        data: value.to_string(),
        ..SseEvent::default()
    }
}
fn apply(state: &mut SensitiveStreamRestorer, value: Value) -> Vec<Value> {
    state
        .process_event(event(value), || false)
        .unwrap()
        .events
        .into_iter()
        .map(|event| serde_json::from_str(&event.data).unwrap())
        .collect()
}
fn openai(choice: usize, content: &str, finish: Option<&str>) -> Value {
    json!({"id":"synthetic-response","model":"unchanged-model","choices":[{"index":choice,"delta":{"content":content},"finish_reason":finish}]})
}
fn response_delta(item: &str, delta: &str) -> Value {
    json!({"type":"response.output_text.delta","item_id":item,"content_index":0,"delta":delta})
}
fn gemini(candidate: usize, parts: Value, finish: Option<&str>) -> Value {
    let mut value = json!({"responseId":"synthetic-response","candidates":[{"index":candidate,"content":{"role":"model","parts":parts}}]});
    if let Some(finish) = finish {
        value["candidates"][0]["finishReason"] = json!(finish);
    }
    value
}

#[test]
fn sensitive_content_stream_openai_final_delta_keeps_text_before_its_pending_tail() {
    for (previous, final_text, expected, restorations) in [
        ("", "hello PUBLIC_", "hello PUBLIC_", 0),
        ("before ", "hello PUBLIC_", "before hello PUBLIC_", 0),
        ("PUBLIC_", "hello PUBLIC_", "PUBLIC_hello PUBLIC_", 0),
        (
            "PUBLIC_",
            "MARKER hello PUBLIC_",
            "original-secret hello PUBLIC_",
            1,
        ),
    ] {
        let mut state = stream(DownstreamProtocol::Openai);
        let mut output = apply(&mut state, openai(3, previous, None));
        output.extend(apply(&mut state, openai(3, final_text, Some("length"))));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str))
                .collect::<String>(),
            expected
        );
        assert_eq!(
            output.last().unwrap()["choices"][0]["finish_reason"],
            "length"
        );
        assert!(
            output[..output.len() - 1]
                .iter()
                .all(|v| v["choices"][0]["finish_reason"].is_null())
        );
        assert_eq!(state.restorations(), restorations);
        assert_eq!(state.active_units(), 0);
        assert!(state.finish_source(|| false).unwrap().events.is_empty());
    }
}

#[test]
fn sensitive_content_stream_gemini_final_delta_keeps_text_before_its_pending_tail() {
    for (previous, final_text, expected, restorations) in [
        ("", "hello PUBLIC_", "hello PUBLIC_", 0),
        ("before ", "hello PUBLIC_", "before hello PUBLIC_", 0),
        ("PUBLIC_", "hello PUBLIC_", "PUBLIC_hello PUBLIC_", 0),
        (
            "PUBLIC_",
            "MARKER hello PUBLIC_",
            "original-secret hello PUBLIC_",
            1,
        ),
    ] {
        let mut state = stream(DownstreamProtocol::Gemini);
        let mut output = apply(&mut state, gemini(5, json!([{"text":previous}]), None));
        output.extend(apply(
            &mut state,
            gemini(5, json!([{"text":final_text}]), Some("STOP")),
        ));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v
                    .pointer("/candidates/0/content/parts/0/text")
                    .and_then(Value::as_str))
                .collect::<String>(),
            expected
        );
        assert_eq!(
            output.last().unwrap()["candidates"][0]["finishReason"],
            "STOP"
        );
        assert!(
            output[..output.len() - 1]
                .iter()
                .all(|v| v["candidates"][0]["finishReason"].is_null())
        );
        assert_eq!(state.restorations(), restorations);
        assert_eq!(state.active_units(), 0);
        assert!(state.finish_source(|| false).unwrap().events.is_empty());
    }
}

#[test]
fn sensitive_content_stream_final_tails_preserve_reasoning_refusal_and_part_fields() {
    for wire in ["reasoning_content", "refusal", "part"] {
        let mut state = stream(DownstreamProtocol::Openai);
        let make = |text: &str, finish: Option<&str>| {
            let mut value = openai(3, "", finish);
            value["choices"][0]["delta"] = if wire == "part" {
                json!({"content":[{"type":"text","text":text}]})
            } else {
                json!({wire:text})
            };
            value
        };
        let path = if wire == "part" {
            "/choices/0/delta/content/0/text".into()
        } else {
            format!("/choices/0/delta/{wire}")
        };
        let mut output = apply(&mut state, make("PUBLIC_", None));
        output.extend(apply(
            &mut state,
            make("MARKER hello PUBLIC_", Some("stop")),
        ));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v.pointer(&path).and_then(Value::as_str))
                .collect::<String>(),
            "original-secret hello PUBLIC_",
            "{wire}"
        );
        assert_eq!(
            output.last().unwrap()["choices"][0]["finish_reason"],
            "stop"
        );
        assert_eq!(state.restorations(), 1);
    }
    for field in ["executableCode", "codeExecutionResult"] {
        let wire = if field == "executableCode" {
            "code"
        } else {
            "output"
        };
        let make =
            |text: &str, finish: Option<&str>| gemini(5, json!([{field:{wire:text}}]), finish);
        let path = format!("/candidates/0/content/parts/0/{field}/{wire}");
        let mut state = stream(DownstreamProtocol::Gemini);
        let mut output = apply(&mut state, make("PUBLIC_", None));
        output.extend(apply(
            &mut state,
            make("MARKER hello PUBLIC_", Some("STOP")),
        ));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v.pointer(&path).and_then(Value::as_str))
                .collect::<String>(),
            "original-secret hello PUBLIC_",
            "{field}"
        );
        assert_eq!(
            output.last().unwrap()["candidates"][0]["finishReason"],
            "STOP"
        );
        assert_eq!(state.restorations(), 1);
    }
}

#[test]
fn sensitive_content_stream_final_tail_escaping_obeys_exact_transport_limits() {
    let map = Arc::new(request_map(&[("original-secret", "\"\nPUBLIC_MARKER")]));
    for protocol in [DownstreamProtocol::Openai, DownstreamProtocol::Gemini] {
        let make = |text: &str, terminal: bool| {
            if protocol == DownstreamProtocol::Openai {
                event(openai(3, text, terminal.then_some("stop")))
            } else {
                event(gemini(
                    5,
                    json!([{"text":text}]),
                    terminal.then_some("STOP"),
                ))
            }
        };
        let first = make("\"\nPUBLIC_", false);
        let final_input = make("safe \"\nPUBLIC_", true);
        let expected_first = make("", false);
        let expected_final = make("\"\nPUBLIC_safe \"\nPUBLIC_", true);
        for kind in ["line", "event", "body"] {
            for extra in [0, 1] {
                let mut budget = limits();
                match kind {
                    "line" => budget.line_limit_bytes = expected_final.data.len() + 6 - extra,
                    "event" => budget.event_limit_bytes = expected_final.to_bytes().len() - extra,
                    "body" => {
                        budget.downstream_body_limit_bytes = expected_first.to_bytes().len()
                            + expected_final.to_bytes().len()
                            - extra
                    }
                    _ => unreachable!(),
                }
                let mut state = SensitiveStreamRestorer::new(
                    protocol,
                    map.clone(),
                    JsonOutputMode::Plain,
                    budget,
                );
                assert_eq!(
                    state.process_event(first.clone(), || false).unwrap().events,
                    vec![expected_first.clone()]
                );
                let result = state.process_event(final_input.clone(), || false);
                if extra == 0 {
                    assert_eq!(
                        result.unwrap().events,
                        vec![expected_final.clone()],
                        "{protocol:?}/{kind}"
                    );
                    assert_eq!(state.active_units(), 0);
                } else {
                    assert_eq!(
                        result.unwrap_err(),
                        StreamRestoreError::TransportBytes,
                        "{protocol:?}/{kind}"
                    );
                    assert_eq!(state.buffered_bytes(), 0);
                    assert!(state.is_closed());
                }
            }
        }
    }
}

#[test]
fn sensitive_content_stream_gemini_late_signature_stays_after_held_calls_until_finish_or_eof() {
    for eof in [false, true] {
        for with_id in [false, true] {
            let mut state = stream(DownstreamProtocol::Gemini);
            let mut call = json!({"functionCall":{"name":"tool","args":{"text":"PUBLIC_MARKER"}}});
            if with_id {
                call["functionCall"]["id"] = json!("call-a");
            }
            let signature = json!({"thoughtSignature":"synthetic-signature"});
            let mut output = apply(&mut state, gemini(5, json!([call]), None));
            output.extend(apply(&mut state, gemini(5, json!([call]), None)));
            output.extend(apply(&mut state, gemini(5, json!([signature]), None)));
            if eof {
                output.extend(
                    state
                        .finish_source(|| false)
                        .unwrap()
                        .events
                        .into_iter()
                        .map(|event| serde_json::from_str::<Value>(&event.data).unwrap()),
                );
                assert!(
                    output
                        .iter()
                        .all(|v| v["candidates"][0]["finishReason"].is_null())
                );
            } else {
                output.extend(apply(&mut state, gemini(5, json!([]), Some("STOP"))));
                assert_eq!(
                    output.last().unwrap()["candidates"][0]["finishReason"],
                    "STOP"
                );
            }
            let parts = output
                .iter()
                .flat_map(|v| {
                    v["candidates"][0]["content"]["parts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                })
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(
                parts,
                vec![call.clone(), call, signature],
                "eof={eof}, with_id={with_id}"
            );
            assert_eq!(state.restorations(), 0);
            assert_eq!(state.active_units(), 0);
            assert!(state.finish_source(|| false).unwrap().events.is_empty());
            state.cancel();
            assert_eq!(state.buffered_bytes(), 0);
        }
    }
}

#[test]
fn sensitive_content_stream_gemini_late_signature_keeps_all_same_id_fragments_opaque() {
    let mut state = stream(DownstreamProtocol::Gemini);
    let media = json!({"inlineData":{"mimeType":"image/png","data":"synthetic-opaque-data"}});
    let call =
        json!({"functionCall":{"id":"call-a","name":"tool","args":{"text":"PUBLIC_MARKER"}}});
    let signature = json!({"thoughtSignature":"synthetic-signature"});
    let mut output = apply(&mut state, gemini(5, json!([media, call]), None));
    output.extend(apply(&mut state, gemini(5, json!([call]), None)));
    output.extend(apply(&mut state, gemini(5, json!([signature]), None)));
    output.extend(apply(&mut state, gemini(5, json!([]), Some("STOP"))));
    let parts = output
        .iter()
        .flat_map(|v| {
            v["candidates"][0]["content"]["parts"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(parts, vec![media, call.clone(), call, signature]);
    assert_eq!(state.restorations(), 0);
    assert_eq!(state.active_units(), 0);
}

#[test]
fn sensitive_content_stream_events_all_four_protocols_restore_every_target_split_and_preserve_terminals()
 {
    for split in 0..="PUBLIC_MARKER".len() {
        let (left, right) = "PUBLIC_MARKER".split_at(split);
        let mut state = stream(DownstreamProtocol::Openai);
        let mut output = apply(&mut state, openai(3, left, None));
        output.extend(apply(&mut state, openai(3, right, Some("stop"))));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str))
                .collect::<String>(),
            "original-secret"
        );
        assert_eq!(
            output.last().unwrap()["choices"][0]["finish_reason"],
            "stop"
        );
        assert_eq!(state.restorations(), 1);
        let mut state = stream(DownstreamProtocol::Responses);
        let mut output = apply(&mut state, response_delta("msg-1", left));
        output.extend(apply(&mut state, response_delta("msg-1", right)));
        output.extend(apply(&mut state, json!({"type":"response.output_text.done","item_id":"msg-1","content_index":0,"text":"PUBLIC_MARKER"})));
        assert_eq!(
            output
                .iter()
                .filter(|v| v["type"] == "response.output_text.delta")
                .filter_map(|v| v["delta"].as_str())
                .collect::<String>(),
            "original-secret"
        );
        assert_eq!(output.last().unwrap()["text"], "original-secret");
        assert_eq!(state.restorations(), 1);
        let mut state = stream(DownstreamProtocol::Anthropic);
        let mut output = apply(
            &mut state,
            json!({"type":"content_block_start","index":2,"content_block":{"type":"text","text":""}}),
        );
        for fragment in [left, right] {
            output.extend(apply(&mut state, json!({"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":fragment}})));
        }
        output.extend(apply(
            &mut state,
            json!({"type":"content_block_stop","index":2}),
        ));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v.pointer("/delta/text").and_then(Value::as_str))
                .collect::<String>(),
            "original-secret"
        );
        assert_eq!(output.last().unwrap()["type"], "content_block_stop");
        assert_eq!(state.restorations(), 1);
        let mut state = stream(DownstreamProtocol::Gemini);
        let mut output = apply(&mut state, gemini(5, json!([{"text":left}]), None));
        output.extend(apply(
            &mut state,
            gemini(5, json!([{"text":right}]), Some("STOP")),
        ));
        assert_eq!(
            output
                .iter()
                .filter_map(|v| v
                    .pointer("/candidates/0/content/parts/0/text")
                    .and_then(Value::as_str))
                .collect::<String>(),
            "original-secret"
        );
        assert_eq!(
            output.last().unwrap()["candidates"][0]["finishReason"],
            "STOP"
        );
        assert_eq!(state.restorations(), 1);
    }
}
#[test]
fn sensitive_content_stream_events_choice_tool_item_candidate_and_part_identities_never_join() {
    let mut state = stream(DownstreamProtocol::Openai);
    let mut output = apply(&mut state, openai(0, "PUBLIC_", None));
    output.extend(apply(&mut state, openai(1, "MARKER", None)));
    output.extend(
        state
            .finish_source(|| false)
            .unwrap()
            .events
            .into_iter()
            .map(|e| serde_json::from_str::<Value>(&e.data).unwrap()),
    );
    assert_eq!(state.restorations(), 0);
    assert!(
        output
            .iter()
            .any(|v| v["choices"][0]["index"] == 0
                && v["choices"][0]["delta"]["content"] == "PUBLIC_")
    );
    let mut state = stream(DownstreamProtocol::Responses);
    apply(&mut state, response_delta("item-a", "PUBLIC_"));
    apply(&mut state, response_delta("item-b", "MARKER"));
    state.finish_source(|| false).unwrap();
    assert_eq!(state.restorations(), 0);
    let mut state = stream(DownstreamProtocol::Gemini);
    apply(
        &mut state,
        gemini(0, json!([{"text":"PUBLIC_"},{"text":"MARKER"}]), None),
    );
    apply(
        &mut state,
        gemini(1, json!([{"text":"MARKER"}]), Some("STOP")),
    );
    state.finish_source(|| false).unwrap();
    assert_eq!(state.restorations(), 0);
    let mut state = stream(DownstreamProtocol::Openai);
    for (tool, arguments) in [
        (0, r#"{"x":"PUBLIC_"#),
        (1, r#"{"x":"MARKER"}"#),
        (0, r#""}"#),
    ] {
        apply(
            &mut state,
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":tool,"id":format!("tool-{tool}"),"function":{"arguments":arguments}}]}}]}),
        );
    }
    state.finish_source(|| false).unwrap();
    assert_eq!(state.restorations(), 0);
}
#[test]
fn sensitive_content_stream_events_tool_json_escape_fragments_keep_keys_and_outer_json_valid() {
    let raw = r#"{"PUBLIC_MARKER":"\u0050UBLIC_MARKER","n":12}"#;
    for split in 0..=raw.len() {
        let mut state = stream(DownstreamProtocol::Openai);
        let mut result = String::new();
        for fragment in [&raw[..split], &raw[split..]] {
            for v in apply(
                &mut state,
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":fragment}}]}}]}),
            ) {
                result.push_str(
                    v["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"]
                        .as_str()
                        .unwrap(),
                );
            }
        }
        state.finish_source(|| false).unwrap();
        assert_eq!(result, r#"{"PUBLIC_MARKER":"original-secret","n":12}"#);
        assert_eq!(state.restorations(), 1);
    }
}
#[test]
fn sensitive_content_stream_responses_done_part_item_and_full_snapshots_project_originals_and_deduplicate()
 {
    let mut state = stream(DownstreamProtocol::Responses);
    apply(&mut state, response_delta("item-a", "PUBLIC_"));
    let completion = apply(
        &mut state,
        json!({"type":"response.output_text.done","item_id":"item-a","content_index":0,"text":"PUBLIC_MARKER tail"}),
    );
    assert_eq!(
        completion
            .iter()
            .filter(|v| v["type"] == "response.output_text.delta")
            .filter_map(|v| v["delta"].as_str())
            .collect::<String>(),
        "original-secret tail"
    );
    assert_eq!(completion.last().unwrap()["text"], "original-secret tail");
    let part = json!({"type":"output_text","text":"PUBLIC_MARKER tail","annotations":[]});
    let done = apply(
        &mut state,
        json!({"type":"response.content_part.done","item_id":"item-a","content_index":0,"part":part}),
    );
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["part"]["text"], "original-secret tail");
    let item = json!({"type":"message","id":"item-a","role":"assistant","content":[part]});
    let done = apply(
        &mut state,
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
    );
    assert_eq!(done.len(), 1);
    assert_eq!(
        done[0]["item"]["content"][0]["text"],
        "original-secret tail"
    );
    let full = apply(
        &mut state,
        json!({"type":"response.completed","response":{"id":"resp-a","status":"completed","output":[item],"usage":{"input_tokens":10,"output_tokens":20}}}),
    );
    assert_eq!(full.len(), 1);
    assert_eq!(
        full[0]["response"]["output"][0]["content"][0]["text"],
        "original-secret tail"
    );
    assert_eq!(full[0]["response"]["usage"]["output_tokens"], 20);
    assert_eq!(state.restorations(), 1);
}
#[test]
fn sensitive_content_stream_responses_detects_changed_snapshot_and_never_rescans_recovered_original()
 {
    let map = Arc::new(request_map(&[
        ("PUBLIC_MARKER", "SECOND_MARKER"),
        ("other-secret", "PUBLIC_MARKER"),
    ]));
    let mut state = SensitiveStreamRestorer::new(
        DownstreamProtocol::Responses,
        map,
        JsonOutputMode::Plain,
        limits(),
    );
    apply(&mut state, response_delta("item-a", "SECOND_MARKER"));
    let done = apply(
        &mut state,
        json!({"type":"response.output_text.done","item_id":"item-a","content_index":0,"text":"SECOND_MARKER"}),
    );
    assert_eq!(done.last().unwrap()["text"], "PUBLIC_MARKER");
    assert_eq!(state.restorations(), 1);
    let mut state = stream(DownstreamProtocol::Responses);
    apply(&mut state, response_delta("item-a", "hello PUBLIC_"));
    assert_eq!(state.process_event(event(json!({"type":"response.output_text.done","item_id":"item-a","content_index":0,"text":"changed PUBLIC_MARKER"})), || false).unwrap_err(), StreamRestoreError::Inconsistent);
    assert_eq!(state.buffered_bytes(), 0);
}
#[test]
fn sensitive_content_stream_block_finish_and_eof_flush_incomplete_markers_before_end() {
    let mut state = stream(DownstreamProtocol::Openai);
    apply(&mut state, openai(0, "PUBLIC_", None));
    let end = apply(&mut state, openai(0, "", Some("length")));
    assert_eq!(end.len(), 1);
    assert_eq!(end[0]["choices"][0]["delta"]["content"], "PUBLIC_");
    assert_eq!(end[0]["choices"][0]["finish_reason"], "length");
    let mut state = stream(DownstreamProtocol::Anthropic);
    apply(
        &mut state,
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"PUBLIC_"}}),
    );
    let end = apply(&mut state, json!({"type":"content_block_stop","index":0}));
    assert_eq!(end.len(), 2);
    assert_eq!(end[0]["delta"]["text"], "PUBLIC_");
    assert_eq!(end[1]["type"], "content_block_stop");
    let mut state = stream(DownstreamProtocol::Gemini);
    apply(&mut state, gemini(0, json!([{"text":"PUBLIC_"}]), None));
    let eof = state.finish_source(|| false).unwrap();
    assert_eq!(eof.events.len(), 1);
    assert!(!eof.events[0].data.contains("finishReason"));
    assert_eq!(
        serde_json::from_str::<Value>(&eof.events[0].data).unwrap()["candidates"][0]["content"]["parts"]
            [0]["text"],
        "PUBLIC_"
    );
}
#[test]
fn sensitive_content_stream_signed_thinking_and_late_gemini_tool_bindings_are_opaque() {
    let mut state = stream(DownstreamProtocol::Anthropic);
    let start = json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"PUBLIC_MARKER","signature":"synthetic-signature"}});
    assert_eq!(apply(&mut state, start.clone()), vec![start]);
    let delta = json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"PUBLIC_MARKER"}});
    assert_eq!(apply(&mut state, delta.clone()), vec![delta]);
    apply(&mut state, json!({"type":"content_block_stop","index":0}));
    assert_eq!(state.restorations(), 0);
    let mut state = stream(DownstreamProtocol::Gemini);
    let call =
        json!({"functionCall":{"id":"call-1","name":"tool","args":{"name":"PUBLIC_MARKER"}}});
    let held = apply(&mut state, gemini(0, json!([call]), None));
    assert_eq!(held[0]["candidates"][0]["content"]["parts"], json!([]));
    assert_eq!(state.restorations(), 0);
    let signature = json!({"thoughtSignature":"synthetic-signature"});
    let end = apply(&mut state, gemini(0, json!([signature]), Some("STOP")));
    assert_eq!(end[0]["candidates"][0]["content"]["parts"][0], call);
    assert_eq!(end[1]["candidates"][0]["content"]["parts"][0], signature);
    assert_eq!(end.last().unwrap()["candidates"][0]["finishReason"], "STOP");
    assert_eq!(state.restorations(), 0);
    let mut state = stream(DownstreamProtocol::Gemini);
    apply(&mut state, gemini(0, json!([call]), None));
    let end = apply(&mut state, gemini(0, json!([]), Some("STOP")));
    assert_eq!(
        end[0]["candidates"][0]["content"]["parts"][0]["functionCall"]["args"]["name"],
        "original-secret"
    );
    assert_eq!(state.restorations(), 1);
}
#[test]
fn sensitive_content_stream_cancel_failure_releases_pending_payloads_and_last_mapping_reference() {
    let map = Arc::new(request_map(&[("original-secret", "PUBLIC_MARKER")]));
    let weak = Arc::downgrade(&map);
    let mut state = SensitiveStreamRestorer::new(
        DownstreamProtocol::Openai,
        map,
        JsonOutputMode::Plain,
        limits(),
    );
    apply(&mut state, openai(0, "PUBLIC_", None));
    assert!(weak.upgrade().is_some());
    state.cancel();
    assert_eq!(state.active_units(), 0);
    assert_eq!(state.buffered_bytes(), 0);
    assert!(weak.upgrade().is_none());
    let mut state = stream(DownstreamProtocol::Openai);
    assert_eq!(
        state
            .process_event(event(openai(0, "PUBLIC_", None)), || true)
            .unwrap_err(),
        StreamRestoreError::Core(cyder_domain::sensitive_content::ProcessingError::Cancelled)
    );
    assert_eq!(state.buffered_bytes(), 0);
    let mut state = stream(DownstreamProtocol::Openai);
    apply(
        &mut state,
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"x\":\"PUBLIC_"}}]}}]}),
    );
    assert_eq!(
        state.finish_source(|| false).unwrap_err(),
        StreamRestoreError::InvalidJson
    );
    assert_eq!(state.buffered_bytes(), 0);
}
#[test]
fn sensitive_content_stream_unit_limit_counts_active_units_and_allows_more_completed_units() {
    let mut state = stream(DownstreamProtocol::Openai);
    let choices = (0..1024)
        .map(|index| json!({"index":index,"delta":{"content":"PUBLIC_"}}))
        .collect::<Vec<_>>();
    apply(&mut state, json!({"choices":choices}));
    assert_eq!(state.active_units(), 1024);
    assert_eq!(
        state
            .process_event(event(openai(1024, "PUBLIC_", None)), || false)
            .unwrap_err(),
        StreamRestoreError::Units
    );
    assert_eq!(state.buffered_bytes(), 0);
    let mut state = stream(DownstreamProtocol::Openai);
    for choice in 0..1100 {
        apply(&mut state, openai(choice, "hello", Some("stop")));
        assert_eq!(state.active_units(), 0);
    }
}
#[test]
fn sensitive_content_stream_existing_transport_budgets_apply_to_recovered_events_and_flushes() {
    let mut state = stream(DownstreamProtocol::Openai);
    state.limits.line_limit_bytes = event(openai(0, "PUBLIC_MARKER", None)).data.len() + 6;
    assert!(
        state
            .process_event(event(openai(0, "PUBLIC_MARKER", None)), || false)
            .is_err()
    );
    assert_eq!(state.buffered_bytes(), 0);
    let mut state = stream(DownstreamProtocol::Openai);
    state.limits.frame_count_limit = 1;
    apply(&mut state, openai(0, "PUBLIC_", None));
    assert_eq!(
        state.finish_source(|| false).unwrap_err(),
        StreamRestoreError::Frames
    );
    let mut state = stream(DownstreamProtocol::Openai);
    state.limits.downstream_body_limit_bytes = 200;
    apply(&mut state, openai(0, "PUBLIC_", None));
    assert!(state.finish_source(|| false).is_err());
    let mut state = stream(DownstreamProtocol::Openai);
    state.limits.buffer_limit_bytes = 100;
    assert_eq!(
        state
            .process_event(event(openai(0, "PUBLIC_", None)), || false)
            .unwrap_err(),
        StreamRestoreError::TemporaryBytes
    );
    let mut state = stream(DownstreamProtocol::Gemini);
    state.limits.buffer_limit_bytes = 100;
    assert_eq!(
        state
            .process_event(
                event(gemini(
                    0,
                    json!([{"functionCall":{"name":"tool","args":{"name":"PUBLIC_MARKER"}}}]),
                    None
                )),
                || false
            )
            .unwrap_err(),
        StreamRestoreError::TemporaryBytes
    );
}

#[test]
fn sensitive_content_stream_line_event_body_and_frame_exact_boundaries() {
    let input = event(openai(0, "PUBLIC_MARKER", Some("stop")));
    let expected = event(openai(0, "original-secret", Some("stop")));
    let wire = expected.to_bytes().len();
    let line = expected.data.len() + 6;
    for kind in ["line", "event", "body"] {
        for extra in [0, 1] {
            let mut budget = limits();
            match kind {
                "line" => budget.line_limit_bytes = line - extra,
                "event" => budget.event_limit_bytes = wire - extra,
                "body" => budget.downstream_body_limit_bytes = wire - extra,
                _ => unreachable!(),
            }
            let mut state = SensitiveStreamRestorer::new(
                DownstreamProtocol::Openai,
                Arc::new(request_map(&[("original-secret", "PUBLIC_MARKER")])),
                JsonOutputMode::Plain,
                budget,
            );
            let result = state.process_event(input.clone(), || false);
            if extra == 0 {
                assert_eq!(result.unwrap().events, vec![expected.clone()], "{kind}");
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    StreamRestoreError::TransportBytes,
                    "{kind}"
                );
                assert_eq!(state.buffered_bytes(), 0);
            }
        }
    }
    let mut state = stream(DownstreamProtocol::Openai);
    state.limits.frame_count_limit = 1;
    assert_eq!(
        state.process_event(input, || false).unwrap().events,
        vec![expected]
    );
    assert_eq!(
        state
            .process_event(event(openai(1, "safe", Some("stop"))), || false)
            .unwrap_err(),
        StreamRestoreError::Frames
    );
    assert_eq!(state.buffered_bytes(), 0);
}
#[test]
fn sensitive_content_stream_declared_json_mode_restores_only_values_across_text_deltas() {
    let mut state = stream(DownstreamProtocol::Openai);
    state.mode = JsonOutputMode::DeclaredJson;
    let mut output = apply(&mut state, openai(0, r#"{"PUBLIC_MARKER":"PUBLIC_"#, None));
    output.extend(apply(
        &mut state,
        openai(0, r#"MARKER","n":12}"#, Some("stop")),
    ));
    assert_eq!(
        output
            .iter()
            .filter_map(|v| v
                .pointer("/choices/0/delta/content")
                .and_then(Value::as_str))
            .collect::<String>(),
        r#"{"PUBLIC_MARKER":"original-secret","n":12}"#
    );
    assert_eq!(state.restorations(), 1);
}

#[test]
fn sensitive_content_stream_responses_synthetic_tails_keep_output_identity_and_sequence() {
    let mut state = stream(DownstreamProtocol::Responses);
    let initial = json!({"type":"response.output_text.delta","item_id":"item-a","content_index":0,"output_index":6,"sequence_number":10,"delta":"PUBLIC_"});
    assert_eq!(apply(&mut state, initial)[0]["sequence_number"], 10);
    let done = apply(
        &mut state,
        json!({"type":"response.output_text.done","item_id":"item-a","content_index":0,"output_index":6,"sequence_number":11,"text":"PUBLIC_"}),
    );
    assert_eq!(done.len(), 2);
    assert_eq!(done[0]["type"], "response.output_text.delta");
    assert_eq!(done[0]["output_index"], 6);
    assert_eq!(done[0]["sequence_number"], 11);
    assert_eq!(done[1]["sequence_number"], 12);
    assert_eq!(done[1]["text"], "PUBLIC_");
    assert_eq!(state.restorations(), 0);
}
#[test]
fn sensitive_content_stream_anthropic_and_responses_tools_restore_every_json_fragment_cut() {
    let raw = r#"{"PUBLIC_MARKER":"\u0050UBLIC_MARKER","n":12}"#;
    for split in 0..=raw.len() {
        let mut state = stream(DownstreamProtocol::Anthropic);
        apply(
            &mut state,
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call-a","name":"tool","input":{}}}),
        );
        let mut result = String::new();
        for fragment in [&raw[..split], &raw[split..]] {
            for value in apply(
                &mut state,
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":fragment}}),
            ) {
                result.push_str(value["delta"]["partial_json"].as_str().unwrap());
            }
        }
        apply(&mut state, json!({"type":"content_block_stop","index":0}));
        assert_eq!(result, r#"{"PUBLIC_MARKER":"original-secret","n":12}"#);
        assert_eq!(state.restorations(), 1);
        let mut state = stream(DownstreamProtocol::Responses);
        let mut result = String::new();
        for fragment in [&raw[..split], &raw[split..]] {
            for value in apply(
                &mut state,
                json!({"type":"response.function_call_arguments.delta","item_id":"call-a","output_index":0,"delta":fragment}),
            ) {
                result.push_str(value["delta"].as_str().unwrap());
            }
        }
        let done = apply(
            &mut state,
            json!({"type":"response.function_call_arguments.done","item_id":"call-a","output_index":0,"arguments":raw}),
        );
        assert_eq!(done.len(), 1);
        assert_eq!(done[0]["arguments"], result);
        assert_eq!(state.restorations(), 1);
        let done = apply(
            &mut state,
            json!({"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"call-a","call_id":"call-id-a","name":"tool","arguments":raw}}),
        );
        assert_eq!(done[0]["item"]["arguments"], result);
        assert_eq!(state.restorations(), 1);
    }
}
#[test]
fn sensitive_content_stream_openai_array_parts_preserve_media_and_do_not_join_parts() {
    let mut state = stream(DownstreamProtocol::Openai);
    let media = json!({"type":"image_url","image_url":{"url":"PUBLIC_MARKER"}});
    let first = apply(
        &mut state,
        json!({"choices":[{"index":0,"delta":{"content":[{"type":"text","text":"PUBLIC_"}, media, {"type":"text","text":"MARKER"}]}}]}),
    );
    assert_eq!(first[0]["choices"][0]["delta"]["content"][1], media);
    state.finish_source(|| false).unwrap();
    assert_eq!(state.restorations(), 0);
    let mut state = stream(DownstreamProtocol::Openai);
    let first = apply(
        &mut state,
        json!({"choices":[{"index":0,"delta":{"content":[{"type":"text","text":"PUBLIC_MARKER"},media]}}]}),
    );
    assert_eq!(
        first[0]["choices"][0]["delta"]["content"][0]["text"],
        "original-secret"
    );
    assert_eq!(first[0]["choices"][0]["delta"]["content"][1], media);
    assert_eq!(state.restorations(), 1);
}
#[test]
fn sensitive_content_stream_declared_json_all_protocols_share_incremental_value_only_projection() {
    let raw = r#"{"PUBLIC_MARKER":"PUBLIC_MARKER"}"#;
    for protocol in [
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut state = stream(protocol);
        state.mode = JsonOutputMode::DeclaredJson;
        if protocol == DownstreamProtocol::Anthropic {
            apply(
                &mut state,
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            );
        }
        let mut output = String::new();
        for fragment in [&raw[..20], &raw[20..]] {
            let value = match protocol {
                DownstreamProtocol::Responses => response_delta("item-a", fragment),
                DownstreamProtocol::Anthropic => {
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":fragment}})
                }
                _ => gemini(0, json!([{"text":fragment}]), None),
            };
            for value in apply(&mut state, value) {
                let text = match protocol {
                    DownstreamProtocol::Responses => &value["delta"],
                    DownstreamProtocol::Anthropic => &value["delta"]["text"],
                    _ => &value["candidates"][0]["content"]["parts"][0]["text"],
                };
                output.push_str(text.as_str().unwrap());
            }
        }
        state.finish_source(|| false).unwrap();
        assert_eq!(output, r#"{"PUBLIC_MARKER":"original-secret"}"#);
        assert_eq!(state.restorations(), 1);
    }
}
#[test]
fn sensitive_content_stream_fragment_failure_poisoning_never_turns_into_successful_finish() {
    let map = request_map(&[("original-secret", "PUBLIC_MARKER")]);
    let mut text = TextFragments::default();
    text.push("PUBLIC_", &map, 1000, || false).unwrap();
    assert_eq!(
        text.push_bytes(&[0xff], &map, 1000, || false).unwrap_err(),
        StreamRestoreError::InvalidUtf8
    );
    assert_eq!(text.pending_bytes(), 0);
    assert_eq!(
        text.finish(&map, 1000, || false).unwrap_err(),
        StreamRestoreError::Inconsistent
    );
    let mut json = JsonFragments::new(true, 4096);
    assert!(
        json.push(r#"{"x":"PUBLIC_\z"}"#, &map, 1000, || false)
            .is_err()
    );
    assert_eq!(json.memory_usage(), 0);
    assert_eq!(
        json.finish(&map, 1000, || false).unwrap_err(),
        StreamRestoreError::Inconsistent
    );
    let mut json = JsonFragments::new(true, 4096);
    json.push("{}", &map, 1000, || false).unwrap();
    json.finish(&map, 1000, || false).unwrap();
    assert_eq!(json.finish(&map, 1000, || false).unwrap().text.expose(), "");
}

#[test]
fn sensitive_content_stream_gemini_thought_parts_do_not_disable_later_answers_at_reused_positions()
{
    let mut state = stream(DownstreamProtocol::Gemini);
    let thought =
        json!({"text":"PUBLIC_MARKER","thought":true,"thoughtSignature":"synthetic-signature"});
    let output = apply(&mut state, gemini(0, json!([thought]), None));
    assert_eq!(output[0]["candidates"][0]["content"]["parts"][0], thought);
    let output = apply(
        &mut state,
        gemini(0, json!([{"text":"PUBLIC_MARKER"}]), Some("STOP")),
    );
    assert_eq!(
        output[0]["candidates"][0]["content"]["parts"][0]["text"],
        "original-secret"
    );
    assert_eq!(state.restorations(), 1);
}
#[test]
fn sensitive_content_stream_tool_output_limit_covers_restored_and_escaped_native_and_fragmented_args()
 {
    let original = "\"".repeat(256);
    let map = Arc::new(request_map(&[(&original, "PUBLIC_MARKER")]));
    for protocol in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut state =
            SensitiveStreamRestorer::new(protocol, map.clone(), JsonOutputMode::Plain, limits());
        let arguments = json!({"name":"PUBLIC_MARKER".repeat(3000)});
        let value = match protocol {
            DownstreamProtocol::Openai => {
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":arguments.to_string()}}]}}]})
            }
            DownstreamProtocol::Responses => {
                json!({"type":"response.function_call_arguments.delta","item_id":"call-a","output_index":0,"delta":arguments.to_string()})
            }
            DownstreamProtocol::Anthropic => {
                apply(
                    &mut state,
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call-a","name":"tool","input":{}}}),
                );
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":arguments.to_string()}})
            }
            _ => gemini(
                0,
                json!([{"functionCall":{"name":"tool","args":arguments}}]),
                Some("STOP"),
            ),
        };
        assert!(state.process_event(event(value), || false).is_err());
        assert_eq!(state.buffered_bytes(), 0);
    }
}
