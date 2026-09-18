use super::r103_advanced::{THOUGHT, tools_request};
use super::r103_channels::{
    APIS, assert_basic_delivery, native_response, verify_success_cell_with_delivery,
};
use super::*;
use cyder_domain::channel::ChannelApiId;

fn arguments(index: i64) -> Value {
    if index == 1 {
        json!({"k":1,"business":{"data":{"success":false}}})
    } else {
        json!({"k":2})
    }
}

fn result(index: i64) -> Value {
    json!({"ok":true,"k":index,"data":{"success":false}})
}

fn history_request(protocol: DownstreamProtocol, request: Value) -> Value {
    let mut request = tools_request(protocol, request);
    match protocol {
        DownstreamProtocol::Openai => {
            request["messages"] = json!([
                {"role":"user","content":"lookup two values"},
                {"role":"assistant","content":"baseline pong","reasoning_content":THOUGHT,"tool_calls":[
                    {"id":"call-r103-1","type":"function","function":{"name":"lookup","arguments":arguments(1).to_string()}},
                    {"id":"call-r103-2","type":"function","function":{"name":"lookup","arguments":arguments(2).to_string()}}
                ]},
                {"role":"tool","tool_call_id":"call-r103-1","content":result(1).to_string()},
                {"role":"tool","tool_call_id":"call-r103-2","content":result(2).to_string()},
                {"role":"user","content":"summarize the supplied results"}
            ]);
        }
        DownstreamProtocol::Responses => {
            request["input"] = json!([
                {"type":"message","role":"user","content":[{"type":"input_text","text":"lookup two values"}]},
                {"type":"reasoning","id":"rs-history","content":[{"type":"reasoning_text","text":THOUGHT}],"summary":[]},
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"baseline pong","annotations":[]}]},
                {"type":"function_call","id":"fc-history-1","call_id":"call-r103-1","name":"lookup","arguments":arguments(1).to_string()},
                {"type":"function_call","id":"fc-history-2","call_id":"call-r103-2","name":"lookup","arguments":arguments(2).to_string()},
                {"type":"function_call_output","call_id":"call-r103-1","output":result(1).to_string()},
                {"type":"function_call_output","call_id":"call-r103-2","output":result(2).to_string()},
                {"type":"message","role":"user","content":[{"type":"input_text","text":"summarize the supplied results"}]}
            ]);
        }
        DownstreamProtocol::Anthropic => {
            request["messages"] = json!([
                {"role":"user","content":"lookup two values"},
                {"role":"assistant","content":[
                    {"type":"thinking","thinking":THOUGHT},
                    {"type":"text","text":"baseline pong"},
                    {"type":"tool_use","id":"call-r103-1","name":"lookup","input":arguments(1)},
                    {"type":"tool_use","id":"call-r103-2","name":"lookup","input":arguments(2)}
                ]},
                {"role":"user","content":[
                    {"type":"tool_result","tool_use_id":"call-r103-1","content":result(1).to_string()},
                    {"type":"tool_result","tool_use_id":"call-r103-2","content":result(2).to_string()},
                    {"type":"text","text":"summarize the supplied results"}
                ]}
            ]);
        }
        DownstreamProtocol::Gemini => {
            request["contents"] = json!([
                {"role":"user","parts":[{"text":"lookup two values"}]},
                {"role":"model","parts":[
                    {"text":THOUGHT,"thought":true},
                    {"text":"baseline pong"},
                    {"functionCall":{"id":"call-r103-1","name":"lookup","args":arguments(1)}},
                    {"functionCall":{"id":"call-r103-2","name":"lookup","args":arguments(2)}}
                ]},
                {"role":"user","parts":[
                    {"functionResponse":{"id":"call-r103-1","name":"lookup","response":result(1)}},
                    {"functionResponse":{"id":"call-r103-2","name":"lookup","response":result(2)}},
                    {"text":"summarize the supplied results"}
                ]}
            ]);
        }
    }
    request
}

fn assert_history_target(api: ChannelApiId, target: &Value, case: &str) {
    let mut calls = Vec::new();
    let mut outputs = Vec::new();
    let mut thought = String::new();
    match api {
        ChannelApiId::ChatCompletions => {
            for message in target["messages"].as_array().unwrap() {
                thought.push_str(
                    message["reasoning_content"]
                        .as_str()
                        .or_else(|| message["reasoning"].as_str())
                        .unwrap_or(""),
                );
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    calls.push((
                        call["id"].as_str().unwrap().to_string(),
                        serde_json::from_str::<Value>(
                            call["function"]["arguments"].as_str().unwrap(),
                        )
                        .unwrap(),
                    ));
                }
                if message["role"] == "tool" {
                    let text = if let Some(text) = message["content"].as_str() {
                        text.to_owned()
                    } else {
                        message["content"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|part| part["text"].as_str().unwrap())
                            .collect()
                    };
                    outputs.push((
                        message["tool_call_id"].as_str().unwrap().to_string(),
                        serde_json::from_str::<Value>(&text).unwrap(),
                    ));
                }
            }
        }
        ChannelApiId::Responses => {
            for item in target["input"].as_array().unwrap() {
                match item["type"].as_str().unwrap() {
                    "function_call" => calls.push((
                        item["call_id"].as_str().unwrap().to_string(),
                        serde_json::from_str::<Value>(item["arguments"].as_str().unwrap()).unwrap(),
                    )),
                    "function_call_output" => outputs.push((
                        item["call_id"].as_str().unwrap().to_string(),
                        serde_json::from_str::<Value>(item["output"].as_str().unwrap()).unwrap(),
                    )),
                    "reasoning" => {
                        for field in ["content", "summary"] {
                            for part in item[field].as_array().into_iter().flatten() {
                                thought.push_str(part["text"].as_str().unwrap());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        ChannelApiId::Messages => {
            for message in target["messages"].as_array().unwrap() {
                for block in message["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str().unwrap() {
                        "thinking" => thought.push_str(block["thinking"].as_str().unwrap()),
                        "tool_use" => calls.push((
                            block["id"].as_str().unwrap().to_string(),
                            block["input"].clone(),
                        )),
                        "tool_result" => {
                            let content = if let Some(text) = block["content"].as_str() {
                                text.to_string()
                            } else {
                                block["content"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .map(|part| part["text"].as_str().unwrap())
                                    .collect()
                            };
                            outputs.push((
                                block["tool_use_id"].as_str().unwrap().to_string(),
                                serde_json::from_str::<Value>(&content).unwrap(),
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    assert_eq!(
        thought, THOUGHT,
        "{case}: supplied thought history neither lost nor reconstructed"
    );
    assert_eq!(
        calls,
        vec![
            ("call-r103-1".into(), arguments(1)),
            ("call-r103-2".into(), arguments(2))
        ],
        "{case}: exact previous call IDs/arguments"
    );
    assert_eq!(
        outputs,
        vec![
            ("call-r103-1".into(), result(1)),
            ("call-r103-2".into(), result(2))
        ],
        "{case}: results remain bound to the caller-supplied call IDs"
    );
}

#[test]
fn r103_sixteen_tool_history_cells_preserve_references_thought_or_refuse_unportable_json_results() {
    let mut cells = 0;
    let mut refused = 0;
    for (channel, api, path) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            fixture.request.downstream =
                history_request(fixture.protocol, fixture.request.downstream);
            fixture.non_stream.upstream_response = native_response(channel, api);
            let case = format!(
                "r103-history-{}-{}-{downstream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            let unportable_json_result =
                fixture.protocol == DownstreamProtocol::Gemini && api != ChannelApiId::Messages;
            run_case(&runtime_name, move |context| async move {
                if unportable_json_result {
                    let upstream = TestUpstream::spawn_json(
                        StatusCode::OK,
                        fixture.non_stream.upstream_response.clone(),
                    )
                    .await;
                    let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                    super::r103_channels::force_api(&router, channel, api).await;
                    configure_metered_ready_router_with_request_price(
                        &router,
                        "USD",
                        "USD",
                        "CNY",
                        Some(0),
                    )
                    .await;
                    let response = router
                        .send(&fixture, false, &fixture.request.downstream)
                        .await;
                    assert_eq!(
                        response.status(),
                        StatusCode::BAD_REQUEST,
                        "{case}: typed JSON result has no lossless native tool-output carrier"
                    );
                    axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .unwrap();
                    let record = router.wait_for_record(RequestRecordStatus::Error).await;
                    assert_eq!(record.upstream_outcome, UpstreamOutcome::NotDispatched);
                    assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, &case)
                        .await;
                    assert!(
                        upstream.requests().await.is_empty(),
                        "{case}: no text downgrade or alternative API dispatch"
                    );
                    router.wait_for_api_key_lease_release().await;
                    upstream.shutdown().await;
                    return;
                }
                let sent = verify_success_cell_with_delivery(
                    context,
                    channel,
                    api,
                    path,
                    fixture,
                    false,
                    case.clone(),
                    assert_basic_delivery,
                )
                .await;
                assert_history_target(api, &sent, &case);
            });
            cells += 1;
            refused += usize::from(unportable_json_result);
        }
    }
    assert_eq!(cells, 16);
    assert_eq!(refused, 3);
}
