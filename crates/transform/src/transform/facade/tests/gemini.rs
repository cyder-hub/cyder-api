use super::*;

#[test]
fn test_transform_request_data_openai_to_gemini_facade_smoke() {
    let openai_request = json!({
        "model": "gpt-4",
        "messages": [
            {"role": "system", "content": "You are a helpful assistant."},
            {"role": "user", "content": "What is the weather in Boston?"}
        ],
        "temperature": 0.5,
        "max_tokens": 100,
        "top_p": 0.9,
        "stop": "stop_word"
    });

    let transformed = transform_request_data(
        &crate::test_transform_context(),
        openai_request,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("OpenAI to Gemini request transform must succeed")
    .value;

    assert_eq!(
        transformed,
        json!({
            "systemInstruction": {
                "parts": [{"text": "You are a helpful assistant."}]
            },
            "contents": [
                {
                    "role": "user",
                    "parts": [{"text": "What is the weather in Boston?"}]
                }
            ],
            "generationConfig": {
                "candidateCount": 1,
                "temperature": 0.5,
                "maxOutputTokens": 100,
                "topP": 0.9,
                "stopSequences": ["stop_word"]
            }
        })
    );
}

#[test]
fn openai_to_gemini_single_candidate_and_known_control_rejections_are_explicit() {
    let accepted = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"source",
            "messages":[{"role":"user","content":"hello"}],
            "n":1,
            "logprobs":false,
            "top_logprobs":0,
            "logit_bias":{},
            "max_completion_tokens":33,
            "modalities":["text"]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("semantic no-op controls and n=1 should be accepted");
    assert_eq!(accepted.value["generationConfig"]["candidateCount"], 1);
    assert_eq!(accepted.value["generationConfig"]["maxOutputTokens"], 33);

    for request in [
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"n":2}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"logprobs":true}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"logit_bias":{"1":1}}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"prediction":{"type":"content","content":"private"}}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"modalities":["text","audio"]}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"audio":{"format":"wav","voice":"alloy"}}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"web_search_options":{}}),
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("unrepresentable Gemini request control must reject");
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
        assert!(failure.summary.control_fact().is_some());
    }

    for request in [
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"temperature":-0.1}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"top_p":1.1}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"max_tokens":0}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"max_tokens":1,"max_completion_tokens":1}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"stop":[]}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"presence_penalty":2.1}),
        json!({"model":"source","messages":[{"role":"user","content":"hello"}],"modalities":"text"}),
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("invalid generation control must reject");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
    }

    let failure = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"source",
            "messages":[{"role":"user","content":"hello"}],
            "seed":2147483648_i64
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect_err("Gemini seed outside signed 32-bit range must reject");
    assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::InvalidProtocolShape
    );
}

#[test]
fn gemini_cross_wire_response_rejects_multiple_or_nonzero_candidates_but_same_wire_is_raw() {
    let multiple = json!({
        "candidates":[
            {"index":0,"content":{"role":"model","parts":[{"text":"first"}]},"finishReason":"STOP"},
            {"index":1,"content":{"role":"model","parts":[{"text":"second"}]},"finishReason":"STOP"}
        ]
    });
    let same_wire = transform_result(
        &crate::test_transform_context(),
        multiple.clone(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Gemini,
    )
    .expect("same-wire Gemini multiple candidates must remain transparent");
    assert_eq!(same_wire.value.0, multiple);

    for response in [
        multiple,
        json!({
            "candidates":[
                {"index":1,"content":{"role":"model","parts":[{"text":"only"}]},"finishReason":"STOP"}
            ]
        }),
    ] {
        let failure = transform_result(
            &crate::test_transform_context(),
            response,
            UpstreamProtocol::Gemini,
            DownstreamProtocol::Openai,
        )
        .expect_err("cross-wire Gemini response must contain only candidate index zero");
        assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    }
}

#[test]
fn cross_wire_tools_reach_gemini_but_critical_strict_and_parallel_constraints_refuse() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"source","messages":[{"role":"user","content":"weather"}],
                "tools":[{"type":"function","function":{
                    "name":"weather","description":"lookup","parameters":{"type":"object"},"strict":true
                }}],
                "tool_choice":"auto","parallel_tool_calls":false
            }),
            "AUTO",
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"source","input":"weather",
                "tools":[{"type":"function","name":"weather","description":"lookup","parameters":{"type":"object"},"strict":true}],
                "tool_choice":"required","parallel_tool_calls":false
            }),
            "ANY",
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"source","max_tokens":64,"messages":[{"role":"user","content":"weather"}],
                "tools":[{"name":"weather","description":"lookup","input_schema":{"type":"object"},"strict":true}],
                "tool_choice":{"type":"tool","name":"weather","disable_parallel_tool_use":true}
            }),
            "ANY",
        ),
    ];
    for (protocol, request, expected_mode) in cases {
        let mut portable = request.clone();
        let strict_pointer = match protocol {
            DownstreamProtocol::Openai => "/tools/0/function/strict",
            _ => "/tools/0/strict",
        };
        *portable.pointer_mut(strict_pointer).unwrap() = json!(false);
        if protocol == DownstreamProtocol::Anthropic {
            portable["tool_choice"]
                .as_object_mut()
                .unwrap()
                .remove("disable_parallel_tool_use");
        } else {
            portable
                .as_object_mut()
                .unwrap()
                .remove("parallel_tool_calls");
        }
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            portable.clone(),
            protocol,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect("portable first-round tool request should reach Gemini");
        assert_eq!(
            transformed.value["tools"][0]["functionDeclarations"][0]["name"],
            "weather"
        );
        assert_eq!(
            transformed.value["tools"][0]["functionDeclarations"][0]["parameters"],
            json!({"type":"object"})
        );
        assert_eq!(
            transformed.value["toolConfig"]["functionCallingConfig"]["mode"],
            expected_mode
        );
        for reason_code in [
            TransformReasonCode::ToolStrictnessNotPortable,
            TransformReasonCode::ParallelToolPolicyNotPortable,
        ] {
            let mut critical = portable.clone();
            if reason_code == TransformReasonCode::ToolStrictnessNotPortable {
                *critical.pointer_mut(strict_pointer).unwrap() = json!(true);
            } else if protocol == DownstreamProtocol::Anthropic {
                critical["tool_choice"]["disable_parallel_tool_use"] = json!(true);
            } else {
                critical["parallel_tool_calls"] = json!(false);
            }
            let failure = transform_request_data(
                &crate::test_transform_context(),
                critical,
                protocol,
                UpstreamProtocol::Gemini,
                false,
            )
            .expect_err("critical explicit tool semantics cannot be downgraded to minor loss");
            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
            assert_eq!(failure.reason_code, reason_code);
            assert!(failure.summary.facts.iter().any(|fact| {
                fact.semantic_unit == TransformSemanticUnit::ToolDefinitions
                    && fact.outcome == TransformOutcomeKind::ExplicitReject
                    && fact.action == TransformAction::Reject
                    && fact.reason_code == reason_code
                    && fact.safe_summary.is_none()
            }));
            assert!(!failure.summary.facts.iter().any(|fact| {
                fact.reason_code == reason_code
                    && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            }));
        }
    }

    let native = json!({
        "contents":[{"role":"user","parts":[{"text":"weather"}]}],
        "tools":[{"functionDeclarations":[{"name":"weather","parametersJsonSchema":{"type":"object","x-future":true}}]}],
        "toolConfig":{"functionCallingConfig":{"mode":"VALIDATED","allowedFunctionNames":["weather"],"futureChoice":true}},
        "futureToolRoot":true
    });
    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        native.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("native Gemini tools must remain raw");
    assert_eq!(same_wire.value, native);
}

#[test]
fn gemini_target_final_validation_is_future_tolerant_same_wire_and_fail_closed_cross_wire() {
    const PRIVATE_MARKER: &str = "gemini-target-private-marker";
    validate_final_generation_request_for_downstream(
        &json!({
            "contents":[{"role":"future-role","parts":[{"futurePart":{"opaque":PRIVATE_MARKER}}]}],
            "generationConfig":{"candidateCount":3,"futureConfig":true},
            "cachedContent":"cachedContents/future",
            "futureRoot":true
        }),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        &ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        },
    )
    .expect("same-wire future Gemini fields must remain transparent");

    validate_final_generation_request_for_downstream(
        &json!({
            "contents":[{"role":"user","parts":[{"text":"hello","futureMetadata":true}]}],
            "generationConfig":{"candidateCount":1},
            "futureRoot":true
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        &ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        },
    )
    .expect("ordinary unknown fields must not form a recursive closed schema");

    for (payload, expected_path) in [
        (
            json!({"contents":[{"role":"user","parts":[{"futurePart":PRIVATE_MARKER}]}],"generationConfig":{"candidateCount":1}}),
            "/contents/*/parts/*",
        ),
        (
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"candidateCount":1,"thinkingConfig":{"thinkingBudget":1,"thinkingLevel":"low"}}}),
            "/generationConfig/thinkingConfig",
        ),
        (
            json!({"model":PRIVATE_MARKER,"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"candidateCount":1}}),
            "/model",
        ),
    ] {
        let error = validate_final_generation_request_for_downstream(
            &payload,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            &ChannelApiIdentity {
                channel_type: ChannelType::Gemini,
                api_id: ChannelApiId::GenerateContent,
            },
        )
        .expect_err("registered Gemini target conflict must fail closed");
        assert_eq!(error.path, expected_path);
        assert!(!error.to_string().contains(PRIVATE_MARKER));
    }
}

#[test]
fn anthropic_exact_reasoning_budget_survives_unified_ir_to_gemini_target() {
    let source: crate::transform::providers::anthropic::AnthropicRequestPayload =
        serde_json::from_value(json!({
            "model":"claude-source",
            "max_tokens":4096,
            "messages":[{"role":"user","content":"reason"}],
            "thinking":{"type":"enabled","budget_tokens":2048}
        }))
        .expect("Anthropic request");
    let unified: crate::transform::unified::UnifiedRequest = source.into();
    assert_eq!(unified.reasoning_budget_tokens, Some(2048));
    let target: crate::transform::providers::gemini::GeminiRequestPayload = unified.into();
    let target = serde_json::to_value(target).expect("Gemini target JSON");

    assert_eq!(
        target["generationConfig"],
        json!({
            "candidateCount":1,
            "maxOutputTokens":4096,
            "thinkingConfig":{"thinkingBudget":2048,"includeThoughts":true}
        })
    );
    validate_final_generation_request_for_downstream(
        &target,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Gemini,
        &ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        },
    )
    .expect("typed exact budget must produce one legal Gemini thinking form");
}

#[test]
fn gemini_thought_responses_use_reasoning_channels_without_text_downgrade() {
    const REASONING: &str = "private-gemini-reasoning-marker";
    const SIGNATURE: &str = "private-gemini-reasoning-signature";
    let source = json!({
        "responseId":"gemini-reasoning-response",
        "candidates":[{"index":0,"content":{"role":"model","parts":[
            {"text":REASONING,"thought":true,"thoughtSignature":SIGNATURE},{"text":"public answer"}
        ]},"finishReason":"STOP"}],
        "usageMetadata":{"promptTokenCount":1,"candidatesTokenCount":2,"totalTokenCount":3}
    });

    let openai = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Openai,
    )
    .expect("Gemini thought must reach OpenAI reasoning_content");
    assert_eq!(
        openai
            .value
            .0
            .pointer("/choices/0/message/reasoning_content"),
        Some(&json!(REASONING))
    );
    assert_eq!(
        openai.value.0.pointer("/choices/0/message/content"),
        Some(&json!("public answer"))
    );

    let responses = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Responses,
    )
    .expect("Gemini thought must reach a Responses reasoning item");
    assert!(responses.value.0.to_string().contains(REASONING));
    assert!(
        responses
            .value
            .0
            .to_string()
            .contains("\"type\":\"reasoning\"")
    );

    let anthropic = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Anthropic,
    )
    .expect("Gemini thought must reach an Anthropic thinking block");
    assert_eq!(
        anthropic.value.0.pointer("/content/0/type"),
        Some(&json!("thinking"))
    );
    assert_eq!(
        anthropic.value.0.pointer("/content/0/thinking"),
        Some(&json!(REASONING))
    );

    for transformed in [openai, responses, anthropic] {
        assert!(!transformed.value.0.to_string().contains(SIGNATURE));
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.reason_code == TransformReasonCode::ThoughtSignatureNotPortable
                && fact.safe_summary.is_none()
        }));
        assert!(!transformed.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && matches!(
                    fact.outcome,
                    TransformOutcomeKind::ControlledLossMajor | TransformOutcomeKind::FatalError
                )
        }));
    }

    let same_wire = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Gemini,
    )
    .expect("Gemini thought response must remain raw same-wire");
    assert_eq!(same_wire.value.0, source);
}

#[test]
fn portable_cross_wire_media_maps_to_exact_gemini_inline_data() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":[
                    {"type":"image_url","image_url":{"url":"data:image/jpg;charset=utf-8;base64,ZmFrZQ==","detail":"high"}},
                    {"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}},
                    {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}}
                ]}]
            }),
            vec!["image/jpeg", "audio/wav", "application/pdf"],
            vec![
                TransformReasonCode::MediaDetailNotPortable,
                TransformReasonCode::MediaDataUrlParametersNotPortable,
                TransformReasonCode::MediaFilenameNotPortable,
            ],
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5","input":[{"role":"user","content":[
                    {"type":"input_image","image_url":"data:image/gif;base64,ZmFrZQ==","detail":"low"},
                    {"type":"input_audio","input_audio":{"data":"SUQz","format":"mp3"}},
                    {"type":"input_file","filename":"report.pdf","file_data":"data:application/pdf;name=report.pdf;base64,JVBERi0="}
                ]}]
            }),
            vec!["image/gif", "audio/mpeg", "application/pdf"],
            vec![
                TransformReasonCode::MediaDetailNotPortable,
                TransformReasonCode::MediaFilenameNotPortable,
            ],
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                    {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"ZmFrZQ=="}},
                    {"type":"image","source":{"type":"base64","media_type":"image/webp","data":"ZmFrZQ=="}},
                    {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="},"title":"report.pdf"}
                ]}]
            }),
            vec!["image/jpeg", "image/webp", "application/pdf"],
            vec![TransformReasonCode::MediaFilenameNotPortable],
        ),
    ];

    for (source, request, expected_mimes, expected_losses) in cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect("portable user media must reach Gemini inlineData");
        validate_final_generation_request_for_downstream(
            &transformed.value,
            source,
            UpstreamProtocol::Gemini,
            &ChannelApiIdentity {
                channel_type: ChannelType::Gemini,
                api_id: ChannelApiId::GenerateContent,
            },
        )
        .expect("portable media must pass the Gemini final boundary");

        let inline_parts = transformed.value["contents"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|content| content["parts"].as_array().into_iter().flatten())
            .filter_map(|part| part.get("inlineData"))
            .collect::<Vec<_>>();
        assert_eq!(inline_parts.len(), expected_mimes.len(), "{source:?}");
        assert_eq!(
            inline_parts
                .iter()
                .filter_map(|part| part["mimeType"].as_str())
                .collect::<Vec<_>>(),
            expected_mimes,
            "{source:?}"
        );
        assert!(inline_parts.iter().all(|part| {
            part.as_object().is_some_and(|object| {
                object.len() == 2 && object.contains_key("mimeType") && object.contains_key("data")
            })
        }));
        for reason in expected_losses {
            assert!(
                transformed.summary.facts.iter().any(|fact| {
                    fact.reason_code == reason
                        && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                        && fact.action == TransformAction::Drop
                        && fact.safe_summary.is_none()
                }),
                "{source:?}/{reason:?}: {:?}",
                transformed.summary.facts
            );
        }
    }
}

#[test]
fn gemini_target_media_rejects_remote_video_unknown_mime_and_illegal_roles() {
    const PRIVATE_MARKER: &str = "gemini-media-private-marker";
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":format!("https://private.invalid/{PRIVATE_MARKER}.png")}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":[{"role":"user","content":[
                {"type":"input_video","video_url":format!("https://private.invalid/{PRIVATE_MARKER}.mp4")}
            ]}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":[{"role":"user","content":[
                {"type":"input_file","filename":"blob.bin","file_data":"data:application/octet-stream;base64,AA=="}
            ]}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"assistant","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}
            ]}]}),
        ),
    ];

    for (source, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("unportable or illegally positioned media must fail closed");
        assert!(matches!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability
        ));
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn gemini_structured_output_preserves_constraints_and_drops_only_property_ordering() {
    let request = json!({
        "contents":[{"role":"user","parts":[{"text":"answer as JSON"}]}],
        "generationConfig":{
            "responseMimeType":"application/json",
            "responseJsonSchema":{
                "type":"object",
                "propertyOrdering":["answer"],
                "properties":{"answer":{"type":"string","minLength":2}},
                "required":["answer"],
                "additionalProperties":false
            }
        }
    });
    let first = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Gemini structured output must map to OpenAI");
    let second = transform_request_data(
        &crate::test_transform_context(),
        request,
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("repeated Gemini structured output must map identically");

    let definition = &first.value["response_format"]["json_schema"];
    assert_eq!(
        definition["name"],
        second.value["response_format"]["json_schema"]["name"]
    );
    assert!(definition["schema"].get("propertyOrdering").is_none());
    assert_eq!(
        definition["schema"]["properties"]["answer"]["minLength"],
        json!(2)
    );
    assert_eq!(definition["schema"]["additionalProperties"], json!(false));
    assert!(first.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.semantic_unit == TransformSemanticUnit::StructuredOutput
    }));

    let current_format = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "contents":[{"role":"user","parts":[{"text":"answer as JSON"}]}],
            "generationConfig":{"responseFormat":{"text":{
                "mimeType":"application/json",
                "schema":{"type":"object","properties":{"ok":{"type":"boolean"}}}
            }}}
        }),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("current Gemini responseFormat must map to OpenAI");
    assert_eq!(
        current_format.value["response_format"]["json_schema"]["schema"]["properties"]["ok"]["type"],
        json!("boolean")
    );
}

#[test]
fn gemini_structured_output_combines_with_tools_reasoning_media_and_stream() {
    let schema = json!({
        "type":"object",
        "properties":{"answer":{"type":"string","x-future":true}},
        "required":["answer"]
    });
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","stream":true,
            "messages":[{"role":"user","content":[
                {"type":"text","text":"inspect"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}
            ]}],
            "tools":[{"type":"function","function":{
                "name":"lookup","parameters":{"type":"object"},"strict":false
            }}],
            "reasoning_effort":"high",
            "response_format":{"type":"json_schema","json_schema":{
                "name":"answer_contract","schema":schema,"strict":true
            }}
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        true,
    )
    .expect("registered advanced controls must compose structurally");
    validate_final_generation_request_for_downstream(
        &transformed.value,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        &ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        },
    )
    .expect("combined advanced request must pass Gemini final validation");
    assert_eq!(
        transformed.value["generationConfig"]["responseJsonSchema"],
        schema
    );
    assert_eq!(
        transformed.value["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "high"
    );
    assert!(transformed.value["tools"].is_array());
    assert!(
        transformed.value["contents"][0]["parts"]
            .as_array()
            .is_some_and(|parts| { parts.iter().any(|part| part.get("inlineData").is_some()) })
    );
}

#[test]
fn test_transform_result_openai_to_gemini_facade_smoke() {
    let openai_result = json!({
      "id": "chatcmpl-123",
      "object": "chat.completion",
      "created": 1677652288,
      "model": "gpt-3.5-turbo-0125",
      "choices": [{
        "index": 0,
        "message": {
          "role": "assistant",
          "content": "Hello there! How can I help you today?"
        },
        "finish_reason": "stop"
      }],
      "usage": {
        "prompt_tokens": 9,
        "completion_tokens": 12,
        "total_tokens": 21
      }
    });

    let transformed = transform_result(
        &crate::test_transform_context(),
        openai_result,
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    )
    .expect("OpenAI to Gemini response transform must succeed");
    let (transformed, projection_usage) = transformed.value;

    assert_eq!(
        transformed,
        json!({
          "responseId": "chatcmpl-123",
          "candidates": [
            {
              "index": 0,
              "content": {
                "parts": [{"text": "Hello there! How can I help you today?"}],
                "role": "model"
              },
              "finishReason": "STOP"
            }
          ]
        })
    );
    assert_eq!(
        projection_usage,
        Some(crate::transform::unified::UnifiedUsage {
            input_tokens: 9,
            output_tokens: 12,
            total_tokens: 21,
            ..Default::default()
        })
    );
}
