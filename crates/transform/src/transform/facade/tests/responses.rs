use super::*;

#[test]
fn qualitative_reasoning_controls_from_all_public_wires_reach_responses_with_expected_loss() {
    let openai = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","messages":[{"role":"user","content":"hello"}],
            "reasoning_effort":"medium"
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("OpenAI qualitative effort must reach Responses");
    assert_eq!(openai.value["reasoning"]["effort"], "medium");
    assert!(openai.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ReasoningContent
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Synthesize
            && fact.reason_code == TransformReasonCode::UnsupportedReasoning
            && fact.safe_summary.is_none()
    }));

    for (thinking, output_config, expected) in [
        (json!({"type":"adaptive"}), json!({"effort":"low"}), "low"),
        (
            json!({"type":"enabled","budget_tokens":1024}),
            json!(null),
            "high",
        ),
        (json!({"type":"disabled"}), json!(null), "none"),
        (json!({"type":"adaptive"}), json!({"effort":"max"}), "xhigh"),
    ] {
        let anthropic = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "model":"claude","max_tokens":4096,
                "messages":[{"role":"user","content":"hello"}],
                "thinking":thinking,"output_config":output_config
            }),
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("Anthropic qualitative reasoning must reach Responses");
        assert_eq!(anthropic.value["reasoning"]["effort"], expected);
        assert!(anthropic.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.safe_summary.is_none()
        }));
    }

    for (thinking_config, expected) in [
        (json!({"thinkingLevel":"minimal"}), Some("minimal")),
        (
            json!({"thinkingLevel":"high","includeThoughts":true}),
            Some("high"),
        ),
        (json!({"thinkingBudget":0}), Some("none")),
    ] {
        let gemini = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "contents":[{"role":"user","parts":[{"text":"hello"}]}],
                "generationConfig":{"thinkingConfig":thinking_config}
            }),
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("Gemini qualitative reasoning must reach Responses");
        assert_eq!(
            gemini
                .value
                .pointer("/reasoning/effort")
                .and_then(Value::as_str),
            expected
        );
        assert!(gemini.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.safe_summary.is_none()
        }));
    }

    let native = json!({
        "model":"gpt-5","input":"hello","reasoning":{"effort":"xhigh","summary":"detailed"}
    });
    let responses = transform_request_data(
        &crate::test_transform_context(),
        native.clone(),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("Responses native reasoning must remain same-wire");
    assert_eq!(responses.value["reasoning"], native["reasoning"]);
    assert!(!responses.summary.facts.iter().any(|fact| matches!(
        fact.outcome,
        TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
    )));
}

#[test]
fn reasoning_conflicts_and_invalid_controls_fail_closed_for_the_responses_target() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[],"reasoning_effort":"extreme"}),
            TransformReasonCode::InvalidProtocolShape,
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":64,"messages":[],
                "thinking":{"type":"disabled"},"output_config":{"effort":"high"}
            }),
            TransformReasonCode::UnsupportedReasoning,
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[],"generationConfig":{"thinkingConfig":{"thinkingBudget":128}}
            }),
            TransformReasonCode::UnsupportedReasoning,
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[],"generationConfig":{"thinkingConfig":{"thinkingLevel":"low","thinkingBudget":0}}
            }),
            TransformReasonCode::InvalidProtocolShape,
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[],"generationConfig":{"thinkingConfig":{"includeThoughts":"yes"}}
            }),
            TransformReasonCode::InvalidProtocolShape,
        ),
    ];
    for (protocol, request, expected_reason) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect_err("invalid or contradictory reasoning control must reject");
        assert_eq!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput,
            "{protocol:?}"
        );
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::ReasoningContent,
            "{protocol:?}"
        );
        assert_eq!(failure.reason_code, expected_reason, "{protocol:?}");
    }

    let native = transform_request_data(
        &crate::test_transform_context(),
        json!({"model":"gpt-5","input":"hello","reasoning":{"effort":"extreme"}}),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("same-wire remains transparent until final validation");
    let final_error = validate_final_generation_request(
        &native.value,
        UpstreamProtocol::Responses,
        &ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        },
    )
    .expect_err("invalid native Responses effort must fail final validation");
    assert_eq!(final_error.path, "/reasoning/effort");
}

#[test]
fn portable_multimodal_inputs_from_all_public_wires_reach_responses_natively() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":[
                    {"type":"image_url","image_url":{"url":"https://example.com/a.png","detail":"high"}},
                    {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}},
                    {"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}},
                    {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}},
                    {"type":"file","file":{"file_id":"file_same_target"}}
                ]}]
            }),
            false,
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5","input":[{"type":"message","role":"user","content":[
                    {"type":"input_image","image_url":"data:image/webp;base64,ZmFrZQ==","detail":"low"},
                    {"type":"input_audio","input_audio":{"data":"SUQz","format":"mp3"}},
                    {"type":"input_file","filename":"notes.md","file_data":"IyBub3Rlcw=="},
                    {"type":"input_file","file_id":"file_same_target"}
                ]}]
            }),
            false,
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                    {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"ZmFrZQ=="}},
                    {"type":"image","source":{"type":"url","url":"https://example.com/a.webp"}},
                    {"type":"document","source":{"type":"base64","media_type":"text/csv","data":"YSxi"},"title":"table.csv"}
                ]}]
            }),
            false,
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[{"role":"user","parts":[
                    {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ==","displayName":"preview.png"}},
                    {"inlineData":{"mimeType":"audio/mpeg","data":"SUQz","displayName":"voice.mp3"}},
                    {"inlineData":{"mimeType":"application/json","data":"e30=","displayName":"data.json"}},
                    {"fileData":{"mimeType":"image/jpeg","fileUri":"https://example.com/a.jpg","displayName":"preview.jpg"}}
                ]}]
            }),
            true,
        ),
    ];

    for (protocol, request, expects_loss) in cases {
        let mut transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("portable multimodal input must reach Responses");
        if transformed.value["model"] == "" {
            transformed.value["model"] = json!("materialized-target-model");
        }
        validate_final_generation_request(
            &transformed.value,
            UpstreamProtocol::Responses,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
        )
        .expect("encoded Responses media must pass the final target boundary");

        let parts = transformed.value["input"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find_map(|item| item.get("content").and_then(Value::as_array))
            })
            .expect("Responses target must receive typed message content");
        assert!(
            parts.iter().any(|part| part["type"] == "input_image"),
            "{protocol:?}"
        );
        assert!(
            parts.iter().any(|part| part["type"] == "input_file"),
            "{protocol:?}"
        );
        if protocol != DownstreamProtocol::Anthropic {
            assert!(
                parts.iter().any(|part| part["type"] == "input_audio"),
                "{protocol:?}"
            );
        }
        if protocol == DownstreamProtocol::Openai {
            assert!(
                parts
                    .iter()
                    .any(|part| { part["type"] == "input_image" && part["detail"] == "high" })
            );
        }
        let has_loss = transformed.summary.facts.iter().any(|fact| {
            matches!(
                fact.outcome,
                TransformOutcomeKind::ControlledLossMinor
                    | TransformOutcomeKind::ControlledLossMajor
            )
        });
        assert_eq!(has_loss, expects_loss, "{protocol:?}");
        if protocol == DownstreamProtocol::Gemini {
            assert!(transformed.summary.facts.iter().any(|fact| {
                fact.semantic_unit == TransformSemanticUnit::Metadata
                    && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                    && fact.action == TransformAction::Drop
                    && fact.safe_summary.is_none()
            }));
            assert!(!transformed.value.to_string().contains("displayName"));
        }
        assert!(
            transformed
                .summary
                .facts
                .iter()
                .all(|fact| fact.safe_summary.is_none())
        );
    }
}

#[test]
fn anthropic_media_cache_hint_is_dropped_with_payload_free_diagnostics_for_responses() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"claude","max_tokens":64,"messages":[{"role":"user","content":[{
                "type":"image",
                "source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="},
                "cache_control":{"type":"ephemeral"}
            }]}]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("cache metadata loss must remain sendable");
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::Metadata
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.safe_summary.is_none()
    }));
    assert!(!transformed.value.to_string().contains("cache_control"));
    assert_eq!(
        transformed.value["input"][0]["content"][0]["type"],
        "input_image"
    );
}

#[test]
fn responses_target_media_contract_rejects_unportable_shapes_without_payloads() {
    const PRIVATE_MARKER: &str = "responses-media-private-marker";
    let cross_wire_cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PRIVATE_MARKER}")}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"file","file":{"filename":"payload.exe","file_data":"AA=="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"assistant","content":[
                {"type":"image_url","image_url":{"url":"https://example.com/a.png"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                {"type":"document","source":{"type":"file","file_id":PRIVATE_MARKER},"title":"remote.pdf"}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"video/mp4","data":"ZmFrZQ==","displayName":"clip.mp4"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"application/octet-stream","data":"AA==","displayName":"blob.bin"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"fileData":{"mimeType":"application/pdf","fileUri":format!("https://generativelanguage.googleapis.com/v1beta/files/{PRIVATE_MARKER}")}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"model","parts":[
                {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ=="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"executableCode":{"language":"python","code":PRIVATE_MARKER}}
            ]}]}),
        ),
    ];
    for (protocol, request) in cross_wire_cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect_err("unportable media must fail before target send");
        assert!(
            !format!("{failure:?}").contains(PRIVATE_MARKER),
            "{protocol:?}"
        );
    }

    let native_cases = [
        json!({"model":"gpt-5","input":[{"role":"user","content":[
            {"type":"input_image","image_url":"https://example.com/a.png","file_id":"file_same_target"}
        ]}]}),
        json!({"model":"gpt-5","input":[{"role":"assistant","content":[
            {"type":"input_audio","input_audio":{"data":"AA==","format":"wav"}}
        ]}]}),
        json!({"model":"gpt-5","input":[{"role":"user","content":[
            {"type":"input_file","filename":"","file_data":"JVBERi0="}
        ]}]}),
        json!({"model":"gpt-5","input":[{"role":"user","content":[
            {"type":"input_file","filename":"remote.pdf","file_url":format!("https://example.com/{PRIVATE_MARKER}.pdf")}
        ]}]}),
        json!({"model":"gpt-5","input":[{"role":"user","content":[
            {"type":"input_file","filename":"payload.bin","file_data":"data:application/octet-stream;base64,AA=="}
        ]}]}),
    ];
    for request in native_cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            DownstreamProtocol::Responses,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("same-wire remains transparent until final validation");
        let error = validate_final_generation_request(
            &transformed.value,
            UpstreamProtocol::Responses,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
        )
        .expect_err("unportable native media must fail the final boundary");
        assert!(!format!("{error:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn responses_native_media_output_item_is_transparent_same_wire_and_rejected_cross_wire() {
    const PRIVATE_MARKER: &str = "responses-image-output-private-marker";
    let source = json!({
        "id":"resp_media","object":"response","created_at":1,"status":"completed",
        "model":"gpt-5","output":[{
            "type":"image_generation_call","id":"ig_1","status":"completed",
            "result":PRIVATE_MARKER
        }],
        "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2,
                 "input_tokens_details":{"cached_tokens":0},
                 "output_tokens_details":{"reasoning_tokens":0}}
    });
    let native = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Responses,
        DownstreamProtocol::Responses,
    )
    .expect("native media output remains same-wire transparent");
    assert_eq!(native.value.0, source);

    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let failure = transform_result(
            &crate::test_transform_context(),
            source.clone(),
            UpstreamProtocol::Responses,
            downstream,
        )
        .expect_err("native media output must fail closed cross-wire");
        assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::ResponsesUnknownItem
        );
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnknownSemanticUnit
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn responses_structured_outputs_preserve_json_object_and_schema_contracts() {
    let json_object = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5",
            "input":"answer as JSON",
            "text":{"format":{"type":"json_object"}}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Responses JSON object mode must map to OpenAI");
    assert_eq!(
        json_object.value["response_format"],
        json!({"type":"json_object"})
    );

    let schema = json!({
        "type":"object",
        "properties":{"answer":{"type":"string","minLength":2}},
        "required":["answer"],
        "additionalProperties":false
    });
    let json_schema = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5",
            "input":"answer as JSON",
            "text":{"format":{
                "type":"json_schema",
                "name":"answer_contract",
                "description":"A stable answer",
                "schema":schema,
                "strict":true
            }}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Responses JSON schema must map to OpenAI");

    assert_eq!(
        json_schema.value["response_format"],
        json!({
            "type":"json_schema",
            "json_schema":{
                "name":"answer_contract",
                "description":"A stable answer",
                "schema":schema,
                "strict":true
            }
        })
    );
}

#[test]
fn structured_outputs_from_all_public_wires_reach_responses_with_stable_names_and_loss() {
    let schema = json!({
        "type":"object",
        "properties":{"answer":{"type":"string","minLength":2}},
        "required":["answer"],
        "additionalProperties":false
    });
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":"answer as JSON"}],
                "response_format":{"type":"json_schema","json_schema":{
                    "name":"answer_contract","description":"A stable answer",
                    "schema":schema,"strict":true
                }}
            }),
            Some("answer_contract"),
            false,
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5","input":"answer as JSON","text":{"format":{
                    "type":"json_schema","name":"answer_contract",
                    "description":"A stable answer","schema":schema,"strict":true
                }}
            }),
            Some("answer_contract"),
            false,
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":128,
                "messages":[{"role":"user","content":"answer as JSON"}],
                "output_config":{"format":{"type":"json_schema","schema":schema}}
            }),
            None,
            true,
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[{"role":"user","parts":[{"text":"answer as JSON"}]}],
                "generationConfig":{"responseFormat":{"text":{
                    "mimeType":"application/json","schema":{
                        "type":"object","propertyOrdering":["answer"],
                        "properties":{"answer":{
                            "type":"string","minLength":2,"propertyOrdering":[]
                        }},
                        "required":["answer"],"additionalProperties":false
                    }
                }}}
            }),
            None,
            true,
        ),
    ];

    for (protocol, request, expected_name, expects_loss) in cases {
        let first = transform_request_data(
            &crate::test_transform_context(),
            request.clone(),
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("portable structured output must reach Responses");
        let second = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("stable structured output must repeat");
        let format = &first.value["text"]["format"];
        assert_eq!(format["type"], "json_schema", "{protocol:?}");
        assert_eq!(format["strict"], true, "{protocol:?}");
        assert_eq!(
            format["schema"]["properties"]["answer"]["minLength"], 2,
            "{protocol:?}"
        );
        assert_eq!(format["name"], second.value["text"]["format"]["name"]);
        match expected_name {
            Some(expected_name) => {
                assert_eq!(format["name"], expected_name, "{protocol:?}");
                assert_eq!(format["description"], "A stable answer", "{protocol:?}");
            }
            None => assert!(
                format["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("cyder_schema_")),
                "{protocol:?}"
            ),
        }
        if protocol == DownstreamProtocol::Gemini {
            assert!(!format["schema"].to_string().contains("propertyOrdering"));
        }
        let has_loss = first.summary.facts.iter().any(|fact| {
            matches!(
                fact.outcome,
                TransformOutcomeKind::ControlledLossMinor
                    | TransformOutcomeKind::ControlledLossMajor
            )
        });
        assert_eq!(has_loss, expects_loss, "{protocol:?}");
        assert!(
            first
                .summary
                .facts
                .iter()
                .all(|fact| fact.safe_summary.is_none())
        );
    }

    for (protocol, request) in [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":"json"}],
                   "response_format":{"type":"json_object"}}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":"json","text":{"format":{"type":"json_object"}}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[{"text":"json"}]}],
                   "generationConfig":{"responseMimeType":"application/json"}}),
        ),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("json_object mode must reach Responses");
        assert_eq!(transformed.value["text"]["format"]["type"], "json_object");
    }
}

#[test]
fn responses_target_structured_output_rejects_conflicts_and_invalid_core_shapes() {
    const PRIVATE_MARKER: &str = "responses-structured-private-marker";
    let cross_wire_cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[],
                   "response_format":{"type":"grammar","grammar":PRIVATE_MARKER}}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[],"response_format":{"type":"json_schema",
                   "json_schema":{"name":"","schema":{"private":PRIVATE_MARKER},"strict":true}}}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[],"response_format":{"type":"json_schema",
                   "json_schema":{"name":"valid_name","schema":[PRIVATE_MARKER],"strict":true}}}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[],
                   "output_config":{"format":{"type":"grammar","grammar":PRIVATE_MARKER}}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[],"generationConfig":{"responseMimeType":"text/x.enum",
                   "responseSchema":{"private":PRIVATE_MARKER}}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[],"generationConfig":{"responseMimeType":"application/json",
                   "responseSchema":{"private":PRIVATE_MARKER},
                   "responseJsonSchema":{"private":PRIVATE_MARKER}}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[],"generationConfig":{"responseFormat":{"text":{
                   "mimeType":"application/json","schema":[PRIVATE_MARKER]}},
                   "responseMimeType":"application/json"}}),
        ),
    ];
    for (protocol, request) in cross_wire_cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect_err("invalid structured output must fail before target send");
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::StructuredOutput,
            "{protocol:?}"
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }

    let native_cases = [
        json!({"model":"gpt-5","input":"json","text":{"format":{
            "type":"grammar","grammar":PRIVATE_MARKER}}}),
        json!({"model":"gpt-5","input":"json","text":{"format":{
            "type":"json_schema","name":"","schema":{"private":PRIVATE_MARKER}}}}),
        json!({"model":"gpt-5","input":"json","text":{"format":{
            "type":"json_schema","name":"valid_name","schema":[PRIVATE_MARKER]}}}),
        json!({"model":"gpt-5","input":"json","text":{"format":{
            "type":"json_object","schema":{"private":PRIVATE_MARKER}}}}),
        json!({"model":"gpt-5","input":"json","response_format":{
            "type":"json_schema","private":PRIVATE_MARKER}}),
    ];
    for request in native_cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            DownstreamProtocol::Responses,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("same-wire remains transparent until final validation");
        let error = validate_final_generation_request(
            &transformed.value,
            UpstreamProtocol::Responses,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
        )
        .expect_err("invalid native structured output must fail final validation");
        assert!(!format!("{error:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn responses_target_enforces_store_false_and_preserves_same_wire_extensions() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt",
            "input": "hello",
            "vendor_extension": {"preserved": true}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("stateless same-wire Responses request should pass");

    assert_eq!(transformed.value["store"], false);
    assert_eq!(transformed.value["vendor_extension"]["preserved"], true);
}

#[test]
fn responses_target_enforces_store_false_for_all_downstream_protocols() {
    for (protocol, request) in [
        (
            DownstreamProtocol::Openai,
            json!({
                "model": "gpt",
                "messages": [{"role": "user", "content": "hello"}]
            }),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model": "gpt", "input": "hello"}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model": "claude",
                "max_tokens": 16,
                "messages": [{"role": "user", "content": "hello"}]
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents": [{"role": "user", "parts": [{"text": "hello"}]}]}),
        ),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .unwrap_or_else(|failure| panic!("{protocol:?}: {failure:?}"));
        assert_eq!(transformed.value["store"], false, "{protocol:?}");
    }
}

#[test]
fn responses_target_rejects_stateful_controls_without_payload_diagnostics() {
    for (field, value) in [
        ("store", json!(true)),
        (
            "previous_response_id",
            json!("response-state-private-marker"),
        ),
        (
            "conversation",
            json!({"id": "conversation-state-private-marker"}),
        ),
        ("background", json!(true)),
    ] {
        let mut request = json!({
            "model": "gpt",
            "input": "prompt-private-marker"
        });
        request[field] = value;
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            DownstreamProtocol::Responses,
            UpstreamProtocol::Responses,
            false,
        )
        .expect_err("stateful Responses request must be rejected");

        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(failure.reason_code, TransformReasonCode::PolicyOverride);
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::RequestEnvelope
        );
        let diagnostic = format!("{failure:?}");
        for marker in [
            "prompt-private-marker",
            "response-state-private-marker",
            "conversation-state-private-marker",
        ] {
            assert!(!diagnostic.contains(marker), "{field}: {marker}");
        }
    }
}

#[test]
fn portable_tool_lifecycles_from_all_public_wires_reach_responses_with_stable_pairing() {
    for choice in ["none", "auto", "required"] {
        let transformed = transform_request_data(&crate::test_transform_context(),
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":"lookup"}],
                "tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object"}}}],
                "tool_choice":choice
            }),
            DownstreamProtocol::Openai,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("portable scalar tool choice must reach Responses");
        assert_eq!(transformed.value["tool_choice"], choice);
    }

    let openai = transform_request_data(&crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "messages": [
                {"role":"assistant","content":null,"tool_calls":[
                    {"id":"call-weather","type":"function","function":{"name":"weather","arguments":"{\"city\":\"Paris\"}"}},
                    {"id":"call-time","type":"function","function":{"name":"time","arguments":"{\"zone\":\"UTC\"}"}}
                ]},
                {"role":"tool","tool_call_id":"call-weather","content":"{\"temp\":21}"},
                {"role":"tool","tool_call_id":"call-time","content":"12:00"}
            ],
            "tools": [
                {"type":"function","function":{"name":"weather","description":"lookup weather","parameters":{"type":"object"},"strict":true}},
                {"type":"function","function":{"name":"time","parameters":{"type":"object"},"strict":false}}
            ],
            "tool_choice":{"type":"allowed_tools","allowed_tools":{"mode":"required","tools":[
                {"type":"function","function":{"name":"weather"}},
                {"type":"function","function":{"name":"time"}}
            ]}},
            "parallel_tool_calls": false
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("OpenAI portable tool lifecycle must reach Responses");
    assert!(!openai.summary.facts.iter().any(|fact| matches!(
        fact.outcome,
        TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
    )));
    assert_eq!(openai.value["tools"][0]["name"], "weather");
    assert_eq!(openai.value["tools"][0]["description"], "lookup weather");
    assert_eq!(
        openai.value["tools"][0]["parameters"],
        json!({"type":"object"})
    );
    assert_eq!(openai.value["tools"][0]["strict"], true);
    assert_eq!(openai.value["tool_choice"]["type"], "allowed_tools");
    assert_eq!(openai.value["tool_choice"]["mode"], "required");
    assert_eq!(openai.value["parallel_tool_calls"], false);
    assert_eq!(openai.value["input"][0]["call_id"], "call-weather");
    assert_eq!(openai.value["input"][1]["call_id"], "call-time");
    assert_eq!(openai.value["input"][2]["call_id"], "call-weather");
    assert_eq!(openai.value["input"][3]["call_id"], "call-time");

    let anthropic = transform_request_data(&crate::test_transform_context(),
        json!({
            "model":"claude-sonnet","max_tokens":64,
            "messages":[
                {"role":"assistant","content":[
                    {"type":"tool_use","id":"tool-weather","name":"weather","input":{"city":"Paris"}},
                    {"type":"tool_use","id":"tool-time","name":"time","input":{"zone":"UTC"}}
                ]},
                {"role":"user","content":[
                    {"type":"tool_result","tool_use_id":"tool-weather","content":{"temp":21}},
                    {"type":"tool_result","tool_use_id":"tool-time","content":"12:00"}
                ]}
            ],
            "tools":[
                {"name":"weather","description":"lookup weather","input_schema":{"type":"object"},"strict":true},
                {"name":"time","input_schema":{"type":"object"},"strict":false}
            ],
            "tool_choice":{"type":"tool","name":"weather","disable_parallel_tool_use":true}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("Anthropic portable tool lifecycle must reach Responses");
    assert!(!anthropic.summary.facts.iter().any(|fact| matches!(
        fact.outcome,
        TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
    )));
    assert_eq!(
        anthropic.value["tool_choice"],
        json!({"type":"function","name":"weather"})
    );
    assert_eq!(anthropic.value["parallel_tool_calls"], false);
    assert_eq!(anthropic.value["input"][0]["call_id"], "tool-weather");
    assert_eq!(anthropic.value["input"][1]["call_id"], "tool-time");
    assert_eq!(anthropic.value["input"][2]["call_id"], "tool-weather");
    assert_eq!(anthropic.value["input"][3]["call_id"], "tool-time");

    let gemini_request = json!({
        "contents":[
            {"role":"model","parts":[
                {"functionCall":{"name":"weather","args":{"city":"Paris"}}},
                {"functionCall":{"name":"time","args":{"zone":"UTC"}}}
            ]},
            {"role":"user","parts":[
                {"functionResponse":{"name":"weather","response":{"temp":21}}},
                {"functionResponse":{"name":"time","response":{"result":"12:00"}}}
            ]}
        ],
        "tools":[{"functionDeclarations":[
            {"name":"weather","description":"lookup weather","parameters":{"type":"object"}},
            {"name":"time","parameters":{"type":"object"}}
        ]}],
        "toolConfig":{"functionCallingConfig":{"mode":"ANY","allowedFunctionNames":["weather","time"]}}
    });
    let gemini = transform_request_data(
        &crate::test_transform_context(),
        gemini_request.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("Gemini portable tool lifecycle must reach Responses");
    let repeated_gemini = transform_request_data(
        &crate::test_transform_context(),
        gemini_request,
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("repeated Gemini portable tool lifecycle must reach Responses");
    assert!(gemini.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.reason_code == TransformReasonCode::SyntheticCorrelationId
            && matches!(
                fact.semantic_unit,
                TransformSemanticUnit::ToolCall | TransformSemanticUnit::ToolResult
            )
            && fact.safe_summary.is_none()
    }));
    assert_eq!(gemini.value["tool_choice"]["type"], "allowed_tools");
    assert_eq!(gemini.value["tool_choice"]["mode"], "required");
    assert_eq!(
        gemini.value["input"][0]["call_id"],
        repeated_gemini.value["input"][0]["call_id"]
    );
    assert_eq!(
        gemini.value["input"][1]["call_id"],
        repeated_gemini.value["input"][1]["call_id"]
    );
    assert_eq!(
        gemini.value["input"][0]["call_id"],
        gemini.value["input"][2]["call_id"]
    );
    assert_eq!(
        gemini.value["input"][1]["call_id"],
        gemini.value["input"][3]["call_id"]
    );

    let responses = transform_request_data(&crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":[
                {"type":"function_call","id":"fc-weather","call_id":"response-weather","name":"weather","arguments":"{\"city\":\"Paris\"}"},
                {"type":"function_call_output","id":"fco-weather","call_id":"response-weather","output":{"temp":21}}
            ],
            "tools":[{"type":"function","name":"weather","description":"lookup weather","parameters":{"type":"object"},"strict":true}],
            "tool_choice":"required","parallel_tool_calls":false
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("Responses portable tool lifecycle must remain same-wire");
    assert_eq!(responses.value["input"][0]["call_id"], "response-weather");
    assert_eq!(responses.value["input"][1]["call_id"], "response-weather");
    assert!(!responses.summary.facts.iter().any(|fact| matches!(
        fact.outcome,
        TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
    )));
}

#[test]
fn explicit_tool_error_state_refuses_unmapped_wires_without_inferencing_business_error_keys() {
    let request = json!({
        "model":"claude-sonnet","max_tokens":64,
        "messages":[{"role":"user","content":[{
            "type":"tool_result","tool_use_id":"call_1",
            "content":{"code":"not_found"},"is_error":true
        }]}]
    });
    for target in [
        UpstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        UpstreamProtocol::Gemini,
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request.clone(),
            DownstreamProtocol::Anthropic,
            target,
            false,
        )
        .expect_err("explicit tool error state has no equivalent target control");
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
        assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolResult);
    }
    let native = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("native tool error control remains supported")
    .value;
    assert_eq!(native, request);

    for invalid in [json!(42), json!("true"), json!({}), Value::Null] {
        let mut malformed = request.clone();
        malformed["messages"][0]["content"][0]["is_error"] = invalid;
        for target in [
            UpstreamProtocol::Openai,
            UpstreamProtocol::Responses,
            UpstreamProtocol::Anthropic,
            UpstreamProtocol::Gemini,
        ] {
            let failure = transform_request_data(
                &crate::test_transform_context(),
                malformed.clone(),
                DownstreamProtocol::Anthropic,
                target,
                false,
            )
            .expect_err("known explicit error flag shape must not be ignored");
            assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::InvalidProtocolShape
            );
            assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolResult);
        }
    }

    let business = json!({"error":{"code":"not_found"}});
    let anthropic = transform_request_data(
        &crate::test_transform_context(),
        json!({"model":"source","input":[{"type":"function_call_output","call_id":"call_1","output":business}]}),
        DownstreamProtocol::Responses, UpstreamProtocol::Anthropic, false,
    ).expect("business error key is not an explicit protocol failure control").value;
    let block = &anthropic["messages"][0]["content"][0];
    assert_ne!(block["is_error"], json!(true));
    assert_eq!(
        serde_json::from_str::<Value>(block["content"].as_str().unwrap()).unwrap(),
        business
    );
}
