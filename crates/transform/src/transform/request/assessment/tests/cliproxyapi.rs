use super::*;

const APIS: [ChannelApiId; 4] = [
    ChannelApiId::ChatCompletions,
    ChannelApiId::Responses,
    ChannelApiId::Messages,
    ChannelApiId::GenerateContent,
];

fn matching_api(source: DownstreamProtocol) -> ChannelApiId {
    match source {
        DownstreamProtocol::Openai => ChannelApiId::ChatCompletions,
        DownstreamProtocol::Responses => ChannelApiId::Responses,
        DownstreamProtocol::Anthropic => ChannelApiId::Messages,
        DownstreamProtocol::Gemini => ChannelApiId::GenerateContent,
    }
}

#[test]
fn cliproxyapi_four_downstreams_by_four_apis_by_stream_modes_are_explicit() {
    let mut cells = 0;
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        for api_id in APIS {
            for stream in [false, true] {
                let mut body = text_request(source);
                if source != DownstreamProtocol::Gemini {
                    body["stream"] = json!(stream);
                }
                let target = ChannelApiIdentity {
                    channel_type: ChannelType::Cliproxyapi,
                    api_id,
                };
                let result = assess(body, source, target, stream).unwrap_or_else(|failure| {
                    panic!("CLIProxyAPI {source:?}->{api_id:?}/{stream}: {failure:?}")
                });
                assert_eq!(result.value.target_api(), target);
                assert_eq!(result.value.rules_version(), CHANNEL_RULES_VERSION);
                if api_id == ChannelApiId::GenerateContent {
                    assert!(result.value.payload().get("stream").is_none());
                } else {
                    assert_eq!(result.value.payload()["stream"], stream);
                }
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 32);
}

#[test]
fn cliproxyapi_native_extensions_are_preserved_but_cross_wire_controls_fail_closed() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let api_id = matching_api(source);
        let mut native = text_request(source);
        native["vendor_extension"] = json!({"opaque":[1,{"nested":true}]});
        if source == DownstreamProtocol::Openai {
            native["repetition_penalty"] = json!(1.1);
        }
        let result = assess(
            native,
            source,
            ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id,
            },
            false,
        )
        .expect("native CLIProxyAPI extensions should remain bounded and opaque");
        assert_eq!(
            result.value.payload()["vendor_extension"],
            json!({"opaque":[1,{"nested":true}]})
        );
        if source == DownstreamProtocol::Openai {
            assert_eq!(result.value.payload()["repetition_penalty"], 1.1);
        }

        for target_api in APIS.into_iter().filter(|target| *target != api_id) {
            let mut cross = text_request(source);
            cross["vendor_extension"] = json!({"must_not_disappear":true});
            let failure = assess(
                cross,
                source,
                ChannelApiIdentity {
                    channel_type: ChannelType::Cliproxyapi,
                    api_id: target_api,
                },
                false,
            )
            .expect_err("unknown cross-wire controls must reject before dispatch");
            assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnknownSemanticUnit
            );
        }
    }
}

#[test]
fn cliproxyapi_rejects_invalid_native_extension_and_unportable_critical_semantics() {
    let chat = ChannelApiIdentity {
        channel_type: ChannelType::Cliproxyapi,
        api_id: ChannelApiId::ChatCompletions,
    };
    for value in [json!(0), json!(2.01), json!("high"), json!({"value":1})] {
        let mut body = text_request(DownstreamProtocol::Openai);
        body["repetition_penalty"] = value;
        let failure = assess(body, DownstreamProtocol::Openai, chat, false)
            .expect_err("invalid native extension must reject");
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
    }

    let strict = json!({
        "model":"public-model",
        "messages":[{"role":"user","content":"hi"}],
        "tools":[{"type":"function","function":{
            "name":"lookup",
            "parameters":{"type":"object"},
            "strict":true
        }}]
    });
    let failure = assess(
        strict,
        DownstreamProtocol::Openai,
        ChannelApiIdentity {
            channel_type: ChannelType::Cliproxyapi,
            api_id: ChannelApiId::GenerateContent,
        },
        false,
    )
    .expect_err("strict tool semantics cannot be erased by the Gemini bridge");
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::ToolStrictnessNotPortable
    );

    let mut streaming = text_request(DownstreamProtocol::Openai);
    streaming["stream"] = json!(true);
    let assessed = assess(streaming, DownstreamProtocol::Openai, chat, true).unwrap();
    for (pointer, replacement, expected_path) in [
        ("/model", json!("forged-model"), "/model"),
        ("/stream", json!(false), "/stream"),
        (
            "/stream_options/include_usage",
            json!(false),
            "/stream_options/include_usage",
        ),
    ] {
        let mut patched = assessed.value.payload().clone();
        *patched.pointer_mut(pointer).unwrap() = replacement;
        assert_eq!(
            assessed
                .value
                .validate_after_patch(&patched)
                .unwrap_err()
                .path,
            expected_path
        );
    }
}

#[test]
fn cliproxyapi_native_response_extensions_survive_same_wire_projection() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/transform/testdata/r106_r108/cliproxyapi-chat-extension.json"
    )))
    .unwrap();
    let result = crate::transform_result_for_channel_api(
        &crate::test_transform_context(),
        fixture.clone(),
        &ChannelApiIdentity {
            channel_type: ChannelType::Cliproxyapi,
            api_id: ChannelApiId::ChatCompletions,
        },
        DownstreamProtocol::Openai,
        Some("public-model"),
    )
    .expect("native CLIProxyAPI response should project");
    assert_eq!(
        result.value.value["response_extension"],
        fixture["response_extension"]
    );
    assert_eq!(
        result.value.value["choices"][0]["message"]["vendor_extension"],
        fixture["choices"][0]["message"]["vendor_extension"]
    );
}
