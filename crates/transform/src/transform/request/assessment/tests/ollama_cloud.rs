use super::*;

const APIS: [ChannelApiId; 3] = [
    ChannelApiId::ChatCompletions,
    ChannelApiId::Responses,
    ChannelApiId::Messages,
];

fn api(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::OllamaCloud,
        api_id,
    }
}

#[test]
fn ollama_cloud_refuses_protocol_constraints_before_conversion_and_after_patch() {
    use ChannelApiId as A;
    use DownstreamProtocol as P;
    let cases = [
        (
            P::Openai,
            A::ChatCompletions,
            "response_format",
            json!({"type":"json_schema","json_schema":{"name":"result","schema":{"type":"object"},"strict":false}}),
        ),
        (
            P::Responses,
            A::Responses,
            "text",
            json!({"format":{"type":"json_schema","name":"result","schema":{"type":"object"}}}),
        ),
        (
            P::Anthropic,
            A::Messages,
            "output_config",
            json!({"format":{"type":"json_schema","schema":{"type":"object"}}}),
        ),
        (
            P::Gemini,
            A::ChatCompletions,
            "generationConfig",
            json!({"responseMimeType":"application/json","responseSchema":{"type":"OBJECT"}}),
        ),
        (
            P::Openai,
            A::ChatCompletions,
            "tool_choice",
            json!("required"),
        ),
        (
            P::Openai,
            A::ChatCompletions,
            "tool_choice",
            json!({"type":"function","function":{"name":"calculate"}}),
        ),
        (
            P::Responses,
            A::Responses,
            "tool_choice",
            json!({"type":"allowed_tools","mode":"required","tools":[{"type":"function","name":"calculate"}]}),
        ),
        (
            P::Anthropic,
            A::Messages,
            "tool_choice",
            json!({"type":"any"}),
        ),
        (
            P::Gemini,
            A::ChatCompletions,
            "toolConfig",
            json!({"functionCallingConfig":{"mode":"ANY"}}),
        ),
        (
            P::Openai,
            A::ChatCompletions,
            "web_search_options",
            json!({}),
        ),
        (
            P::Responses,
            A::Responses,
            "tools",
            json!([{"type":"web_search_preview"}]),
        ),
        (
            P::Responses,
            A::Responses,
            "tools",
            json!([{"type":"image_generation"}]),
        ),
        (
            P::Anthropic,
            A::Messages,
            "tools",
            json!([{"type":"web_search_20250305","name":"web_search"}]),
        ),
        (
            P::Anthropic,
            A::Messages,
            "mcp_servers",
            json!([{"type":"url","name":"fixture","url":"https://example.test/mcp"}]),
        ),
        (
            P::Anthropic,
            A::Messages,
            "messages",
            json!([{"role":"assistant","content":[{"type":"mcp_tool_use","id":"mcptool_fixture","server_name":"fixture","name":"lookup","input":{}}]}]),
        ),
        (
            P::Gemini,
            A::ChatCompletions,
            "tools",
            json!([{"googleSearch":{}}]),
        ),
        (
            P::Responses,
            A::Responses,
            "input",
            json!([
                {"type":"custom_tool_call","call_id":"call-1","name":"custom","input":"example"},
                {"type":"custom_tool_call_output","call_id":"call-1","output":"done"}
            ]),
        ),
        (
            P::Responses,
            A::Responses,
            "input",
            json!([
                {"type":"custom_tool_call_output","call_id":"call-1","output":"done"}
            ]),
        ),
        (
            P::Openai,
            A::ChatCompletions,
            "messages",
            json!([
                {"role":"assistant","tool_calls":[{"id":"call-1","type":"custom","custom":{"name":"custom","input":"example"}}]}
            ]),
        ),
        (
            P::Openai,
            A::ChatCompletions,
            "messages",
            json!([
                {"role":"user","content":[{"type":"image_url","image_url":{"url":"https://example.test/image.png"}}]}
            ]),
        ),
        (
            P::Anthropic,
            A::Messages,
            "messages",
            json!([
                {"role":"user","content":[{"type":"image","source":{"type":"url","url":"https://example.test/image.png"}}]}
            ]),
        ),
    ];
    for (source, same_wire, field, value) in cases {
        let baseline = text_request(source);
        let mut body = baseline.clone();
        body[field] = value.clone();
        for target in APIS {
            let failure = assess(body.clone(), source, api(target), false).unwrap_err();
            assert_eq!(
                failure.phase,
                TransformPhase::RequestDecode,
                "{source:?}/{target:?}/{field}"
            );
            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
            assert!(
                failure
                    .request_validation
                    .unwrap()
                    .reason
                    .contains("Ollama Cloud")
            );
        }
        if source != P::Gemini {
            let proof = assess(baseline, source, api(same_wire), false)
                .unwrap()
                .value;
            let mut patched = proof.payload().clone();
            patched[field] = value;
            let error = proof.validate_after_patch(&patched).unwrap_err();
            assert!(
                error.reason.contains("Ollama Cloud"),
                "{source:?}/{field}: {error}"
            );
        }
    }
}

#[test]
fn ollama_cloud_preserves_stateless_history_and_ignores_tool_schema_business_fields() {
    use DownstreamProtocol::Responses;
    let schema = json!({
        "type":"object",
        "properties":{"previous_response_id":{"type":"string"},"strict":{"type":"boolean"}}
    });
    let mut history = text_request(Responses);
    history["tools"] = json!([{"type":"function","name":"lookup","parameters":schema}]);
    history["input"] = json!([
        {"role":"user","content":"Look up the value"},
        {"type":"function_call","call_id":"call-1","name":"lookup","arguments":"{\"previous_response_id\":\"opaque\",\"strict\":false}"},
        {"type":"function_call_output","call_id":"call-1","output":"example result"},
        {"role":"user","content":"Summarize the result"}
    ]);
    for (field, value) in [
        ("store", json!(false)),
        ("background", json!(false)),
        ("conversation", json!("")),
        ("previous_response_id", Value::Null),
    ] {
        history[field] = value;
    }
    for target in APIS {
        let proof = assess(history.clone(), Responses, api(target), false)
            .unwrap()
            .value;
        proof.validate_after_patch(proof.payload()).unwrap();
        let body = proof.payload().to_string();
        assert!(body.contains("previous_response_id") && body.contains("strict"));
        assert!(body.contains("example result") && body.contains("Summarize the result"));
        if target == ChannelApiId::Responses {
            assert_eq!(proof.payload()["store"], false);
        }
        for (field, value) in [
            ("store", json!(true)),
            ("store", json!("false")),
            ("background", json!(true)),
            ("background", json!(0)),
            ("previous_response_id", json!("res-1")),
            ("previous_response_id", json!(false)),
            ("conversation", json!({"id":"conv-1"})),
            ("conversation", json!(false)),
        ] {
            let mut active = history.clone();
            active[field] = value.clone();
            let error = assess(active, Responses, api(target), false).unwrap_err();
            assert_eq!(
                error.reason_code,
                TransformReasonCode::PolicyOverride,
                "{target:?}/{field}"
            );
            if target == ChannelApiId::Responses {
                let mut patched = proof.payload().clone();
                patched[field] = value;
                assert!(proof.validate_after_patch(&patched).is_err(), "{field}");
            }
        }
    }
}

#[test]
fn ollama_cloud_inline_vision_and_json_mode_survive_ordinary_wire_conversion() {
    use DownstreamProtocol as P;
    let mut inline = text_request(P::Openai);
    inline["messages"][0]["content"] = json!([
        {"type":"text","text":"Describe the image"},
        {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}
    ]);
    for target in APIS {
        let proof = assess(inline.clone(), P::Openai, api(target), false)
            .unwrap()
            .value;
        proof.validate_after_patch(proof.payload()).unwrap();
        assert!(proof.payload().to_string().contains("ZmFrZQ=="));
    }

    let mut mode = text_request(P::Openai);
    mode["response_format"] = json!({"type":"json_object"});
    for (target, path) in [
        (ChannelApiId::ChatCompletions, "/response_format/type"),
        (ChannelApiId::Responses, "/text/format/type"),
    ] {
        let proof = assess(mode.clone(), P::Openai, api(target), false)
            .unwrap()
            .value;
        assert_eq!(proof.payload().pointer(path).unwrap(), "json_object");
        proof.validate_after_patch(proof.payload()).unwrap();
    }

    let mut remote = text_request(P::Responses);
    remote["input"] = json!([{"role":"user","content":[
        {"type":"input_image","image_url":"https://example.test/image.png"}
    ]}]);
    for target in [ChannelApiId::ChatCompletions, ChannelApiId::Messages] {
        let failure = assess(remote.clone(), P::Responses, api(target), false).unwrap_err();
        assert_eq!(failure.phase, TransformPhase::RequestDecode);
        assert!(
            failure
                .request_validation
                .unwrap()
                .reason
                .contains("requires inline images")
        );
    }
}
