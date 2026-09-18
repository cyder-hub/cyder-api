use super::r103_channels::{APIS, native_response, verify_success_cell_with_delivery};
use super::*;
use cyder_domain::channel::ChannelApiId;

pub(super) const THOUGHT: &str = "private r103 plan";
pub(super) const ANSWER: &str = "baseline pong";

pub(super) fn advanced_response(channel: ChannelType, api: ChannelApiId) -> Value {
    let mut envelope = native_response(channel, api);
    let response = if channel == ChannelType::Clinepass {
        &mut envelope["data"]
    } else {
        &mut envelope
    };
    match api {
        ChannelApiId::ChatCompletions => {
            let reasoning_field = if channel == ChannelType::Clinepass {
                "reasoning"
            } else {
                "reasoning_content"
            };
            response["choices"][0]["message"][reasoning_field] = json!(THOUGHT);
            response["choices"][0]["finish_reason"] = json!("tool_calls");
            response["choices"][0]["message"]["tool_calls"] = json!([
                {"id":"call-r103-1","type":"function","function":{"name":"lookup","arguments":"{\"k\":1,\"business\":{\"data\":{\"success\":false}}}"}},
                {"id":"call-r103-2","type":"function","function":{"name":"lookup","arguments":"{\"k\":2}"}}
            ]);
        }
        ChannelApiId::Responses => {
            response["output"] = json!([
                {"id":"rs-r103","type":"reasoning","content":[{"type":"reasoning_text","text":THOUGHT}]},
                {"id":"msg-r103","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":ANSWER,"annotations":[]}]},
                {"id":"fc-r103-1","type":"function_call","call_id":"call-r103-1","name":"lookup","arguments":"{\"k\":1,\"business\":{\"data\":{\"success\":false}}}","status":"completed"},
                {"id":"fc-r103-2","type":"function_call","call_id":"call-r103-2","name":"lookup","arguments":"{\"k\":2}","status":"completed"}
            ]);
        }
        ChannelApiId::Messages => {
            response["stop_reason"] = json!("tool_use");
            response["content"] = json!([
                {"type":"thinking","thinking":THOUGHT},
                {"type":"text","text":ANSWER},
                {"type":"tool_use","id":"call-r103-1","name":"lookup","input":{"k":1,"business":{"data":{"success":false}}}},
                {"type":"tool_use","id":"call-r103-2","name":"lookup","input":{"k":2}}
            ]);
        }
        _ => unreachable!(),
    }
    envelope
}

pub(super) fn tools_request(protocol: DownstreamProtocol, mut request: Value) -> Value {
    let schema = json!({"type":"object","properties":{"k":{"type":"integer"},"business":{"type":"object"}},"required":["k"]});
    request["tools"] = match protocol {
        DownstreamProtocol::Openai => {
            json!([{"type":"function","function":{"name":"lookup","parameters":schema}}])
        }
        DownstreamProtocol::Responses => {
            json!([{"type":"function","name":"lookup","parameters":schema}])
        }
        DownstreamProtocol::Anthropic => json!([{"name":"lookup","input_schema":schema}]),
        DownstreamProtocol::Gemini => {
            json!([{"functionDeclarations":[{"name":"lookup","parameters":schema}]}])
        }
    };
    request
}

pub(super) fn assert_advanced_delivery(
    protocol: DownstreamProtocol,
    is_stream: bool,
    raw: &[u8],
    case: &str,
) {
    assert!(!is_stream);
    let body: Value = serde_json::from_slice(raw).unwrap();
    assert!(body.get("success").is_none());
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls = Vec::new();
    match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(body["choices"][0]["finish_reason"], "tool_calls", "{case}");
            let message = &body["choices"][0]["message"];
            text.push_str(message["content"].as_str().unwrap());
            reasoning.push_str(
                message["reasoning_content"]
                    .as_str()
                    .or_else(|| message["reasoning"].as_str())
                    .unwrap(),
            );
            for call in message["tool_calls"].as_array().unwrap() {
                calls.push((
                    call["id"].as_str().unwrap().to_string(),
                    serde_json::from_str::<Value>(call["function"]["arguments"].as_str().unwrap())
                        .unwrap(),
                ));
            }
        }
        DownstreamProtocol::Responses => {
            assert_eq!(body["status"], "completed", "{case}");
            for item in body["output"].as_array().unwrap() {
                match item["type"].as_str().unwrap() {
                    "message" => {
                        for part in item["content"].as_array().unwrap() {
                            text.push_str(part["text"].as_str().unwrap());
                        }
                    }
                    "reasoning" => {
                        for field in ["content", "summary"] {
                            for part in item[field].as_array().into_iter().flatten() {
                                reasoning.push_str(part["text"].as_str().unwrap());
                            }
                        }
                    }
                    "function_call" => calls.push((
                        item["call_id"].as_str().unwrap().to_string(),
                        serde_json::from_str::<Value>(item["arguments"].as_str().unwrap()).unwrap(),
                    )),
                    kind => panic!("{case}: unexpected item {kind}"),
                }
            }
        }
        DownstreamProtocol::Anthropic => {
            assert_eq!(body["stop_reason"], "tool_use", "{case}");
            for block in body["content"].as_array().unwrap() {
                match block["type"].as_str().unwrap() {
                    "text" => text.push_str(block["text"].as_str().unwrap()),
                    "thinking" => reasoning.push_str(block["thinking"].as_str().unwrap()),
                    "tool_use" => calls.push((
                        block["id"].as_str().unwrap().to_string(),
                        block["input"].clone(),
                    )),
                    kind => panic!("{case}: unexpected block {kind}"),
                }
            }
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(body["candidates"][0]["finishReason"], "STOP", "{case}");
            for part in body["candidates"][0]["content"]["parts"]
                .as_array()
                .unwrap()
            {
                if let Some(call) = part.get("functionCall") {
                    calls.push((
                        call["id"].as_str().unwrap().to_string(),
                        call["args"].clone(),
                    ));
                } else if part["thought"] == true {
                    reasoning.push_str(part["text"].as_str().unwrap());
                } else {
                    text.push_str(part["text"].as_str().unwrap());
                }
            }
        }
    }
    assert_eq!(text, ANSWER, "{case}: public answer exactly once");
    assert_eq!(
        reasoning, THOUGHT,
        "{case}: plaintext reasoning exactly once"
    );
    assert_eq!(
        calls,
        vec![
            (
                "call-r103-1".into(),
                json!({"k":1,"business":{"data":{"success":false}}})
            ),
            ("call-r103-2".into(), json!({"k":2})),
        ],
        "{case}: call IDs and opaque business arguments survive the full proxy"
    );
}

#[test]
fn r103_sixteen_non_stream_reasoning_and_two_tool_cells_preserve_financial_artifact_chain() {
    let mut cells = 0;
    for (channel, api, path) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            fixture.request.downstream =
                tools_request(fixture.protocol, fixture.request.downstream);
            fixture.non_stream.upstream_response = advanced_response(channel, api);
            let case = format!(
                "r103-advanced-{}-{}-{downstream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                let sent = verify_success_cell_with_delivery(
                    context,
                    channel,
                    api,
                    path,
                    fixture,
                    false,
                    case.clone(),
                    assert_advanced_delivery,
                )
                .await;
                assert_eq!(
                    sent["tools"].as_array().map(Vec::len),
                    Some(1),
                    "{case}: one requested function declaration"
                );
                let tool = &sent["tools"][0];
                let name = tool["name"]
                    .as_str()
                    .or_else(|| tool["function"]["name"].as_str());
                assert_eq!(name, Some("lookup"), "{case}");
                let schema = tool
                    .get("parameters")
                    .or_else(|| tool.get("input_schema"))
                    .or_else(|| tool["function"].get("parameters"))
                    .unwrap();
                assert_eq!(
                    schema,
                    &json!({"type":"object","properties":{"k":{"type":"integer"},"business":{"type":"object"}},"required":["k"]}),
                    "{case}: no business Schema cleanup"
                );
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}
