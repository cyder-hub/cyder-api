use super::*;

fn xai(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Xai,
        api_id,
    }
}

#[test]
fn r105_r109_xai_four_downstreams_have_explicit_budget_candidate_boundaries() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        for target in [ChannelApiId::Responses, ChannelApiId::ChatCompletions] {
            let budgeted = text_request(source);
            let must_reject = matches!(
                (source, target),
                (DownstreamProtocol::Openai, ChannelApiId::Responses)
                    | (DownstreamProtocol::Responses, ChannelApiId::ChatCompletions)
                    | (DownstreamProtocol::Anthropic, ChannelApiId::ChatCompletions)
                    | (DownstreamProtocol::Gemini, ChannelApiId::ChatCompletions)
            );
            for stream in [false, true] {
                let result = assess(budgeted.clone(), source, xai(target), stream);
                if must_reject {
                    assert!(
                        result.is_err(),
                        "{source:?}/{target:?}/{stream} must not equate distinct budgets"
                    );
                } else {
                    assert!(result.is_ok(), "{source:?}/{target:?}/{stream}: {result:?}");
                }
            }
            let mut unbounded = text_request(source);
            if source != DownstreamProtocol::Anthropic {
                unbounded.as_object_mut().unwrap().remove("max_tokens");
            }
            unbounded
                .as_object_mut()
                .unwrap()
                .remove("max_output_tokens");
            if let Some(generation) = unbounded
                .get_mut("generationConfig")
                .and_then(Value::as_object_mut)
            {
                generation.remove("maxOutputTokens");
            }
            for stream in [false, true] {
                let result = assess(unbounded.clone(), source, xai(target), stream);
                if source == DownstreamProtocol::Anthropic
                    && target == ChannelApiId::ChatCompletions
                {
                    assert!(
                        result.is_err(),
                        "Anthropic's required total budget cannot become a visible-only Chat budget"
                    );
                } else {
                    assert!(
                        result.is_ok(),
                        "plain text {source:?}/{target:?}/{stream}: {result:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn r105_r109_xai_refuses_remote_state_hosted_search_and_tool_model_before_and_after_patch() {
    for api in [ChannelApiId::Responses, ChannelApiId::ChatCompletions] {
        let target = xai(api);
        let source = if api == ChannelApiId::Responses {
            DownstreamProtocol::Responses
        } else {
            DownstreamProtocol::Openai
        };
        let baseline = text_request(source);
        let proof = assess(baseline.clone(), source, target, false)
            .unwrap()
            .value;
        for (name, value) in [
            ("background", json!(true)),
            ("deferred", json!(true)),
            ("previous_response_id", json!("remote")),
            ("conversation", json!("remote")),
            ("web_search_options", json!({})),
            ("search_parameters", json!({})),
            ("store", json!(true)),
            ("truncation", json!("auto")),
            ("logprobs", json!(true)),
            ("max_turns", json!(3)),
            ("tools", json!([{"type":"web_search_preview"}])),
        ] {
            let mut payload = baseline.clone();
            payload[name] = value.clone();
            assert!(
                assess(payload, source, target, false).is_err(),
                "source {api:?}/{name}"
            );
            let mut patched = proof.payload().clone();
            patched[name] = value;
            assert!(
                proof.validate_after_patch(&patched).is_err(),
                "Patch {api:?}/{name}"
            );
        }
    }
    let baseline = text_request(DownstreamProtocol::Responses);
    let target = xai(ChannelApiId::Responses);
    let proof = assess(
        baseline.clone(),
        DownstreamProtocol::Responses,
        target,
        false,
    )
    .unwrap()
    .value;
    for tool in [
        json!({"type":"image_generation","model":"synthetic"}),
        json!({"type":"image_generation","action":"unsupported"}),
    ] {
        let mut payload = baseline.clone();
        payload["tools"] = json!([tool]);
        assert!(
            assess(
                payload.clone(),
                DownstreamProtocol::Responses,
                target,
                false
            )
            .is_err()
        );
        let mut patched = proof.payload().clone();
        patched["tools"] = payload["tools"].clone();
        assert!(proof.validate_after_patch(&patched).is_err());
    }
}

#[test]
fn r105_r109_xai_business_json_same_names_remain_opaque() {
    let mut payload = text_request(DownstreamProtocol::Responses);
    payload["tools"] = json!([{"type":"function","name":"inspect","parameters":{
        "type":"object","properties":{"background":{"type":"boolean"},"file_id":{"type":"string"},"model":{"type":"string"}}
    }}]);
    let result = assess(
        payload,
        DownstreamProtocol::Responses,
        xai(ChannelApiId::Responses),
        false,
    )
    .unwrap()
    .value;
    assert_eq!(
        result.payload()["tools"][0]["parameters"]["properties"]["background"]["type"],
        "boolean"
    );
}

#[test]
fn r105_r109_xai_native_tools_schema_image_input_and_unknown_extension_are_preserved() {
    let mut chat = text_request(DownstreamProtocol::Openai);
    chat["messages"] = json!([
        {"role":"user","content":[{"type":"text","text":"describe"},{"type":"image_url","image_url":{"url":"data:image/png;base64,c3ludGhldGlj"}}]},
        {"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"inspect","arguments":"{\"background\":true,\"file_id\":\"invoice\"}"}}]},
        {"role":"tool","tool_call_id":"call_1","content":"ok"}
    ]);
    chat["tools"] = json!([{"type":"function","function":{"name":"inspect","parameters":{"type":"object","properties":{"background":{"type":"boolean"},"file_id":{"type":"string"}}},"strict":true}}]);
    chat["response_format"] = json!({"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":{"type":"object","properties":{"value":{"type":"string"}}}}});
    chat["future_native_extension"] = json!({"bounded":true});
    let proof = assess(
        chat.clone(),
        DownstreamProtocol::Openai,
        xai(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap()
    .value;
    assert_eq!(
        proof.payload()["messages"][0]["content"][1],
        chat["messages"][0]["content"][1]
    );
    assert_eq!(proof.payload()["messages"][2]["tool_call_id"], "call_1");
    assert_eq!(
        proof.payload()["tools"][0]["function"]["parameters"]["properties"]["file_id"]["type"],
        "string"
    );
    assert_eq!(
        proof.payload()["response_format"]["json_schema"]["strict"],
        true
    );
    assert_eq!(
        proof.payload()["future_native_extension"],
        chat["future_native_extension"]
    );
    proof.validate_after_patch(proof.payload()).unwrap();

    let mut cross = chat;
    cross.as_object_mut().unwrap().remove("max_tokens");
    assert!(
        assess(
            cross,
            DownstreamProtocol::Openai,
            xai(ChannelApiId::Responses),
            false
        )
        .is_err(),
        "unknown native control must not cross wires"
    );
}
