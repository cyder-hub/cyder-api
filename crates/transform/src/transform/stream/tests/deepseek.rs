use super::*;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use cyder_domain::usage::UsageProducerProfile;

fn known(usage: &cyder_domain::usage::UsageObservation, meter: UsageMeter) -> Option<i64> {
    match usage.meters().get(meter) {
        UsageValue::Known { quantity, .. } => Some(quantity.get()),
        _ => None,
    }
}

fn stream_fixture(api: ChannelApiId) -> Vec<SseEvent> {
    match api {
        ChannelApiId::ChatCompletions => vec![
            sse(json!({"id":"c-1","object":"chat.completion.chunk","created":0,"model":"deepseek-flash","choices":[{"index":0,"delta":{"role":"assistant","content":"hello"},"finish_reason":null}]}).to_string()),
            sse(json!({"id":"c-1","object":"chat.completion.chunk","created":0,"model":"deepseek-flash","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}).to_string()),
            sse(json!({"id":"c-1","object":"chat.completion.chunk","created":0,"model":"deepseek-flash","choices":[],"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40}}).to_string()),
            sse("[DONE]"),
        ],
        ChannelApiId::Responses => {
            let message = json!({"id":"msg-1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"hello","annotations":[]}]});
            let mut terminal = responses_response_value("completed", json!([message.clone()]), Value::Null, None);
            terminal["usage"] = json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40});
            vec![
                responses_event("response.created", Some(0), json!({"response":responses_response_value("in_progress", json!([]), Value::Null, None)})),
                responses_event("response.output_item.added", Some(1), json!({"output_index":0,"item":{"id":"msg-1","type":"message","role":"assistant","status":"in_progress","content":[]}})),
                responses_event("response.content_part.added", Some(2), json!({"item_id":"msg-1","output_index":0,"content_index":0,"part":{"type":"output_text","text":"","annotations":[]}})),
                responses_event("response.output_text.delta", Some(3), json!({"item_id":"msg-1","output_index":0,"content_index":0,"delta":"hello"})),
                responses_event("response.output_text.done", Some(4), json!({"item_id":"msg-1","output_index":0,"content_index":0,"text":"hello"})),
                responses_event("response.content_part.done", Some(5), json!({"item_id":"msg-1","output_index":0,"content_index":0,"part":{"type":"output_text","text":"hello","annotations":[]}})),
                responses_event("response.output_item.done", Some(6), json!({"output_index":0,"item":message})),
                responses_event("response.completed", Some(7), json!({"response":terminal})),
            ]
        }
        ChannelApiId::Messages => vec![
            anthropic_event("message_start", json!({"message":{"id":"m-1","type":"message","role":"assistant","content":[],"model":"deepseek-flash","usage":{"input_tokens":20,"cache_read_input_tokens":60,"output_tokens":0}}})),
            anthropic_event("content_block_start", json!({"index":0,"content_block":{"type":"text","text":""}})),
            anthropic_event("content_block_delta", json!({"index":0,"delta":{"type":"text_delta","text":"hello"}})),
            anthropic_event("content_block_stop", json!({"index":0})),
            anthropic_event("message_delta", json!({"delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":40}})),
            anthropic_event("message_stop", json!({})),
        ],
        _ => panic!("generation fixture only"),
    }
}

#[test]
fn deepseek_actual_stream_transformers_preserve_content_and_meter_identity_for_all_targets() {
    for api in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: api,
        };
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let mut transformer = StreamTransformer::new_for_channel_api(
                &crate::test_transform_context(),
                &identity,
                target,
                Some("public-model"),
            )
            .unwrap();
            let mut delivered = Vec::new();
            for frame in stream_fixture(api) {
                delivered.extend(
                    transformer
                        .transform_event(frame)
                        .unwrap_or_else(|failure| panic!("{api:?}->{target:?}: {failure:?}"))
                        .value
                        .events,
                );
            }
            transformer.validate_source_termination().unwrap();
            assert!(
                delivered.iter().any(|event| event.data.contains("hello")),
                "{api:?}->{target:?}"
            );
            let usage = take_usage(&mut transformer, true);
            assert_eq!(
                usage.profile(),
                UsageProducerProfile::for_channel_api(&identity).unwrap()
            );
            for (meter, expected) in [
                (UsageMeter::TokenUncachedInput, 20),
                (UsageMeter::TokenCacheRead, 60),
                (UsageMeter::TokenOutput, 40),
            ] {
                assert_eq!(
                    known(&usage, meter),
                    Some(expected),
                    "{api:?}->{target:?}: {meter:?}"
                );
            }
            assert!(
                !usage
                    .profile()
                    .is_meter_applicable(UsageMeter::TokenCacheWrite)
            );
            assert!(transformer.observe_usage_fact(true).unwrap().is_none());
        }
    }
}

#[test]
fn deepseek_responses_eof_before_terminal_preserves_dispatch_usage_without_success() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Openai,
        None,
    )
    .unwrap();
    let mut prefix = responses_response_value("in_progress", json!([]), Value::Null, None);
    prefix["usage"] =
        json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":10});
    transformer
        .transform_event(responses_event(
            "response.created",
            Some(0),
            json!({"response":responses_response_value("in_progress",json!([]),Value::Null,None)}),
        ))
        .unwrap();
    transformer
        .transform_event(responses_event(
            "response.in_progress",
            Some(1),
            json!({"response":prefix}),
        ))
        .unwrap();
    assert!(transformer.validate_source_termination().is_err());
    assert_eq!(transformer.source_termination(), None);
    let usage = take_usage(&mut transformer, true);
    assert_eq!(known(&usage, UsageMeter::TokenOutput), Some(10));
}

#[test]
fn deepseek_chat_requires_done_and_keeps_reported_usage_on_early_eof() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Openai,
        None,
    )
    .unwrap();
    let mut events = stream_fixture(ChannelApiId::ChatCompletions);
    let done = events.pop().unwrap();
    for event in events {
        transformer.transform_event(event).unwrap();
    }
    assert!(transformer.validate_source_termination().is_err());
    assert_eq!(transformer.source_termination(), None);
    assert_eq!(
        known(
            &take_usage(&mut transformer, false),
            UsageMeter::TokenOutput
        ),
        Some(40)
    );
    transformer.transform_event(done).unwrap();
    transformer.validate_source_termination().unwrap();
    assert_eq!(
        transformer.source_termination(),
        Some(SourceStreamTermination::Succeeded)
    );
}

#[test]
fn deepseek_native_stream_preserves_original_usage_frames_and_malformed_output_is_unknown() {
    for api in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: api,
        };
        let target = match api {
            ChannelApiId::ChatCompletions => DownstreamProtocol::Openai,
            ChannelApiId::Responses => DownstreamProtocol::Responses,
            _ => DownstreamProtocol::Anthropic,
        };
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            target,
            None,
        )
        .unwrap();
        for mut event in stream_fixture(api) {
            if event.data != "[DONE]" {
                let mut value: Value = serde_json::from_str(&event.data).unwrap();
                match api {
                    ChannelApiId::ChatCompletions if value.get("usage").is_some() => {
                        value["usage"]["completion_tokens"] = json!(-1)
                    }
                    ChannelApiId::Responses if value["type"] == "response.completed" => {
                        value["response"]["usage"]["output_tokens"] = json!(-1)
                    }
                    ChannelApiId::Messages if value["type"] == "message_delta" => {
                        value["usage"]["output_tokens"] = json!(-1)
                    }
                    _ => (),
                }
                event.data = value.to_string();
            }
            let original = event.clone();
            let delivered = transformer.transform_event(event).unwrap().value.events;
            assert_eq!(delivered, vec![original], "{api:?}");
        }
        transformer.validate_source_termination().unwrap();
        let observation = take_usage(&mut transformer, true);
        assert_eq!(known(&observation, UsageMeter::TokenOutput), None);
        assert_eq!(
            known(&observation, UsageMeter::TokenUncachedInput),
            Some(20)
        );
        assert_eq!(known(&observation, UsageMeter::TokenCacheRead), Some(60));
        assert!(
            observation
                .issues()
                .iter()
                .any(|issue| issue.reason == UsageIssueReason::MalformedValue)
        );
    }
}

#[test]
fn deepseek_midstream_error_is_a_delivery_failure_and_retains_reported_usage() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            target,
            None,
        )
        .unwrap();
        let mut frames = stream_fixture(ChannelApiId::ChatCompletions);
        frames.pop();
        for frame in frames {
            transformer.transform_event(frame).unwrap();
        }
        let error =
            sse(json!({"error":{"code":"server_error","message":"safe fixture"}}).to_string());
        assert!(transformer.transform_event(error).is_err());
        assert!(transformer.validate_source_termination().is_err());
        assert_eq!(
            transformer.source_termination(),
            Some(SourceStreamTermination::Failed)
        );
        assert_eq!(
            known(&take_usage(&mut transformer, true), UsageMeter::TokenOutput),
            Some(40)
        );
        assert!(transformer.transform_event(sse("[DONE]")).is_err());
    }
}

fn custom_fixture() -> Vec<SseEvent> {
    let done = json!({"type":"custom_tool_call","id":"ct-1","call_id":"patch-1","name":"apply_patch","input":"*** Begin Patch\n*** End Patch"});
    let mut terminal =
        responses_response_value("completed", json!([done.clone()]), Value::Null, None);
    terminal["usage"] =
        json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40});
    vec![
        responses_event(
            "response.created",
            Some(0),
            json!({"response":responses_response_value("in_progress",json!([]),Value::Null,None)}),
        ),
        responses_event(
            "response.output_item.added",
            Some(1),
            json!({"output_index":0,"item":{"type":"custom_tool_call","id":"ct-1","call_id":"patch-1","name":"apply_patch","input":""}}),
        ),
        responses_event(
            "response.custom_tool_call_input.delta",
            Some(2),
            json!({"output_index":0,"item_id":"ct-1","delta":"*** Begin Patch\n"}),
        ),
        responses_event(
            "response.custom_tool_call_input.delta",
            Some(3),
            json!({"output_index":0,"item_id":"ct-1","delta":"*** End Patch"}),
        ),
        responses_event(
            "response.custom_tool_call_input.done",
            Some(4),
            json!({"output_index":0,"item_id":"ct-1","input":"*** Begin Patch\n*** End Patch"}),
        ),
        responses_event(
            "response.output_item.done",
            Some(5),
            json!({"output_index":0,"item":done}),
        ),
        responses_event("response.completed", Some(6), json!({"response":terminal})),
    ]
}

#[test]
fn deepseek_native_custom_stream_preserves_raw_frames_and_usage_without_function_conversion() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Responses,
        None,
    )
    .unwrap();
    let mut meaningful = false;
    for event in custom_fixture() {
        let original = event.clone();
        let delivered = transformer.transform_event(event).unwrap().value;
        meaningful |= delivered.meaningful_output_observed;
        assert_eq!(delivered.events, vec![original]);
    }
    assert!(meaningful);
    transformer.validate_source_termination().unwrap();
    assert_eq!(
        transformer.source_termination(),
        Some(SourceStreamTermination::Succeeded)
    );
    let usage = take_usage(&mut transformer, true);
    assert_eq!(known(&usage, UsageMeter::TokenOutput), Some(40));
    assert_eq!(known(&usage, UsageMeter::TokenUncachedInput), Some(20));
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            target,
            None,
        )
        .unwrap();
        let mut events = custom_fixture().into_iter();
        transformer.transform_event(events.next().unwrap()).unwrap();
        let failure = transformer
            .transform_event(events.next().unwrap())
            .unwrap_err();
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    }
}

#[test]
fn deepseek_custom_stream_rejects_wrong_ids_regressions_repeated_done_and_inconsistent_input() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    for (position, key, bad) in [
        (2, "item_id", json!("wrong")),
        (2, "sequence_number", json!(1)),
        (4, "input", json!("wrong")),
    ] {
        let mut events = custom_fixture();
        let mut value: Value = serde_json::from_str(&events[position].data).unwrap();
        value[key] = bad;
        events[position].data = value.to_string();
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            DownstreamProtocol::Responses,
            None,
        )
        .unwrap();
        for event in events.drain(..position) {
            transformer.transform_event(event).unwrap();
        }
        assert!(transformer.transform_event(events.remove(0)).is_err());
        assert!(transformer.validate_source_termination().is_err());
    }
    for position in [4, 5] {
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            DownstreamProtocol::Responses,
            None,
        )
        .unwrap();
        let events = custom_fixture();
        for event in events.iter().take(position + 1) {
            transformer.transform_event(event.clone()).unwrap();
        }
        let mut repeated: Value = serde_json::from_str(&events[position].data).unwrap();
        repeated["sequence_number"] = json!(position + 1);
        assert!(
            transformer
                .transform_event(sse(repeated.to_string()))
                .is_err()
        );
    }
}

fn reasoning_tool_fixture(api: ChannelApiId) -> Vec<SseEvent> {
    match api {
        ChannelApiId::ChatCompletions => {
            let mut frames = vec![sse(json!({"id":"c-1","object":"chat.completion.chunk","created":0,"model":"deepseek-flash","choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"plan"},"finish_reason":null}]}).to_string())];
            frames.push(stream_fixture(api)[0].clone());
            for index in 0..2 {
                frames.push(sse(json!({"id":"c-1","object":"chat.completion.chunk","created":0,"model":"deepseek-flash","choices":[{"index":0,"delta":{"tool_calls":[{"index":index,"id":format!("call-{}",index+1),"type":"function","function":{"name":"lookup","arguments":"{\"k\":"}}]},"finish_reason":null}]}).to_string()));
                frames.push(sse(json!({"id":"c-1","object":"chat.completion.chunk","created":0,"model":"deepseek-flash","choices":[{"index":0,"delta":{"tool_calls":[{"index":index,"function":{"arguments":"1}"}}]},"finish_reason":null}]}).to_string()));
            }
            let mut tail = stream_fixture(api);
            let mut stop: Value = serde_json::from_str(&tail[1].data).unwrap();
            stop["choices"][0]["finish_reason"] = json!("tool_calls");
            tail[1].data = stop.to_string();
            frames.extend(tail.into_iter().skip(1));
            frames
        }
        ChannelApiId::Messages => {
            let mut frames = vec![stream_fixture(api)[0].clone()];
            frames.extend([
                anthropic_event(
                    "content_block_start",
                    json!({"index":0,"content_block":{"type":"thinking","thinking":""}}),
                ),
                anthropic_event(
                    "content_block_delta",
                    json!({"index":0,"delta":{"type":"thinking_delta","thinking":"plan"}}),
                ),
                anthropic_event("content_block_stop", json!({"index":0})),
                anthropic_event(
                    "content_block_start",
                    json!({"index":1,"content_block":{"type":"text","text":""}}),
                ),
                anthropic_event(
                    "content_block_delta",
                    json!({"index":1,"delta":{"type":"text_delta","text":"hello"}}),
                ),
                anthropic_event("content_block_stop", json!({"index":1})),
            ]);
            for index in 0..2 {
                frames.extend([
                anthropic_event("content_block_start",json!({"index":index+2,"content_block":{"type":"tool_use","id":format!("call-{}",index+1),"name":"lookup","input":{}}})),
                anthropic_event("content_block_delta",json!({"index":index+2,"delta":{"type":"input_json_delta","partial_json":"{\"k\":1}"}})),
                anthropic_event("content_block_stop",json!({"index":index+2})),
            ]);
            }
            frames.push(anthropic_event("message_delta",json!({"delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":40}})));
            frames.push(anthropic_event("message_stop", json!({})));
            frames
        }
        ChannelApiId::Responses => {
            let reasoning = json!({"id":"rs-1","type":"reasoning","content":[{"type":"reasoning_text","text":"plan"}]});
            let mut frames = vec![stream_fixture(api)[0].clone()];
            frames.extend([
                responses_event("response.output_item.added",None,json!({"output_index":0,"item":{"id":"rs-1","type":"reasoning","content":[]}})),
                responses_event("response.content_part.added",None,json!({"item_id":"rs-1","output_index":0,"content_index":0,"part":{"type":"reasoning_text","text":""}})),
                responses_event("response.reasoning_text.delta",None,json!({"item_id":"rs-1","output_index":0,"content_index":0,"delta":"plan"})),
                responses_event("response.reasoning_text.done",None,json!({"item_id":"rs-1","output_index":0,"content_index":0,"text":"plan"})),
                responses_event("response.content_part.done",None,json!({"item_id":"rs-1","output_index":0,"content_index":0,"part":{"type":"reasoning_text","text":"plan"}})),
                responses_event("response.output_item.done",None,json!({"output_index":0,"item":reasoning.clone()})),
            ]);
            let base = stream_fixture(api);
            for event in base.iter().skip(1).take(6) {
                let mut body: Value = serde_json::from_str(&event.data).unwrap();
                body["output_index"] = json!(1);
                frames.push(sse(body.to_string()));
            }
            let mut output = vec![
                reasoning,
                json!({"id":"msg-1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"hello","annotations":[]}]}),
            ];
            for index in 0..2 {
                let call = json!({"type":"function_call","id":format!("fc-{}",index+1),"call_id":format!("call-{}",index+1),"name":"lookup","arguments":"{\"k\":1}","status":"completed"});
                let mut start = call.clone();
                start["arguments"] = json!("");
                start["status"] = json!("in_progress");
                frames.extend([
                    responses_event("response.output_item.added",None,json!({"output_index":index+2,"item":start})),
                    responses_event("response.function_call_arguments.delta",None,json!({"output_index":index+2,"item_id":format!("fc-{}",index+1),"delta":"{\"k\":1}"})),
                    responses_event("response.function_call_arguments.done",None,json!({"output_index":index+2,"item_id":format!("fc-{}",index+1),"call_id":format!("call-{}",index+1),"arguments":"{\"k\":1}"})),
                    responses_event("response.output_item.done",None,json!({"output_index":index+2,"item":call.clone()})),
                ]);
                output.push(call);
            }
            let mut terminal =
                responses_response_value("completed", json!(output), Value::Null, None);
            terminal["usage"] = json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40});
            frames.push(responses_event(
                "response.completed",
                None,
                json!({"response":terminal}),
            ));
            for (sequence, event) in frames.iter_mut().enumerate() {
                let mut body: Value = serde_json::from_str(&event.data).unwrap();
                body["sequence_number"] = json!(sequence);
                event.data = body.to_string();
            }
            frames
        }
        _ => panic!("generation fixture"),
    }
}

fn delivered_semantics(
    events: &[SseEvent],
    target: DownstreamProtocol,
) -> (String, String, std::collections::BTreeSet<String>) {
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut ids = std::collections::BTreeSet::new();
    for event in events.iter().filter(|event| event.data != "[DONE]") {
        let body: Value = serde_json::from_str(&event.data).unwrap();
        match target {
            DownstreamProtocol::Openai => {
                for choice in body["choices"].as_array().into_iter().flatten() {
                    let delta = &choice["delta"];
                    text.push_str(delta["content"].as_str().unwrap_or(""));
                    reasoning.push_str(delta["reasoning_content"].as_str().unwrap_or(""));
                    for call in delta["tool_calls"].as_array().into_iter().flatten() {
                        if let Some(id) = call["id"].as_str() {
                            ids.insert(id.to_owned());
                        }
                    }
                }
            }
            DownstreamProtocol::Responses => {
                let kind = body["type"].as_str().unwrap_or("");
                if kind == "response.output_text.delta" {
                    text.push_str(body["delta"].as_str().unwrap());
                }
                if matches!(
                    kind,
                    "response.reasoning_text.delta" | "response.reasoning_summary_text.delta"
                ) {
                    reasoning.push_str(body["delta"].as_str().unwrap());
                }
                if kind == "response.output_item.added" && body["item"]["type"] == "function_call" {
                    ids.insert(body["item"]["call_id"].as_str().unwrap().to_owned());
                }
            }
            DownstreamProtocol::Anthropic => {
                if body["type"] == "content_block_delta" {
                    text.push_str(body["delta"]["text"].as_str().unwrap_or(""));
                    reasoning.push_str(body["delta"]["thinking"].as_str().unwrap_or(""));
                }
                if body["type"] == "content_block_start"
                    && body["content_block"]["type"] == "tool_use"
                {
                    ids.insert(body["content_block"]["id"].as_str().unwrap().to_owned());
                }
            }
            DownstreamProtocol::Gemini => {
                for candidate in body["candidates"].as_array().into_iter().flatten() {
                    for part in candidate["content"]["parts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        if let Some(value) = part["text"].as_str() {
                            if part["thought"] == true {
                                reasoning.push_str(value);
                            } else {
                                text.push_str(value);
                            }
                        }
                        if let Some(id) = part["functionCall"]["id"].as_str() {
                            ids.insert(id.to_owned());
                        }
                    }
                }
            }
        }
    }
    (text, reasoning, ids)
}

#[test]
fn deepseek_stream_reasoning_and_two_function_calls_keep_ids_and_text_once_for_each_target() {
    for api in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: api,
        };
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let mut transformer = StreamTransformer::new_for_channel_api(
                &crate::test_transform_context(),
                &identity,
                target,
                None,
            )
            .unwrap();
            let mut delivered = Vec::new();
            for (index, event) in reasoning_tool_fixture(api).into_iter().enumerate() {
                delivered.extend(
                    transformer
                        .transform_event(event)
                        .unwrap_or_else(|failure| {
                            panic!("{api:?}->{target:?} frame {index}: {failure:?}")
                        })
                        .value
                        .events,
                );
            }
            transformer.validate_source_termination().unwrap();
            let (text, reasoning, ids) = delivered_semantics(&delivered, target);
            assert_eq!(text, "hello", "{api:?}->{target:?}");
            assert_eq!(reasoning, "plan", "{api:?}->{target:?}");
            assert_eq!(
                ids,
                ["call-1".to_owned(), "call-2".to_owned()]
                    .into_iter()
                    .collect(),
                "{api:?}->{target:?}"
            );
            assert_eq!(
                known(&take_usage(&mut transformer, true), UsageMeter::TokenOutput),
                Some(40)
            );
        }
    }
}

#[test]
fn deepseek_chat_rejects_bare_done_and_frames_after_a_valid_done() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Openai,
        None,
    )
    .unwrap();
    assert!(transformer.transform_event(sse("[DONE]")).is_err());
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Openai,
        None,
    )
    .unwrap();
    for event in stream_fixture(identity.api_id) {
        transformer.transform_event(event).unwrap();
    }
    assert!(
        transformer
            .transform_event(stream_fixture(identity.api_id)[0].clone())
            .is_err()
    );
    assert_eq!(
        known(&take_usage(&mut transformer, true), UsageMeter::TokenOutput),
        Some(40)
    );
}

#[test]
fn deepseek_unsigned_thinking_is_scoped_and_opaque_stream_state_never_changes_protocol_identity() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    let frames = reasoning_tool_fixture(identity.api_id);
    let mut old = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    );
    for frame in frames.iter().take(3) {
        old.transform_event(frame.clone()).unwrap();
    }
    assert_eq!(
        old.transform_event(frames[3].clone())
            .unwrap_err()
            .reason_code,
        TransformReasonCode::InvalidProtocolShape
    );
    let signature = anthropic_event(
        "content_block_delta",
        json!({"index":0,"delta":{"type":"signature_delta","signature":"OPAQUE_DEEPSEEK_STATE"}}),
    );
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            target,
            None,
        )
        .unwrap();
        for frame in frames.iter().take(3) {
            transformer.transform_event(frame.clone()).unwrap();
        }
        let failure = transformer.transform_event(signature.clone()).unwrap_err();
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
        assert!(!format!("{failure:?}").contains("OPAQUE_DEEPSEEK_STATE"));
        assert!(transformer.validate_source_termination().is_err());
    }
    let mut native = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Anthropic,
        None,
    )
    .unwrap();
    for frame in frames.iter().take(3) {
        native.transform_event(frame.clone()).unwrap();
    }
    assert_eq!(
        native
            .transform_event(signature.clone())
            .unwrap()
            .value
            .events,
        vec![signature]
    );
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            target,
            None,
        )
        .unwrap();
        transformer
            .transform_event(stream_fixture(identity.api_id)[0].clone())
            .unwrap();
        let opaque = responses_event(
            "response.output_item.added",
            Some(1),
            json!({"output_index":0,"item":{"type":"reasoning","id":"rs-1","content":[],"encrypted_content":"OPAQUE_ENCRYPTED_STATE"}}),
        );
        let failure = transformer.transform_event(opaque).unwrap_err();
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
        assert!(!format!("{failure:?}").contains("OPAQUE_ENCRYPTED_STATE"));
    }
}

#[test]
fn deepseek_responses_named_sse_type_mismatch_is_rejected() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Responses,
        None,
    )
    .unwrap();
    let mut event = stream_fixture(identity.api_id)[0].clone();
    event.event = Some("response.failed".into());
    assert_eq!(
        transformer.transform_event(event).unwrap_err().reason_code,
        TransformReasonCode::StreamEventTypeMismatch
    );
}

#[test]
fn deepseek_stream_and_nonstream_observations_match_and_interrupted_messages_remain_nonfinal() {
    use cyder_domain::usage::{UsageFact, UsageFinality};
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            DownstreamProtocol::Openai,
            None,
        )
        .unwrap();
        let events = stream_fixture(api_id);
        for event in events {
            transformer.transform_event(event).unwrap();
        }
        let streamed = take_usage(&mut transformer, true);
        let usage = match api_id {
            ChannelApiId::ChatCompletions => {
                json!({"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40})
            }
            ChannelApiId::Responses => {
                json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40})
            }
            _ => json!({"input_tokens":20,"cache_read_input_tokens":60,"output_tokens":40}),
        };
        let observed = crate::observe_channel_generation_usage_bytes(
            &serde_json::to_vec(&json!({"usage":usage})).unwrap(),
            &identity,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(streamed, observed, "{api_id:?}");
    }
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Openai,
        None,
    )
    .unwrap();
    for event in stream_fixture(identity.api_id).into_iter().take(3) {
        transformer.transform_event(event).unwrap();
    }
    assert!(transformer.validate_source_termination().is_err());
    let observation = take_usage(&mut transformer, true);
    assert_eq!(
        known(&observation, UsageMeter::TokenUncachedInput),
        Some(20)
    );
    assert_eq!(known(&observation, UsageMeter::TokenOutput), Some(0));
    let frozen = UsageFact::freeze(observation, UsageFinality::NonFinal).unwrap();
    assert_eq!(frozen.fact.finality(), UsageFinality::NonFinal);
}

#[test]
fn deepseek_responses_incomplete_and_failed_terminal_usage_is_observed_without_done() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    for failed in [false, true] {
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let mut transformer = StreamTransformer::new_for_channel_api(
                &crate::test_transform_context(),
                &identity,
                target,
                None,
            )
            .unwrap();
            let mut frames = stream_fixture(identity.api_id);
            let mut terminal: Value = serde_json::from_str(&frames.pop().unwrap().data).unwrap();
            terminal["type"] = json!(if failed {
                "response.failed"
            } else {
                "response.incomplete"
            });
            terminal["response"]["status"] = json!(if failed { "failed" } else { "incomplete" });
            if failed {
                terminal["response"]["error"] =
                    json!({"code":"server_error","message":"safe fixture"});
            } else {
                terminal["response"]["incomplete_details"] = json!({"reason":"max_output_tokens"});
            }
            for event in frames {
                transformer.transform_event(event).unwrap();
            }
            let result = transformer.transform_event(sse(terminal.to_string()));
            if failed && target != DownstreamProtocol::Responses {
                assert!(result.is_err());
                assert!(transformer.validate_source_termination().is_err());
            } else {
                result.unwrap();
                transformer.validate_source_termination().unwrap();
            }
            assert_eq!(
                transformer.source_termination(),
                Some(if failed {
                    SourceStreamTermination::Failed
                } else {
                    SourceStreamTermination::Succeeded
                })
            );
            assert_eq!(
                known(&take_usage(&mut transformer, true), UsageMeter::TokenOutput),
                Some(40)
            );
        }
    }
}

#[test]
fn deepseek_custom_stream_limits_input_and_rejects_missing_or_mismatched_terminal_calls() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Responses,
        None,
    )
    .unwrap();
    for event in custom_fixture().into_iter().take(2) {
        transformer.transform_event(event).unwrap();
    }
    let excessive =
        "x".repeat(crate::transform::stream::session::MAX_STREAM_TOOL_ARGUMENT_BYTES + 1);
    assert!(
        transformer
            .transform_event(responses_event(
                "response.custom_tool_call_input.delta",
                Some(2),
                json!({"output_index":0,"item_id":"ct-1","delta":excessive})
            ))
            .is_err()
    );
    for missing in [false, true] {
        let mut transformer = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            DownstreamProtocol::Responses,
            None,
        )
        .unwrap();
        let mut frames = custom_fixture();
        let mut terminal: Value = serde_json::from_str(&frames.pop().unwrap().data).unwrap();
        for frame in frames {
            transformer.transform_event(frame).unwrap();
        }
        if missing {
            terminal["response"]["output"] = json!([]);
        } else {
            terminal["response"]["output"][0]["input"] = json!("changed input");
        }
        assert!(
            transformer
                .transform_event(sse(terminal.to_string()))
                .is_err()
        );
        assert_eq!(
            known(&take_usage(&mut transformer, true), UsageMeter::TokenOutput),
            Some(40)
        );
    }
    let mut transformer = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Responses,
        None,
    )
    .unwrap();
    for event in custom_fixture().into_iter().take(3) {
        transformer.transform_event(event).unwrap();
    }
    let mut response = responses_response_value(
        "failed",
        json!([]),
        json!({"code":"server_error","message":"safe fixture"}),
        None,
    );
    response["usage"] =
        json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":3});
    transformer
        .transform_event(responses_event(
            "response.failed",
            Some(3),
            json!({"response":response}),
        ))
        .unwrap();
    assert_eq!(
        transformer.source_termination(),
        Some(SourceStreamTermination::Failed)
    );
    assert_eq!(
        known(&take_usage(&mut transformer, true), UsageMeter::TokenOutput),
        Some(3)
    );
}

#[test]
fn deepseek_chat_and_messages_thinking_text_and_two_tools_survive_complete_responses_snapshot() {
    for api_id in [ChannelApiId::ChatCompletions, ChannelApiId::Messages] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        let mut stream = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            DownstreamProtocol::Responses,
            None,
        )
        .unwrap();
        let mut delivered = Vec::new();
        for frame in reasoning_tool_fixture(identity.api_id) {
            delivered.extend(stream.transform_event(frame).unwrap().value.events);
        }
        stream.validate_source_termination().unwrap();
        assert!(
            delivered.iter().all(|frame| frame.data != "[DONE]"),
            "Responses delivery uses formal terminal events"
        );
        let frames = delivered
            .iter()
            .filter_map(|frame| serde_json::from_str::<Value>(&frame.data).ok())
            .collect::<Vec<_>>();
        let finals = frames
            .iter()
            .filter(|frame| frame["type"] == "response.completed")
            .collect::<Vec<_>>();
        assert_eq!(finals.len(), 1);
        let output = finals[0]["response"]["output"].as_array().unwrap();
        assert_eq!(output.len(), 4);
        let reasoning_deltas = frames
            .iter()
            .filter(|frame| frame["type"] == "response.reasoning_summary_text.delta")
            .collect::<Vec<_>>();
        assert!(!reasoning_deltas.is_empty());
        for delta in reasoning_deltas {
            assert_eq!(delta["summary_index"], 0);
            assert!(frames.iter().any(|done| done["type"]
                == "response.reasoning_summary_part.done"
                && done["item_id"] == delta["item_id"]
                && done["output_index"] == delta["output_index"]
                && done["summary_index"] == delta["summary_index"]));
        }
        assert_eq!(
            output
                .iter()
                .filter(|item| item["type"] == "reasoning" && item["summary"][0]["text"] == "plan")
                .count(),
            1
        );
        assert_eq!(
            output
                .iter()
                .filter(|item| item["type"] == "message" && item["content"][0]["text"] == "hello")
                .count(),
            1
        );
        for id in ["call-1", "call-2"] {
            let calls = output
                .iter()
                .filter(|item| item["type"] == "function_call" && item["call_id"] == id)
                .collect::<Vec<_>>();
            assert_eq!(calls.len(), 1);
            assert_eq!(
                serde_json::from_str::<Value>(calls[0]["arguments"].as_str().unwrap()).unwrap(),
                json!({"k":1})
            );
        }
        for (index, item) in output.iter().enumerate() {
            for kind in ["response.output_item.added", "response.output_item.done"] {
                assert_eq!(
                    frames
                        .iter()
                        .filter(|frame| frame["type"] == kind
                            && frame["output_index"] == index
                            && frame["item"]["id"] == item["id"])
                        .count(),
                    1
                );
            }
        }
    }
}

#[test]
fn deepseek_messages_preserves_multiple_thinking_items_and_text_part_lifecycles() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    // Mix block kinds so source block indices cannot be mistaken for content
    // indices or output-item indices. Exercise initial text as well as deltas.
    for initial_text in [false, true] {
        let mut stream = StreamTransformer::new_for_channel_api(
            &crate::test_transform_context(),
            &identity,
            DownstreamProtocol::Responses,
            None,
        )
        .unwrap();
        let fixture = stream_fixture(ChannelApiId::Messages);
        let mut frames = vec![fixture[0].clone()];
        for (index, kind, text) in [
            (0, "thinking", "first thought"),
            (1, "text", "hello"),
            (2, "thinking", "second thought"),
            (3, "text", "world"),
        ] {
            let field = if kind == "thinking" {
                "thinking"
            } else {
                "text"
            };
            let mut block = json!({"type":kind});
            block[field] = json!(if initial_text { text } else { "" });
            frames.push(anthropic_event(
                "content_block_start",
                json!({"index":index,"content_block":block}),
            ));
            if !initial_text {
                let mut delta = json!({"type":format!("{field}_delta")});
                delta[field] = json!(text);
                frames.push(anthropic_event(
                    "content_block_delta",
                    json!({"index":index,"delta":delta}),
                ));
            }
            frames.push(anthropic_event(
                "content_block_stop",
                json!({"index":index}),
            ));
        }
        frames.extend(fixture[4..].iter().cloned());
        let mut delivered = Vec::new();
        for frame in frames {
            delivered.extend(stream.transform_event(frame).unwrap().value.events);
        }
        stream.validate_source_termination().unwrap();
        let frames = delivered
            .iter()
            .map(|event| serde_json::from_str::<Value>(&event.data).unwrap())
            .collect::<Vec<_>>();
        let final_frame = frames
            .iter()
            .find(|frame| frame["type"] == "response.completed")
            .unwrap();
        let output = final_frame["response"]["output"].as_array().unwrap();
        assert_eq!(output.len(), 3);
        let message = &output[0];
        assert_eq!(message["type"], "message");
        assert_eq!(message["content"].as_array().unwrap().len(), 2);
        for (content_index, text) in [(0, "hello"), (1, "world")] {
            assert_eq!(message["content"][content_index]["text"], text);
            for kind in [
                "response.content_part.added",
                "response.content_part.done",
                "response.output_text.delta",
            ] {
                let parts = frames
                    .iter()
                    .filter(|frame| {
                        frame["type"] == kind && frame["content_index"] == content_index
                    })
                    .collect::<Vec<_>>();
                assert_eq!(parts.len(), 1, "{kind}: {frames:?}");
                assert_eq!(parts[0]["item_id"], message["id"]);
                assert_eq!(parts[0]["output_index"], 0);
                if kind == "response.content_part.done" {
                    assert_eq!(parts[0]["part"]["text"], text);
                } else if kind == "response.output_text.delta" {
                    assert_eq!(parts[0]["delta"], text);
                }
            }
        }
        for (output_index, text) in [(1, "first thought"), (2, "second thought")] {
            let item = &output[output_index];
            assert_eq!(item["type"], "reasoning");
            assert_eq!(
                item["summary"],
                json!([{"type":"summary_text","text":text}])
            );
            for kind in [
                "response.output_item.added",
                "response.output_item.done",
                "response.reasoning_summary_text.delta",
                "response.reasoning_summary_part.done",
            ] {
                let matching = frames
                    .iter()
                    .filter(|frame| frame["type"] == kind && frame["output_index"] == output_index)
                    .collect::<Vec<_>>();
                assert_eq!(matching.len(), 1, "{kind}: {frames:?}");
                let frame = matching[0];
                if kind.starts_with("response.output_item") {
                    assert_eq!(frame["item"]["id"], item["id"]);
                } else {
                    assert_eq!(frame["item_id"], item["id"]);
                    assert_eq!(frame["summary_index"], 0);
                }
            }
        }
    }
}

#[test]
fn deepseek_responses_thinking_text_and_two_tools_use_distinct_anthropic_blocks() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let mut stream = StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity,
        DownstreamProtocol::Anthropic,
        None,
    )
    .unwrap();
    let mut delivered = Vec::new();
    for frame in reasoning_tool_fixture(identity.api_id) {
        delivered.extend(stream.transform_event(frame).unwrap().value.events);
    }
    stream.validate_source_termination().unwrap();
    let frames = delivered
        .iter()
        .map(|frame| serde_json::from_str::<Value>(&frame.data).unwrap())
        .collect::<Vec<_>>();
    let starts = frames
        .iter()
        .filter(|frame| frame["type"] == "content_block_start")
        .collect::<Vec<_>>();
    assert_eq!(starts.len(), 4);
    for (index, kind) in ["thinking", "text", "tool_use", "tool_use"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(starts[index]["index"], index);
        assert_eq!(starts[index]["content_block"]["type"], kind);
        assert_eq!(
            frames
                .iter()
                .filter(|frame| frame["type"] == "content_block_stop" && frame["index"] == index)
                .count(),
            1
        );
    }
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame["type"] == "message_stop")
            .count(),
        1
    );
}
