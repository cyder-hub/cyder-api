use super::*;

const SOURCES: [DownstreamProtocol; 4] = [
    DownstreamProtocol::Openai,
    DownstreamProtocol::Responses,
    DownstreamProtocol::Anthropic,
    DownstreamProtocol::Gemini,
];

fn targets() -> Vec<ChannelApiIdentity> {
    request_rule_channels()
        .into_iter()
        .flat_map(|channel_type| {
            channel_type
                .definition()
                .apis
                .iter()
                .filter(|api| api.implements_operation(RequestOperation::Conversation))
                .map(move |api| ChannelApiIdentity {
                    channel_type,
                    api_id: api.id,
                })
        })
        .collect()
}

fn reasoning_request(source: DownstreamProtocol, effort: &str, stream: bool) -> Value {
    let mut payload = text_request(source);
    match source {
        DownstreamProtocol::Openai => payload["reasoning_effort"] = json!(effort),
        DownstreamProtocol::Responses => payload["reasoning"] = json!({"effort":effort}),
        DownstreamProtocol::Anthropic => {
            payload["thinking"] = json!({"type":"adaptive"});
            payload["output_config"] = json!({"effort":effort});
        }
        DownstreamProtocol::Gemini => {
            payload["generationConfig"]["thinkingConfig"] =
                json!({"thinkingLevel":effort,"includeThoughts":true})
        }
    }
    if source != DownstreamProtocol::Gemini {
        payload["stream"] = json!(stream);
    }
    payload
}

#[test]
fn all_generation_apis_preserve_supported_reasoning_and_refuse_explicit_effort_clipping() {
    let all_targets = targets();
    assert_eq!(all_targets.len(), REQUEST_RULE_GENERATION_APIS);
    let mut cells = 0;
    for target in all_targets {
        let wire = target
            .definition()
            .unwrap()
            .request_contract
            .wire_protocol();
        // SiliconFlow owns a narrower high/max Chat effort contract and a
        // separate budgeted Messages thinking contract. Its dedicated matrix
        // tests those semantics without imposing this generic four-wire scale.
        if target.channel_type == ChannelType::Siliconflow {
            continue;
        }
        for source in SOURCES {
            for stream in [false, true] {
                let request = |effort| {
                    let mut payload = reasoning_request(source, effort, stream);
                    if source == DownstreamProtocol::Anthropic
                        && target.channel_type == ChannelType::Deepseek
                    {
                        let failure = assess(payload.clone(), source, target, stream)
                            .expect_err("unproven adaptive thinking must not be silently enabled");
                        assert_eq!(
                            failure.reason_code,
                            TransformReasonCode::UnsupportedReasoning
                        );
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                        payload["thinking"] = json!({"type":"enabled"});
                    }
                    payload
                };
                let positive =
                    assess(request("high"), source, target, stream).unwrap_or_else(|failure| {
                        panic!("high {source:?}->{target:?}/{stream}: {failure:?}")
                    });
                let pointer = match wire {
                    UpstreamProtocol::Openai => "/reasoning_effort",
                    UpstreamProtocol::Responses => "/reasoning/effort",
                    UpstreamProtocol::Anthropic => "/output_config/effort",
                    UpstreamProtocol::Gemini => "/generationConfig/thinkingConfig/thinkingLevel",
                };
                assert_eq!(
                    positive.value.payload().pointer(pointer),
                    Some(&json!("high"))
                );
                positive
                    .value
                    .validate_after_patch(positive.value.payload())
                    .unwrap();
                let minor_mapping = !crate::protocols_share_wire_format(source, wire)
                    && (matches!(
                        source,
                        DownstreamProtocol::Openai
                            | DownstreamProtocol::Anthropic
                            | DownstreamProtocol::Gemini
                    ) || wire == UpstreamProtocol::Anthropic);
                if minor_mapping {
                    assert_eq!(
                        positive.value.loss_level(),
                        GenerationLossLevel::ControlledMinor
                    );
                    assert!(positive.summary.facts.iter().any(|fact| fact.semantic_unit
                        == TransformSemanticUnit::ReasoningContent
                        && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                        && fact.reason_code == TransformReasonCode::UnsupportedReasoning));
                } else {
                    assert_eq!(positive.value.loss_level(), GenerationLossLevel::Lossless);
                }
                cells += 1;
                if source == DownstreamProtocol::Gemini {
                    continue;
                }
                let result = assess(request("xhigh"), source, target, stream);
                if wire == UpstreamProtocol::Gemini
                    || target.channel_type == ChannelType::Gemini
                    || target.channel_type == ChannelType::Siliconflow
                {
                    let failure = result.expect_err(
                        "explicit effort must refuse rather than clip to a lower level",
                    );
                    assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                    assert_eq!(
                        failure.reason_code,
                        TransformReasonCode::UnsupportedReasoning
                    );
                    assert!(!failure.summary.facts.iter().any(|fact| fact.reason_code
                        == TransformReasonCode::ReasoningEffortClampedToHigh));
                } else {
                    let positive = result.unwrap_or_else(|failure| {
                        panic!("xhigh {source:?}->{target:?}: {failure:?}")
                    });
                    assert_eq!(
                        positive.value.payload().pointer(pointer),
                        Some(&json!(if target.channel_type == ChannelType::Deepseek {
                            "high"
                        } else {
                            "xhigh"
                        }))
                    );
                    if target.channel_type == ChannelType::Deepseek {
                        assert_eq!(
                            positive.value.loss_level(),
                            GenerationLossLevel::ControlledMinor
                        );
                        assert!(positive.summary.facts.iter().any(|fact| fact.semantic_unit
                            == TransformSemanticUnit::ReasoningContent
                            && fact.outcome == TransformOutcomeKind::ControlledLossMinor));
                    }
                }
                cells += 1;
            }
        }
        for stream in [false, true] {
            let mut payload = text_request(DownstreamProtocol::Gemini);
            payload["generationConfig"]["thinkingConfig"] = json!({"thinkingBudget":-1,"includeThoughts":true,"futureThinking":"PRIVATE_BODY_MARKER"});
            let result = assess(payload.clone(), DownstreamProtocol::Gemini, target, stream);
            if wire == UpstreamProtocol::Gemini {
                let positive = result.unwrap();
                assert_eq!(positive.value.payload(), &payload);
            } else {
                let failure =
                    result.expect_err("dynamic/future control has no cross-contract mapping");
                assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
                assert!(!format!("{failure:?}").contains("PRIVATE_BODY_MARKER"));
            }
            cells += 1;
        }
    }
    assert_eq!(cells, (REQUEST_RULE_GENERATION_APIS - 2) * 16); // SiliconFlow's two APIs use its dedicated matrix.
}

#[test]
fn all_generation_apis_keep_gateway_usage_and_stateless_obligations_after_patch() {
    let mut cells = 0;
    for target in targets() {
        let wire = target
            .definition()
            .unwrap()
            .request_contract
            .wire_protocol();
        for source in SOURCES {
            let mut payload = text_request(source);
            if target.channel_type == ChannelType::Siliconflow {
                match source {
                    DownstreamProtocol::Responses => {
                        payload.as_object_mut().unwrap().remove("max_output_tokens");
                    }
                    DownstreamProtocol::Gemini => {
                        payload["generationConfig"]
                            .as_object_mut()
                            .unwrap()
                            .remove("maxOutputTokens");
                    }
                    _ => {}
                }
            }
            if source != DownstreamProtocol::Gemini {
                payload["stream"] = json!(true);
            }
            let positive = assess(payload, source, target, true).unwrap();
            positive
                .value
                .validate_after_patch(positive.value.payload())
                .unwrap();
            if wire == UpstreamProtocol::Openai && target.channel_type != ChannelType::Openrouter {
                assert_eq!(
                    positive.value.payload()["stream_options"]["include_usage"],
                    true
                );
                for options in [json!({"include_usage":false}), json!({}), Value::Null] {
                    let mut patched = positive.value.payload().clone();
                    patched["stream_options"] = options;
                    let before = patched.clone();
                    assert_eq!(
                        positive
                            .value
                            .validate_after_patch(&patched)
                            .unwrap_err()
                            .path,
                        "/stream_options/include_usage"
                    );
                    assert_eq!(patched, before);
                }
            } else if wire == UpstreamProtocol::Responses {
                assert_eq!(positive.value.payload()["store"], false);
                let mut patched = positive.value.payload().clone();
                patched["store"] = json!(true);
                assert_eq!(
                    positive
                        .value
                        .validate_after_patch(&patched)
                        .unwrap_err()
                        .path,
                    "/store"
                );
                patched.as_object_mut().unwrap().remove("store");
                assert_eq!(
                    positive
                        .value
                        .validate_after_patch(&patched)
                        .unwrap_err()
                        .path,
                    "/store"
                );
            }
            cells += 1;
        }
        let mut payload = text_request(DownstreamProtocol::Openai);
        payload["stream"] = json!(true);
        payload["stream_options"] = json!({"include_usage":42});
        let failure = assess(payload, DownstreamProtocol::Openai, target, true)
            .expect_err("wrong explicit source usage shape cannot disappear through a codec");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(failure.semantic_unit, TransformSemanticUnit::Usage);
        cells += 1;
        let mut payload = text_request(DownstreamProtocol::Openai);
        payload["stream"] = json!(true);
        payload["stream_options"] = json!({"include_usage":false});
        let positive = assess(payload, DownstreamProtocol::Openai, target, true).unwrap();
        if wire == UpstreamProtocol::Openai && target.channel_type == ChannelType::Openrouter {
            // OpenRouter returns usage automatically, so the old generic OpenAI
            // wire rule must neither inject nor force `include_usage`. A legal
            // caller value survives and Patch may change it.
            assert_eq!(
                positive.value.payload()["stream_options"]["include_usage"],
                false,
                "a legal caller value survives; the gateway never forces it to true"
            );
            let mut patched = positive.value.payload().clone();
            patched["stream_options"] = json!({"include_usage":true});
            positive.value.validate_after_patch(&patched).unwrap();
            patched.as_object_mut().unwrap().remove("stream_options");
            positive.value.validate_after_patch(&patched).unwrap();
        } else if wire == UpstreamProtocol::Openai {
            assert_eq!(
                positive.value.payload()["stream_options"]["include_usage"],
                true
            );
            assert!(
                positive
                    .summary
                    .facts
                    .iter()
                    .any(|fact| fact.semantic_unit == TransformSemanticUnit::Usage
                        && fact.action == TransformAction::Synthesize
                        && fact.reason_code == TransformReasonCode::PolicyOverride)
            );
        }
        cells += 1;
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 6);
}

#[test]
fn native_compatible_chat_still_rejects_malformed_known_message_shapes() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::OpenaiCompatible,
        api_id: ChannelApiId::ChatCompletions,
    };
    for message in [
        json!(42),
        json!({"role":42,"content":"hi"}),
        json!({"role":"user","content":{"PRIVATE_BODY_MARKER":true}}),
        json!({"role":"user","content":[42]}),
        json!({"role":"user","content":[{"type":42}]}),
        json!({"role":"user","content":[{"type":"text","text":42}]}),
        json!({"role":"user","content":[{"type":"image_url","image_url":{"url":"not an image"}}]}),
        json!({"role":"user","content":[{"type":"image_url","image_url":{"url":"https://example.com/image.png","detail":42}}]}),
        json!({"role":"user","content":[{"type":"input_audio","input_audio":{"data":"ZmFrZQ==","format":42}}]}),
        json!({"role":"user","content":[{"type":"file","file":{"file_data":"ZmFrZQ==","file_id":"file-123","filename":"fixture.pdf"}}]}),
        json!({"role":"assistant","content":[{"type":"refusal","refusal":42}]}),
    ] {
        for candidate in targets() {
            for stream in [false, true] {
                let mut payload = text_request(DownstreamProtocol::Openai);
                payload["messages"] = json!([message]);
                payload["stream"] = json!(stream);
                let failure = assess(payload, DownstreamProtocol::Openai, candidate, stream)
                    .expect_err(
                        "open extensions do not authorize malformed known protocol positions",
                    );
                assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
                assert_eq!(
                    failure.reason_code,
                    TransformReasonCode::InvalidProtocolShape
                );
                assert!(!format!("{failure:?}").contains("PRIVATE_BODY_MARKER"));
            }
        }
    }
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["messages"][0]["future_extension"] = json!({"PRIVATE_BODY_MARKER":true});
    let positive = assess(payload.clone(), DownstreamProtocol::Openai, target, false).unwrap();
    assert_eq!(positive.value.payload()["messages"], payload["messages"]);
    for part in [
        json!({"type":"text","text":"","PRIVATE_BODY_MARKER":true}),
        json!({"type":"future_content","PRIVATE_BODY_MARKER":{"type":42}}),
    ] {
        payload["messages"][0]["content"] = json!([part]);
        let positive = assess(payload.clone(), DownstreamProtocol::Openai, target, false).unwrap();
        assert_eq!(positive.value.payload()["messages"], payload["messages"]);
        positive
            .value
            .validate_after_patch(positive.value.payload())
            .unwrap();
        for bad_part in [
            json!(42),
            json!({"type":"text","text":42}),
            json!({"type":"image_url","image_url":{"url":"https://example.com/image.png","detail":42}}),
        ] {
            let mut patched = positive.value.payload().clone();
            patched["messages"][0]["content"] = json!([bad_part]);
            let before = patched.clone();
            positive
                .value
                .validate_after_patch(&patched)
                .expect_err("known content shape must be rechecked without rewriting after Patch");
            assert_eq!(patched, before);
        }
    }
}

fn media_request(source: DownstreamProtocol, kind: &str, stream: bool) -> Value {
    let mut payload = text_request(source);
    let mime = match kind {
        "image" => "image/png",
        "pdf" => "application/pdf",
        "audio" => "audio/wav",
        _ => unreachable!(),
    };
    let data_url = format!("data:{mime};base64,ZmFrZQ==");
    match source {
        DownstreamProtocol::Openai => {
            let part = match kind {
                "image" => json!({"type":"image_url","image_url":{"url":data_url}}),
                "pdf" => {
                    json!({"type":"file","file":{"file_data":"ZmFrZQ==","filename":"fixture.pdf"}})
                }
                "audio" => {
                    json!({"type":"input_audio","input_audio":{"data":"ZmFrZQ==","format":"wav"}})
                }
                _ => unreachable!(),
            };
            payload["messages"] = json!([{"role":"user","content":[part]}]);
        }
        DownstreamProtocol::Responses => {
            let part = match kind {
                "image" => json!({"type":"input_image","image_url":data_url}),
                "pdf" => json!({"type":"input_file","file_data":data_url,"filename":"fixture.pdf"}),
                "audio" => {
                    json!({"type":"input_audio","input_audio":{"data":"ZmFrZQ==","format":"wav"}})
                }
                _ => unreachable!(),
            };
            payload["input"] = json!([{"type":"message","role":"user","content":[part]}]);
        }
        DownstreamProtocol::Anthropic => {
            assert_ne!(
                kind, "audio",
                "the public Messages contract has no portable audio block"
            );
            let mut part = json!({"type":if kind == "image" { "image" } else { "document" },"source":{"type":"base64","media_type":mime,"data":"ZmFrZQ=="}});
            if kind == "pdf" {
                part["title"] = json!("fixture.pdf");
            }
            payload["messages"] = json!([{"role":"user","content":[part]}]);
        }
        DownstreamProtocol::Gemini => {
            let mut inline = json!({"mimeType":mime,"data":"ZmFrZQ=="});
            if kind == "pdf" {
                inline["displayName"] = json!("fixture.pdf");
            }
            payload["contents"] = json!([{"role":"user","parts":[{"inlineData":inline}]}]);
        }
    }
    if source != DownstreamProtocol::Gemini {
        payload["stream"] = json!(stream);
    }
    payload
}

fn assert_materialized_media(wire: UpstreamProtocol, body: &Value, kind: &str) {
    let media = match wire {
        UpstreamProtocol::Openai => &body["messages"][0]["content"][0],
        UpstreamProtocol::Responses => &body["input"][0]["content"][0],
        UpstreamProtocol::Anthropic => &body["messages"][0]["content"][0],
        UpstreamProtocol::Gemini => &body["contents"][0]["parts"][0],
    };
    match (wire, kind) {
        (UpstreamProtocol::Openai, "image") => {
            assert_eq!(media["image_url"]["url"], "data:image/png;base64,ZmFrZQ==")
        }
        (UpstreamProtocol::Responses, "image") => {
            assert_eq!(media["image_url"], "data:image/png;base64,ZmFrZQ==")
        }
        (UpstreamProtocol::Openai, "pdf") => {
            assert_eq!(media["file"]["file_data"], "ZmFrZQ==");
            assert_eq!(media["file"]["filename"], "fixture.pdf");
        }
        (UpstreamProtocol::Responses, "pdf") => {
            assert_eq!(media["file_data"], "data:application/pdf;base64,ZmFrZQ==");
            assert_eq!(media["filename"], "fixture.pdf");
        }
        (UpstreamProtocol::Openai | UpstreamProtocol::Responses, "audio") => {
            assert_eq!(media["input_audio"]["data"], "ZmFrZQ==");
            assert_eq!(media["input_audio"]["format"], "wav");
        }
        (UpstreamProtocol::Anthropic, "image" | "pdf") => {
            assert_eq!(media["source"]["data"], "ZmFrZQ==");
            assert_eq!(
                media["source"]["media_type"],
                if kind == "image" {
                    "image/png"
                } else {
                    "application/pdf"
                }
            );
        }
        (UpstreamProtocol::Gemini, _) => {
            assert_eq!(media["inlineData"]["data"], "ZmFrZQ==");
            assert_eq!(
                media["inlineData"]["mimeType"],
                match kind {
                    "image" => "image/png",
                    "pdf" => "application/pdf",
                    "audio" => "audio/wav",
                    _ => unreachable!(),
                }
            );
        }
        _ => panic!("unsupported materialized media {wire:?}/{kind}"),
    }
}

#[test]
fn all_generation_apis_preserve_media_bytes_and_refuse_unmapped_media_or_remote_state() {
    let mut cells = 0;
    for target in targets() {
        let wire = target
            .definition()
            .unwrap()
            .request_contract
            .wire_protocol();
        for source in SOURCES {
            for stream in [false, true] {
                for kind in ["image", "pdf", "audio"] {
                    if source == DownstreamProtocol::Anthropic && kind == "audio" {
                        continue;
                    }
                    let mut payload = media_request(source, kind, stream);
                    if target.channel_type == ChannelType::Siliconflow {
                        match source {
                            DownstreamProtocol::Responses => {
                                payload.as_object_mut().unwrap().remove("max_output_tokens");
                            }
                            DownstreamProtocol::Gemini => {
                                payload["generationConfig"]
                                    .as_object_mut()
                                    .unwrap()
                                    .remove("maxOutputTokens");
                            }
                            _ => {}
                        }
                    }
                    let result = assess(payload, source, target, stream);
                    if matches!(
                        target.channel_type,
                        ChannelType::Deepseek | ChannelType::Clinepass | ChannelType::Siliconflow
                    ) && kind != "image"
                    {
                        let failure =
                            result.expect_err("this channel excludes audio and document inputs");
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
                    } else if kind == "audio" && wire == UpstreamProtocol::Anthropic
                        || kind == "pdf"
                            && target.channel_type == ChannelType::Gemini
                            && wire == UpstreamProtocol::Openai
                    {
                        let failure = result.expect_err(
                            "unmapped media must reject rather than be replaced by text or omitted",
                        );
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                        assert_eq!(
                            failure.reason_code,
                            if wire == UpstreamProtocol::Anthropic {
                                TransformReasonCode::UnsupportedContent
                            } else {
                                TransformReasonCode::InvalidProtocolShape
                            }
                        );
                    } else {
                        let positive = result.unwrap_or_else(|failure| {
                            panic!("{kind} {source:?}->{target:?}/{stream}: {failure:?}")
                        });
                        assert_materialized_media(wire, positive.value.payload(), kind);
                        positive
                            .value
                            .validate_after_patch(positive.value.payload())
                            .unwrap();
                        if kind == "pdf"
                            && wire == UpstreamProtocol::Gemini
                            && source != DownstreamProtocol::Gemini
                        {
                            assert!(positive.summary.facts.iter().any(|fact| fact.reason_code
                                == TransformReasonCode::MediaFilenameNotPortable
                                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                                && fact.action == TransformAction::Drop));
                        }
                    }
                    cells += 1;
                }
            }
        }
        for source in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Gemini,
        ] {
            for stream in [false, true] {
                let mut payload = text_request(source);
                if target.channel_type == ChannelType::Siliconflow {
                    match source {
                        DownstreamProtocol::Responses => {
                            payload.as_object_mut().unwrap().remove("max_output_tokens");
                        }
                        DownstreamProtocol::Gemini => {
                            payload["generationConfig"]
                                .as_object_mut()
                                .unwrap()
                                .remove("maxOutputTokens");
                        }
                        _ => {}
                    }
                }
                match source {
                    DownstreamProtocol::Openai => {
                        payload["messages"] = json!([{"role":"user","content":[{"type":"file","file":{"file_id":"file-PRIVATE_MEDIA_MARKER"}}]}])
                    }
                    DownstreamProtocol::Responses => {
                        payload["input"] = json!([{"type":"message","role":"user","content":[{"type":"input_file","file_id":"file-PRIVATE_MEDIA_MARKER"}]}])
                    }
                    DownstreamProtocol::Gemini => {
                        payload["contents"] = json!([{"role":"user","parts":[{"fileData":{"mimeType":"image/png","fileUri":"https://generativelanguage.googleapis.com/v1beta/files/PRIVATE_MEDIA_MARKER"}}]}])
                    }
                    _ => unreachable!(),
                }
                if source != DownstreamProtocol::Gemini {
                    payload["stream"] = json!(stream);
                }
                let result = assess(payload.clone(), source, target, stream);
                let expected_refusal = source == DownstreamProtocol::Gemini
                    && wire != UpstreamProtocol::Gemini
                    || matches!(
                        target.channel_type,
                        ChannelType::Deepseek | ChannelType::Clinepass | ChannelType::Siliconflow
                    )
                    || source != DownstreamProtocol::Gemini
                        && (matches!(wire, UpstreamProtocol::Anthropic | UpstreamProtocol::Gemini)
                            || target.channel_type == ChannelType::Gemini);
                if expected_refusal {
                    let failure = result.expect_err(
                        "remote file state must not become a download, upload or text reference",
                    );
                    assert!(!format!("{failure:?}").contains("PRIVATE_MEDIA_MARKER"));
                } else {
                    let positive = result.unwrap();
                    match wire {
                        UpstreamProtocol::Openai => assert_eq!(
                            positive.value.payload()["messages"][0]["content"][0]["file"]["file_id"],
                            "file-PRIVATE_MEDIA_MARKER"
                        ),
                        UpstreamProtocol::Responses => assert_eq!(
                            positive.value.payload()["input"][0]["content"][0]["file_id"],
                            "file-PRIVATE_MEDIA_MARKER"
                        ),
                        UpstreamProtocol::Gemini => {
                            assert_eq!(positive.value.payload()["contents"], payload["contents"])
                        }
                        _ => unreachable!(),
                    }
                }
                cells += 1;
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 28);
}
