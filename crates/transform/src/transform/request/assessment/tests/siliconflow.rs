use super::*;
use crate::GenerationParameterAction;

fn target(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Siliconflow,
        api_id,
    }
}

fn portable_request(source: DownstreamProtocol, stream: bool) -> Value {
    let mut request = text_request(source);
    request
        .as_object_mut()
        .unwrap()
        .insert("stream".into(), Value::Bool(stream));
    match source {
        DownstreamProtocol::Responses => {
            request.as_object_mut().unwrap().remove("max_output_tokens");
        }
        DownstreamProtocol::Gemini => {
            request.as_object_mut().unwrap().remove("stream");
            request["generationConfig"]
                .as_object_mut()
                .unwrap()
                .remove("maxOutputTokens");
        }
        _ => {}
    }
    request
}

#[test]
fn sixteen_request_cells_materialize_exactly_one_siliconflow_contract() {
    let mut cells = 0;
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        for api in [ChannelApiId::ChatCompletions, ChannelApiId::Messages] {
            for stream in [false, true] {
                let result = assess(
                    portable_request(source, stream),
                    source,
                    target(api),
                    stream,
                )
                .unwrap_or_else(|failure| panic!("{source:?}->{api:?}/{stream}: {failure:?}"));
                assert_eq!(result.value.payload()["model"], "upstream-model");
                assert_eq!(result.value.payload()["stream"], stream);
                match api {
                    ChannelApiId::ChatCompletions => {
                        assert!(result.value.payload()["messages"].is_array())
                    }
                    ChannelApiId::Messages => {
                        assert!(result.value.payload()["messages"].is_array());
                        assert!(result.value.payload()["max_tokens"].as_u64().is_some());
                    }
                    _ => unreachable!(),
                }
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 16);
}

#[test]
fn chat_native_controls_are_bounded_and_ignored_repetition_is_diagnosed() {
    let request = json!({
        "model":"unknown/future-model",
        "messages":[{"role":"user","content":"hi"}],
        "stream":false,
        "max_tokens":64,
        "enable_thinking":true,
        "thinking_budget":128,
        "reasoning_effort":"max",
        "temperature":2,
        "top_p":1,
        "top_k":100.0,
        "min_p":0.0,
        "frequency_penalty":-2,
        "stop":["a","b","c","d"],
        "repetition_penalty":1.1
    });
    let result = assess(
        request,
        DownstreamProtocol::Openai,
        target(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap();
    let body = result.value.payload();
    assert_eq!(body["model"], "upstream-model");
    assert_eq!(body["enable_thinking"], true);
    assert_eq!(body["thinking_budget"], 128);
    assert_eq!(body["reasoning_effort"], "max");
    assert_eq!(body["top_k"], 100.0);
    assert_eq!(body["min_p"], 0.0);
    assert!(body.get("repetition_penalty").is_none());
    assert_eq!(
        result.value.loss_level(),
        GenerationLossLevel::ControlledMinor
    );
    assert!(
        result
            .value
            .retained_parameter_actions()
            .contains(&GenerationParameterAction::ControlledLoss)
    );

    for (field, value) in [
        ("thinking_budget", json!(127)),
        ("reasoning_effort", json!("medium")),
        ("top_k", json!(100.1)),
        ("min_p", json!(-0.1)),
        ("frequency_penalty", json!(2.1)),
        ("stop", json!(["1", "2", "3", "4", "5"])),
    ] {
        let mut invalid = json!({
            "model":"public-model",
            "messages":[{"role":"user","content":"hi"}],
            "stream":false
        });
        invalid[field] = value;
        assert!(
            assess(
                invalid,
                DownstreamProtocol::Openai,
                target(ChannelApiId::ChatCompletions),
                false,
            )
            .is_err(),
            "{field}"
        );
    }
}

#[test]
fn reasoning_maps_only_between_proven_equivalent_platform_controls() {
    let chat = json!({
        "model":"public-model",
        "messages":[{"role":"user","content":"hi"}],
        "stream":false,
        "enable_thinking":true,
        "thinking_budget":1024
    });
    let messages = assess(
        chat,
        DownstreamProtocol::Openai,
        target(ChannelApiId::Messages),
        false,
    )
    .unwrap();
    assert_eq!(
        messages.value.payload()["thinking"],
        json!({"type":"enabled", "budget_tokens":1024})
    );

    let native_messages = json!({
        "model":"public-model",
        "messages":[{"role":"user","content":"hi"}],
        "max_tokens":64,
        "stream":false,
        "thinking":{"type":"enabled","budget_tokens":2048}
    });
    let chat = assess(
        native_messages,
        DownstreamProtocol::Anthropic,
        target(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap();
    assert_eq!(chat.value.payload()["enable_thinking"], true);
    assert_eq!(chat.value.payload()["thinking_budget"], 2048);

    let responses = json!({
        "model":"public-model", "input":"hi", "store":false,
        "reasoning":{"effort":"max"}, "stream":false
    });
    let chat = assess(
        responses.clone(),
        DownstreamProtocol::Responses,
        target(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap();
    assert_eq!(chat.value.payload()["reasoning_effort"], "max");
    let failure = assess(
        responses,
        DownstreamProtocol::Responses,
        target(ChannelApiId::Messages),
        false,
    )
    .unwrap_err();
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::UnsupportedReasoning
    );

    let invalid = json!({
        "model":"public-model",
        "messages":[{"role":"user","content":"hi"}],
        "stream":false,
        "enable_thinking":false,
        "thinking_budget":128
    });
    assert!(
        assess(
            invalid,
            DownstreamProtocol::Openai,
            target(ChannelApiId::ChatCompletions),
            false,
        )
        .is_err()
    );
}

#[test]
fn max_token_controls_use_only_declared_aliases_and_proven_equivalence() {
    let accepted = assess(
        json!({"model":"public-model","messages":[{"role":"user","content":"hi"}],"max_tokens":64,"stream":false}),
        DownstreamProtocol::Openai,
        target(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap();
    assert_eq!(accepted.value.payload()["max_tokens"], 64);

    for (source, request) in [
        (
            DownstreamProtocol::Responses,
            json!({"model":"public-model","input":"hi","store":false,"max_output_tokens":64,"stream":false}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"parts":[{"text":"hi"}]}],"generationConfig":{"maxOutputTokens":64}}),
        ),
    ] {
        for api in [ChannelApiId::ChatCompletions, ChannelApiId::Messages] {
            let failure = assess(request.clone(), source, target(api), false).unwrap_err();
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnknownSemanticUnit
            );
        }
    }

    for request in [
        json!({"model":"public-model","messages":[{"role":"user","content":"hi"}],"max_completion_tokens":64,"stream":false}),
        json!({"model":"public-model","messages":[{"role":"user","content":"hi"}],"max_tokens":0,"stream":false}),
    ] {
        assert!(
            assess(
                request,
                DownstreamProtocol::Openai,
                target(ChannelApiId::ChatCompletions),
                false,
            )
            .is_err()
        );
    }
}

#[test]
fn chat_keeps_strict_tools_schema_images_and_opaque_business_json() {
    let schema = json!({
        "type":"object",
        "properties":{
            "temperature":{"const":900},
            "enable_thinking":{"type":"string"},
            "payload":{"type":"object","additionalProperties":true}
        },
        "additionalProperties":false
    });
    let request = json!({
        "model":"public-model",
        "messages":[{"role":"user","content":[
            {"type":"text","text":"describe"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}
        ]}],
        "stream":false,
        "tools":[{"type":"function","function":{
            "name":"lookup","parameters":schema,"strict":true
        }}],
        "response_format":{"type":"json_schema","json_schema":{
            "name":"answer","schema":schema,"strict":true
        }}
    });
    let result = assess(
        request.clone(),
        DownstreamProtocol::Openai,
        target(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap();
    assert_eq!(
        result.value.payload()["tools"][0]["function"]["parameters"],
        schema
    );
    assert_eq!(
        result.value.payload()["messages"][0]["content"][1]["image_url"]["url"],
        "data:image/png;base64,ZmFrZQ=="
    );

    let failure = assess(
        request,
        DownstreamProtocol::Openai,
        target(ChannelApiId::Messages),
        false,
    )
    .unwrap_err();
    assert!(
        matches!(
            failure.reason_code,
            TransformReasonCode::ToolStrictnessNotPortable
                | TransformReasonCode::StrictSchemaConstraintNotPortable
                | TransformReasonCode::UnknownSemanticUnit
        ),
        "{failure:?}"
    );
}

#[test]
fn native_unknown_controls_and_non_text_image_media_are_rejected() {
    for (field, value) in [
        ("vendor_extension", json!({"opaque":true})),
        ("presence_penalty", json!(1)),
        ("modalities", json!(["text", "audio"])),
    ] {
        let mut request = json!({
            "model":"public-model",
            "messages":[{"role":"user","content":"hi"}],
            "stream":false
        });
        request[field] = value;
        assert!(
            assess(
                request,
                DownstreamProtocol::Openai,
                target(ChannelApiId::ChatCompletions),
                false,
            )
            .is_err(),
            "{field}"
        );
    }
}
