use super::r103_advanced::{
    ANSWER, THOUGHT, advanced_response, assert_advanced_delivery, tools_request,
};
use super::r103_channels::{APIS, native_stream_events, verify_success_cell_with_delivery};
use super::*;
use cyder_domain::channel::ChannelApiId;
use std::collections::BTreeMap;

fn event(data: Value) -> GoldenEvent {
    GoldenEvent {
        event: data["type"].as_str().map(str::to_string),
        data,
    }
}

fn advanced_stream(channel: ChannelType, api: ChannelApiId) -> Vec<GoldenEvent> {
    let envelope = advanced_response(channel, api);
    let response = if channel == ChannelType::Clinepass {
        &envelope["data"]
    } else {
        &envelope
    };
    match api {
        ChannelApiId::ChatCompletions => {
            let frame = |delta: Value, finish: Value| GoldenEvent {
                event: None,
                data: json!({"id":"c-r103","object":"chat.completion.chunk","created":0,"model":"upstream-model","choices":[{"index":0,"delta":delta,"finish_reason":finish}]}),
            };
            let reasoning_field = if channel == ChannelType::Clinepass {
                "reasoning"
            } else {
                "reasoning_content"
            };
            let mut thought = json!({"role":"assistant"});
            thought[reasoning_field] = json!(THOUGHT);
            let mut frames = vec![
                frame(thought, Value::Null),
                frame(json!({"content":ANSWER}), Value::Null),
            ];
            for (index, call) in response["choices"][0]["message"]["tool_calls"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                frames.push(frame(json!({"tool_calls":[{"index":index,"id":call["id"],"type":"function","function":{"name":"lookup","arguments":call["function"]["arguments"]}}]}), Value::Null));
            }
            frames.push(frame(json!({}), json!("tool_calls")));
            frames.push(GoldenEvent { event: None, data: json!({"id":"c-r103","object":"chat.completion.chunk","created":0,"model":"upstream-model","choices":[],"usage":response["usage"]}) });
            frames.push(GoldenEvent {
                event: None,
                data: json!("[DONE]"),
            });
            frames
        }
        ChannelApiId::Messages => {
            let mut frames = vec![native_stream_events(api)[0].clone()];
            for (index, block) in response["content"].as_array().unwrap().iter().enumerate() {
                let (start, delta) = match block["type"].as_str().unwrap() {
                    "thinking" => (
                        json!({"type":"thinking","thinking":""}),
                        json!({"type":"thinking_delta","thinking":block["thinking"]}),
                    ),
                    "text" => (
                        json!({"type":"text","text":""}),
                        json!({"type":"text_delta","text":block["text"]}),
                    ),
                    "tool_use" => (
                        json!({"type":"tool_use","id":block["id"],"name":block["name"],"input":{}}),
                        json!({"type":"input_json_delta","partial_json":block["input"].to_string()}),
                    ),
                    _ => unreachable!(),
                };
                frames.push(event(
                    json!({"type":"content_block_start","index":index,"content_block":start}),
                ));
                frames.push(event(
                    json!({"type":"content_block_delta","index":index,"delta":delta}),
                ));
                frames.push(event(json!({"type":"content_block_stop","index":index})));
            }
            frames.push(event(json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":7}})));
            frames.push(event(json!({"type":"message_stop"})));
            frames
        }
        ChannelApiId::Responses => {
            let mut frames = vec![native_stream_events(api)[0].clone()];
            for (index, item) in response["output"].as_array().unwrap().iter().enumerate() {
                let mut start = item.clone();
                start["status"] = json!("in_progress");
                if item["type"] == "function_call" {
                    start["arguments"] = json!("");
                } else {
                    start["content"] = json!([]);
                }
                frames.push(event(
                    json!({"type":"response.output_item.added","output_index":index,"item":start}),
                ));
                if item["type"] == "function_call" {
                    frames.push(event(json!({"type":"response.function_call_arguments.delta","output_index":index,"item_id":item["id"],"delta":item["arguments"]})));
                    frames.push(event(json!({"type":"response.function_call_arguments.done","output_index":index,"item_id":item["id"],"call_id":item["call_id"],"arguments":item["arguments"]})));
                } else {
                    let part = &item["content"][0];
                    let mut empty = part.clone();
                    empty["text"] = json!("");
                    let prefix = if item["type"] == "reasoning" {
                        "response.reasoning_text"
                    } else {
                        "response.output_text"
                    };
                    frames.push(event(json!({"type":"response.content_part.added","output_index":index,"item_id":item["id"],"content_index":0,"part":empty})));
                    frames.push(event(json!({"type":format!("{prefix}.delta"),"output_index":index,"item_id":item["id"],"content_index":0,"delta":part["text"]})));
                    frames.push(event(json!({"type":format!("{prefix}.done"),"output_index":index,"item_id":item["id"],"content_index":0,"text":part["text"]})));
                    frames.push(event(json!({"type":"response.content_part.done","output_index":index,"item_id":item["id"],"content_index":0,"part":part})));
                }
                frames.push(event(
                    json!({"type":"response.output_item.done","output_index":index,"item":item}),
                ));
            }
            frames.push(event(
                json!({"type":"response.completed","response":response}),
            ));
            for (sequence, frame) in frames.iter_mut().enumerate() {
                frame.data["sequence_number"] = json!(sequence);
            }
            frames
        }
        _ => unreachable!(),
    }
}

fn assert_advanced_stream(protocol: DownstreamProtocol, is_stream: bool, raw: &[u8], case: &str) {
    assert!(is_stream);
    let events = parse_downstream_events(protocol, raw);
    let mut text = String::new();
    let mut thought = String::new();
    let mut calls: BTreeMap<String, String> = BTreeMap::new();
    let mut references = BTreeMap::new();
    let mut terminal = 0;
    let mut block_starts = Vec::new();
    let mut block_stops = Vec::new();
    for event in &events {
        let data = &event.data;
        assert!(
            data.get("success").is_none(),
            "{case}: no platform wrapper in SSE"
        );
        match protocol {
            DownstreamProtocol::Openai => {
                if data == &json!("[DONE]") {
                    terminal += 1;
                    continue;
                }
                let delta = &data["choices"][0]["delta"];
                text.push_str(delta["content"].as_str().unwrap_or(""));
                thought.push_str(
                    delta["reasoning_content"]
                        .as_str()
                        .or_else(|| delta["reasoning"].as_str())
                        .unwrap_or(""),
                );
                for call in delta["tool_calls"].as_array().into_iter().flatten() {
                    let index = call["index"].as_u64().unwrap().to_string();
                    if let Some(id) = call["id"].as_str() {
                        references.insert(index.clone(), id.to_owned());
                        calls.entry(id.to_owned()).or_default();
                    }
                    if let Some(arguments) = call["function"]["arguments"].as_str() {
                        calls
                            .get_mut(&references[&index])
                            .unwrap()
                            .push_str(arguments);
                    }
                }
            }
            DownstreamProtocol::Responses => match data["type"]
                .as_str()
                .unwrap_or_else(|| panic!("{case}: invalid Responses SSE frame: {data}"))
            {
                "response.output_text.delta" => text.push_str(data["delta"].as_str().unwrap()),
                "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                    thought.push_str(data["delta"].as_str().unwrap())
                }
                "response.output_item.added" if data["item"]["type"] == "function_call" => {
                    let item = &data["item"];
                    let id = item["call_id"]
                        .as_str()
                        .unwrap_or_else(|| {
                            panic!("{case}: function_call added lacks call_id: {data}")
                        })
                        .to_string();
                    references.insert(item["id"].as_str().unwrap().to_string(), id.clone());
                    calls.entry(id).or_default();
                }
                "response.function_call_arguments.delta" => calls
                    .get_mut(&references[data["item_id"].as_str().unwrap()])
                    .unwrap()
                    .push_str(data["delta"].as_str().unwrap()),
                "response.completed" => {
                    terminal += 1;
                    assert_advanced_delivery(
                        protocol,
                        false,
                        &serde_json::to_vec(&data["response"]).unwrap(),
                        case,
                    );
                }
                _ => {}
            },
            DownstreamProtocol::Anthropic => match data["type"].as_str().unwrap() {
                "content_block_start" => {
                    let index = data["index"].as_u64().unwrap();
                    block_starts.push(index);
                    if data["content_block"]["type"] == "tool_use" {
                        let id = data["content_block"]["id"].as_str().unwrap().to_string();
                        references.insert(index.to_string(), id.clone());
                        calls.entry(id).or_default();
                    }
                }
                "content_block_delta" => {
                    let delta = &data["delta"];
                    text.push_str(delta["text"].as_str().unwrap_or(""));
                    thought.push_str(delta["thinking"].as_str().unwrap_or(""));
                    if let Some(arguments) = delta["partial_json"].as_str() {
                        calls
                            .get_mut(&references[&data["index"].as_u64().unwrap().to_string()])
                            .unwrap()
                            .push_str(arguments);
                    }
                }
                "content_block_stop" => block_stops.push(data["index"].as_u64().unwrap()),
                "message_stop" => terminal += 1,
                _ => {}
            },
            DownstreamProtocol::Gemini => {
                if data.pointer("/candidates/0/finishReason") == Some(&json!("STOP")) {
                    terminal += 1;
                }
                for part in data["candidates"][0]["content"]["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if let Some(value) = part["text"].as_str() {
                        if part["thought"] == true {
                            thought.push_str(value);
                        } else {
                            text.push_str(value);
                        }
                    }
                    if let Some(call) = part.get("functionCall") {
                        let previous = calls.insert(
                            call["id"].as_str().unwrap().to_string(),
                            call["args"].to_string(),
                        );
                        assert!(previous.is_none(), "{case}: one complete call per ID");
                    }
                }
            }
        }
    }
    assert_eq!(text, ANSWER, "{case}: answer delta exactly once");
    assert_eq!(thought, THOUGHT, "{case}: reasoning delta exactly once");
    assert_eq!(terminal, 1, "{case}: one native terminal");
    if protocol == DownstreamProtocol::Anthropic {
        assert_eq!(
            block_starts,
            vec![0, 1, 2, 3],
            "{case}: continuous semantic block indices"
        );
        block_stops.sort_unstable();
        assert_eq!(
            block_stops, block_starts,
            "{case}: each semantic block closes once"
        );
    }
    assert_eq!(calls.len(), 2, "{case}");
    assert_eq!(
        serde_json::from_str::<Value>(&calls["call-r103-1"]).unwrap(),
        json!({"k":1,"business":{"data":{"success":false}}}),
        "{case}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&calls["call-r103-2"]).unwrap(),
        json!({"k":2}),
        "{case}"
    );
}

#[test]
fn r103_sixteen_stream_reasoning_and_two_tool_cells_preserve_financial_artifact_chain() {
    let mut cells = 0;
    for (channel, api, path) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            fixture.stream.downstream_request =
                tools_request(fixture.protocol, fixture.stream.downstream_request);
            fixture.stream.upstream_events = advanced_stream(channel, api);
            let case = format!(
                "r103-stream-advanced-{}-{}-{downstream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                verify_success_cell_with_delivery(
                    context,
                    channel,
                    api,
                    path,
                    fixture,
                    true,
                    case,
                    assert_advanced_stream,
                )
                .await;
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}
