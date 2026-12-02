use super::*;

#[test]
fn qualitative_reasoning_controls_from_all_public_wires_reach_anthropic_with_expected_loss() {
    for (effort, thinking_type, target_effort) in [
        ("none", "disabled", None),
        ("minimal", "adaptive", Some("low")),
        ("low", "adaptive", Some("low")),
        ("medium", "adaptive", Some("medium")),
        ("high", "adaptive", Some("high")),
        ("xhigh", "adaptive", Some("xhigh")),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":"hello"}],
                "reasoning_effort":effort
            }),
            DownstreamProtocol::Openai,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("OpenAI qualitative reasoning must reach Anthropic");
        assert_eq!(transformed.value["thinking"]["type"], thinking_type);
        assert_eq!(
            transformed
                .value
                .pointer("/output_config/effort")
                .and_then(Value::as_str),
            target_effort
        );
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.safe_summary.is_none()
        }));
        let mut materialized = transformed.value.clone();
        materialized["model"] = json!("claude-sonnet");
        validate_final_generation_request_for_downstream(
            &materialized,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Anthropic,
            &ChannelApiIdentity {
                channel_type: ChannelType::Anthropic,
                api_id: ChannelApiId::Messages,
            },
        )
        .expect("mapped OpenAI reasoning must pass final Anthropic validation");
    }

    let responses = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":"hello",
            "reasoning":{"effort":"xhigh","summary":"detailed"}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("Responses qualitative reasoning must reach Anthropic");
    assert_eq!(responses.value["thinking"]["type"], "adaptive");
    assert_eq!(responses.value["output_config"]["effort"], "xhigh");
    assert!(responses.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ReasoningContent
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.safe_summary.is_none()
    }));

    for (thinking_config, thinking_type, target_effort) in [
        (json!({"thinkingLevel":"minimal"}), "adaptive", Some("low")),
        (json!({"thinkingLevel":"low"}), "adaptive", Some("low")),
        (
            json!({"thinkingLevel":"medium"}),
            "adaptive",
            Some("medium"),
        ),
        (json!({"thinkingLevel":"high"}), "adaptive", Some("high")),
        (json!({"thinkingBudget":0}), "disabled", None),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "contents":[{"role":"user","parts":[{"text":"hello"}]}],
                "generationConfig":{"thinkingConfig":thinking_config}
            }),
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("Gemini qualitative reasoning must reach Anthropic");
        assert_eq!(transformed.value["thinking"]["type"], thinking_type);
        assert_eq!(
            transformed
                .value
                .pointer("/output_config/effort")
                .and_then(Value::as_str),
            target_effort
        );
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.safe_summary.is_none()
        }));
    }

    let native = json!({
        "model":"claude","max_tokens":4096,
        "messages":[{"role":"user","content":"hello"}],
        "thinking":{"type":"enabled","budget_tokens":1024},
        "output_config":{"effort":"max"}
    });
    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        native.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("Anthropic native thinking must remain same-wire");
    assert_eq!(same_wire.value, native);
    assert!(!same_wire.summary.facts.iter().any(|fact| matches!(
        fact.outcome,
        TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
    )));
}

#[test]
fn anthropic_target_encodes_images_pdfs_and_text_documents_natively() {
    let openai = transform_request_data(&crate::test_transform_context(),
        json!({
            "model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":"https://images.example.com/photo.webp","detail":"high"}},
                {"type":"image_url","image_url":{"url":"data:image/jpeg;base64,ZmFrZQ=="}},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}},
                {"type":"image_url","image_url":{"url":"data:image/gif;base64,ZmFrZQ=="}},
                {"type":"image_url","image_url":{"url":"data:image/webp;base64,ZmFrZQ=="}},
                {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}}
            ]}]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("OpenAI portable media must map to Anthropic");
    validate_final_generation_request_for_downstream(
        &openai.value,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("encoded OpenAI media must pass the Anthropic final boundary");
    let openai_blocks = openai.value["messages"][0]["content"]
        .as_array()
        .expect("Anthropic native content blocks");
    assert!(openai_blocks.iter().any(|block| {
        block["type"] == "image"
            && block["source"]
                == json!({"type":"url","url":"https://images.example.com/photo.webp"})
    }));
    let image_mimes = openai_blocks
        .iter()
        .filter(|block| block["type"] == "image" && block["source"]["type"] == "base64")
        .filter_map(|block| block["source"]["media_type"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        image_mimes,
        ["image/gif", "image/jpeg", "image/png", "image/webp"]
            .into_iter()
            .collect()
    );
    assert!(openai_blocks.iter().any(|block| {
        block["type"] == "document"
            && block["title"] == "report.pdf"
            && block["source"]["type"] == "base64"
            && block["source"]["media_type"] == "application/pdf"
    }));
    assert!(openai.summary.facts.iter().any(|fact| {
        fact.reason_code == TransformReasonCode::UnsupportedImageDetail
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.safe_summary.is_none()
    }));

    let responses = transform_request_data(&crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":[{"type":"message","role":"user","content":[
                {"type":"input_file","filename":"remote.pdf","file_url":"https://files.example.com/remote.pdf"},
                {"type":"input_file","filename":"notes.txt","file_data":"cGxhaW4="},
                {"type":"input_file","filename":"notes.md","file_data":"IyB0aXRsZQ=="},
                {"type":"input_file","filename":"table.csv","file_data":"YSxi"},
                {"type":"input_file","filename":"data.json","file_data":"e30="}
            ]}]
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("Responses portable documents must map to Anthropic");
    validate_final_generation_request_for_downstream(
        &responses.value,
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("encoded Responses documents must pass the Anthropic final boundary");
    let response_blocks = responses.value["messages"][0]["content"]
        .as_array()
        .expect("Anthropic document blocks");
    assert!(response_blocks.iter().any(|block| {
        block["type"] == "document"
            && block["title"] == "remote.pdf"
            && block["source"] == json!({"type":"url","url":"https://files.example.com/remote.pdf"})
    }));
    let text_documents = response_blocks
        .iter()
        .filter(|block| block["type"] == "document" && block["source"]["type"] == "text")
        .collect::<Vec<_>>();
    assert_eq!(text_documents.len(), 4);
    assert!(text_documents.iter().all(|block| {
        block["source"]["media_type"] == "text/plain"
            && block["source"]["data"].is_string()
            && block["title"].is_string()
    }));
    assert!(responses.summary.facts.iter().any(|fact| {
        fact.reason_code == TransformReasonCode::TextDocumentMimeNormalized
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.safe_summary.is_none()
    }));

    let mut gemini = transform_request_data(&crate::test_transform_context(),
        json!({"contents":[{"role":"user","parts":[
            {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ=="}},
            {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0=","displayName":"inline.pdf"}},
            {"fileData":{"mimeType":"application/pdf","fileUri":"https://files.example.com/remote.pdf","displayName":"remote.pdf"}}
        ]}]}),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("Gemini portable media must map to Anthropic");
    gemini.value["model"] = json!("claude-target");
    validate_final_generation_request_for_downstream(
        &gemini.value,
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("encoded Gemini media must pass the Anthropic final boundary");
    let gemini_blocks = gemini.value["messages"][0]["content"]
        .as_array()
        .expect("Anthropic Gemini-derived blocks");
    assert!(gemini_blocks.iter().any(|block| {
        block["type"] == "document"
            && block["title"] == "inline.pdf"
            && block["source"]["type"] == "base64"
    }));
    assert!(gemini_blocks.iter().any(|block| {
        block["type"] == "document"
            && block["title"] == "remote.pdf"
            && block["source"]["type"] == "url"
    }));

    for transformed in [&openai, &responses, &gemini] {
        let serialized = transformed.value.to_string();
        assert!(!serialized.contains("image_url:"));
        assert!(!serialized.contains("file_url:"));
        assert!(!serialized.contains("file_data:"));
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
fn anthropic_target_rejects_unportable_or_illegally_positioned_media_without_payloads() {
    const PRIVATE_MARKER: &str = "anthropic-media-private-marker";
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"file","file":{"file_id":PRIVATE_MARKER}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PRIVATE_MARKER}")}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"assistant","content":[
                {"type":"image_url","image_url":{"url":"https://images.example.com/a.png"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":[{"type":"message","role":"user","content":[
                {"type":"input_file","file_id":PRIVATE_MARKER}
            ]}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":[{"type":"message","role":"user","content":[
                {"type":"input_file","filename":"invalid.txt","file_data":"/w=="}
            ]}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":[{"type":"message","role":"user","content":[
                {"type":"input_file","filename":"payload.exe","file_data":"AA=="}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"audio/mpeg","data":"SUQz"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"video/mp4","data":"ZmFrZQ=="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"application/octet-stream","data":"AA=="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"executableCode":{"language":"python","code":PRIVATE_MARKER}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"model","parts":[
                {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ=="}}
            ]}]}),
        ),
    ];

    for (protocol, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect_err("unportable Anthropic-target media must fail before send");
        assert!(matches!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability
        ));
        assert!(
            !format!("{failure:?}").contains(PRIVATE_MARKER),
            "{protocol:?}"
        );
    }
}

#[test]
fn portable_structured_outputs_from_all_public_wires_reach_anthropic_with_expected_loss() {
    let schema = json!({
        "$defs":{"answer":{"type":"string","minLength":2,"x-opaque":{"keep":true}}},
        "type":"object",
        "properties":{"answer":{"$ref":"#/$defs/answer"}},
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
            schema.clone(),
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5","input":"answer as JSON","text":{"format":{
                    "type":"json_schema","name":"answer_contract",
                    "description":"A stable answer","schema":schema,"strict":false
                }}
            }),
            schema.clone(),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":64,
                "messages":[{"role":"user","content":"answer as JSON"}],
                "output_config":{"format":{"type":"json_schema","schema":schema}}
            }),
            schema.clone(),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[{"role":"user","parts":[{"text":"answer as JSON"}]}],
                "generationConfig":{"responseJsonSchema":{
                    "$defs":{"answer":{"type":"string","minLength":2,
                        "propertyOrdering":[],"x-opaque":{"keep":true}}},
                    "type":"object","propertyOrdering":["answer"],
                    "properties":{"answer":{"$ref":"#/$defs/answer"}},
                    "required":["answer"],"additionalProperties":false
                },"responseMimeType":"application/json"}
            }),
            schema.clone(),
        ),
    ];

    for (protocol, request, expected_schema) in cases {
        let mut transformed = transform_request_data(
            &crate::test_transform_context(),
            request.clone(),
            protocol,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("portable JSON schema must map to Anthropic");
        if protocol == DownstreamProtocol::Anthropic {
            assert_eq!(transformed.value, request);
        } else if transformed.value["model"] == "" {
            transformed.value["model"] = json!("claude-target");
        }
        validate_final_generation_request_for_downstream(
            &transformed.value,
            protocol,
            UpstreamProtocol::Anthropic,
            &ChannelApiIdentity {
                channel_type: ChannelType::Anthropic,
                api_id: ChannelApiId::Messages,
            },
        )
        .expect("Anthropic structured target must pass final validation");

        let format = &transformed.value["output_config"]["format"];
        assert_eq!(format["type"], "json_schema", "{protocol:?}");
        assert_eq!(format["schema"], expected_schema, "{protocol:?}");
        assert!(format.get("name").is_none(), "{protocol:?}");
        assert!(format.get("description").is_none(), "{protocol:?}");
        assert!(format.get("strict").is_none(), "{protocol:?}");
        assert!(
            transformed
                .summary
                .facts
                .iter()
                .all(|fact| fact.safe_summary.is_none())
        );

        let controlled = transformed
            .summary
            .facts
            .iter()
            .filter(|fact| {
                matches!(
                    fact.outcome,
                    TransformOutcomeKind::ControlledLossMinor
                        | TransformOutcomeKind::ControlledLossMajor
                )
            })
            .collect::<Vec<_>>();
        if protocol == DownstreamProtocol::Anthropic {
            assert!(controlled.is_empty(), "same-wire schema must be full");
        } else {
            assert!(controlled.iter().any(|fact| {
                fact.reason_code == TransformReasonCode::StructuredOutputMetadataDropped
                    && fact.action == TransformAction::Drop
            }));
        }
        let property_ordering_losses = controlled
            .iter()
            .filter(|fact| fact.reason_code == TransformReasonCode::GeminiPropertyOrderingDropped)
            .count();
        assert_eq!(
            property_ordering_losses,
            usize::from(protocol == DownstreamProtocol::Gemini),
            "{protocol:?}"
        );
        assert!(!format["schema"].to_string().contains("propertyOrdering"));
    }
}

#[test]
fn anthropic_target_rejects_non_schema_conflicts_and_invalid_structured_shapes() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":"json"}],
                "response_format":{"type":"json_object"}}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":"json",
                "text":{"format":{"type":"json_object"}}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[{"text":"json"}]}],
                "generationConfig":{"responseMimeType":"application/json"}}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":"json"}],
                "response_format":{"type":"grammar","grammar":"private-schema-marker"}}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":"json",
                "text":{"format":{"type":"grammar","grammar":"private-schema-marker"}}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[{"text":"json"}]}],
            "generationConfig":{
                "responseFormat":{"text":{"mimeType":"application/json","schema":{"type":"object"}}},
                "responseJsonSchema":{"private":"private-schema-marker"}
            }}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":"json"}],
            "response_format":{"type":"json_schema","json_schema":{
                "name":"answer_contract","schema":["private-schema-marker"]
            }}}),
        ),
    ];

    for (protocol, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect_err("non-portable structured output must fail before send");
        assert!(matches!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability
        ));
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::StructuredOutput
        );
        assert!(!format!("{failure:?}").contains("private-schema-marker"));
    }

    let invalid_native = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"claude","max_tokens":64,
            "messages":[{"role":"user","content":"json"}],
            "output_config":{"format":{"type":"json_schema","schema":[]}}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("same-wire remains raw until final validation");
    validate_final_generation_request_for_downstream(
        &invalid_native.value,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect_err("invalid native schema must fail final validation");

    let patched_cross = json!({
        "model":"claude-target","max_tokens":64,
        "messages":[{"role":"user","content":"json"}],
        "output_config":{"format":{
            "type":"json_schema","schema":{"type":"object"},"strict":true
        }}
    });
    validate_final_generation_request_for_downstream(
        &patched_cross,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect_err("cross-wire Patch must not add unsupported structured metadata");
}

#[test]
fn portable_tool_choices_to_anthropic_preserve_none_named_allowed_and_parallel_semantics() {
    let cases = [
        (json!("none"), "none", None, 2),
        (json!("auto"), "auto", None, 2),
        (json!("required"), "any", None, 2),
        (
            json!({"type":"function","function":{"name":"weather"}}),
            "tool",
            Some("weather"),
            2,
        ),
        (
            json!({"type":"allowed_tools","allowed_tools":{"mode":"auto","tools":[
                {"type":"function","function":{"name":"weather"}}
            ]}}),
            "auto",
            None,
            1,
        ),
        (
            json!({"type":"allowed_tools","allowed_tools":{"mode":"required","tools":[
                {"type":"function","function":{"name":"time"}}
            ]}}),
            "any",
            None,
            1,
        ),
    ];

    for (source_choice, target_choice, target_name, tool_count) in cases {
        let transformed = transform_request_data(&crate::test_transform_context(),
            json!({
                "model":"gpt-5",
                "messages":[{"role":"user","content":"lookup"}],
                "tools":[
                    {"type":"function","function":{"name":"weather","description":"weather lookup","parameters":{"type":"object"},"strict":true}},
                    {"type":"function","function":{"name":"time","description":"time lookup","parameters":{"type":"object"},"strict":false}}
                ],
                "tool_choice":source_choice,
                "parallel_tool_calls":false
            }),
            DownstreamProtocol::Openai,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("portable OpenAI tool choice must reach Anthropic");
        assert_eq!(transformed.value["tool_choice"]["type"], target_choice);
        assert_eq!(
            transformed.value["tool_choice"]["disable_parallel_tool_use"],
            true
        );
        assert_eq!(
            transformed.value["tools"].as_array().map(Vec::len),
            Some(tool_count)
        );
        if let Some(name) = target_name {
            assert_eq!(transformed.value["tool_choice"]["name"], name);
        }
        assert!(!transformed.summary.facts.iter().any(|fact| matches!(
            fact.outcome,
            TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
        )));
        let mut materialized = transformed.value.clone();
        materialized["model"] = json!("claude-sonnet");
        validate_final_generation_request_for_downstream(
            &materialized,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Anthropic,
            &ChannelApiIdentity {
                channel_type: ChannelType::Anthropic,
                api_id: ChannelApiId::Messages,
            },
        )
        .expect("Anthropic portable tool target must pass final validation");
    }

    let same_wire_none = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"claude-sonnet","max_tokens":64,
            "messages":[{"role":"user","content":"do not call tools"}],
            "tools":[{"name":"weather","input_schema":{"type":"object"}}],
            "tool_choice":{"type":"none","disable_parallel_tool_use":true}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("Anthropic none must remain same-wire");
    assert_eq!(same_wire_none.value["tool_choice"]["type"], "none");
}

#[test]
fn portable_tool_lifecycles_from_all_public_wires_reach_anthropic_with_stable_pairing() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"gpt-5",
                "messages":[
                    {"role":"assistant","tool_calls":[
                        {"id":"call-weather","type":"function","function":{"name":"weather","arguments":"{\"city\":\"Paris\"}"}},
                        {"id":"call-time","type":"function","function":{"name":"time","arguments":"{\"zone\":\"UTC\"}"}}
                    ]},
                    {"role":"tool","tool_call_id":"call-weather","content":"21"},
                    {"role":"tool","tool_call_id":"call-time","content":"12:00"}
                ],
                "tools":[
                    {"type":"function","function":{"name":"weather","description":"weather lookup","parameters":{"type":"object"},"strict":true}},
                    {"type":"function","function":{"name":"time","description":"time lookup","parameters":{"type":"object"},"strict":false}}
                ],
                "tool_choice":{"type":"function","function":{"name":"weather"}},
                "parallel_tool_calls":false
            }),
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5",
                "input":[
                    {"type":"function_call","id":"fc-weather","call_id":"response-weather","name":"weather","arguments":"{\"city\":\"Paris\"}"},
                    {"type":"function_call","id":"fc-time","call_id":"response-time","name":"time","arguments":"{\"zone\":\"UTC\"}"},
                    {"type":"function_call_output","id":"fco-weather","call_id":"response-weather","output":{"temp":21}},
                    {"type":"function_call_output","id":"fco-time","call_id":"response-time","output":"12:00"}
                ],
                "tools":[
                    {"type":"function","name":"weather","description":"weather lookup","parameters":{"type":"object"},"strict":true},
                    {"type":"function","name":"time","description":"time lookup","parameters":{"type":"object"},"strict":false}
                ],
                "tool_choice":{"type":"allowed_tools","mode":"required","tools":[
                    {"type":"function","name":"weather"},{"type":"function","name":"time"}
                ]},
                "parallel_tool_calls":false
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude-sonnet","max_tokens":64,
                "messages":[
                    {"role":"assistant","content":[
                        {"type":"tool_use","id":"anthropic-weather","name":"weather","input":{"city":"Paris"}},
                        {"type":"tool_use","id":"anthropic-time","name":"time","input":{"zone":"UTC"}}
                    ]},
                    {"role":"user","content":[
                        {"type":"tool_result","tool_use_id":"anthropic-weather","content":{"temp":21}},
                        {"type":"tool_result","tool_use_id":"anthropic-time","content":"12:00"},
                        {"type":"text","text":"summarize"}
                    ]}
                ],
                "tools":[
                    {"name":"weather","description":"weather lookup","input_schema":{"type":"object"},"strict":true},
                    {"name":"time","description":"time lookup","input_schema":{"type":"object"},"strict":false}
                ],
                "tool_choice":{"type":"any","disable_parallel_tool_use":true}
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[
                    {"role":"model","parts":[
                        {"functionCall":{"name":"weather","args":{"city":"Paris"}}},
                        {"functionCall":{"name":"time","args":{"zone":"UTC"}}}
                    ]},
                    {"role":"user","parts":[
                        {"text":"summarize"},
                        {"functionResponse":{"name":"weather","response":{"temp":21}}},
                        {"functionResponse":{"name":"time","response":{"result":"12:00"}}}
                    ]}
                ],
                "tools":[{"functionDeclarations":[
                    {"name":"weather","description":"weather lookup","parameters":{"type":"object"}},
                    {"name":"time","description":"time lookup","parameters":{"type":"object"}}
                ]}],
                "toolConfig":{"functionCallingConfig":{"mode":"ANY","allowedFunctionNames":["weather","time"]}}
            }),
        ),
    ];

    for (protocol, request) in cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request.clone(),
            protocol,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("portable tool lifecycle must reach Anthropic");
        let repeated = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("repeated portable tool lifecycle must reach Anthropic");
        let mut materialized = transformed.value.clone();
        materialized["model"] = json!("claude-sonnet");
        validate_final_generation_request_for_downstream(
            &materialized,
            protocol,
            UpstreamProtocol::Anthropic,
            &ChannelApiIdentity {
                channel_type: ChannelType::Anthropic,
                api_id: ChannelApiId::Messages,
            },
        )
        .expect("portable tool lifecycle must pass final Anthropic validation");
        assert_eq!(transformed.value, repeated.value, "{protocol:?}");

        let messages = transformed.value["messages"]
            .as_array()
            .expect("Anthropic target messages");
        let call_ids = messages
            .iter()
            .flat_map(|message| {
                message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|block| {
                        (block["type"] == "tool_use")
                            .then(|| block["id"].as_str())
                            .flatten()
                    })
            })
            .collect::<Vec<_>>();
        let result_ids = messages
            .iter()
            .flat_map(|message| {
                message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|block| {
                        (block["type"] == "tool_result")
                            .then(|| block["tool_use_id"].as_str())
                            .flatten()
                    })
            })
            .collect::<Vec<_>>();
        assert_eq!(call_ids, result_ids, "{protocol:?}");

        if protocol == DownstreamProtocol::Gemini {
            assert!(transformed.summary.facts.iter().any(|fact| {
                fact.reason_code == TransformReasonCode::SyntheticCorrelationId
                    && fact.safe_summary.is_none()
            }));
            let final_user_blocks = messages
                .last()
                .and_then(|message| message["content"].as_array())
                .expect("Gemini result and text target message");
            assert_eq!(final_user_blocks[0]["type"], "tool_result");
            assert_eq!(final_user_blocks[1]["type"], "tool_result");
            assert_eq!(
                final_user_blocks[2],
                json!({"type":"text","text":"summarize"})
            );
        } else if protocol == DownstreamProtocol::Responses {
            assert_eq!(
                transformed
                    .summary
                    .outcome_counts
                    .get(&TransformOutcomeKind::ControlledLossMinor)
                    .copied(),
                Some(4)
            );
            assert_eq!(
                transformed
                    .summary
                    .facts
                    .iter()
                    .filter(|fact| {
                        fact.outcome == TransformOutcomeKind::ControlledLossMinor
                            && fact.semantic_unit == TransformSemanticUnit::Metadata
                            && fact.action == TransformAction::Drop
                            && fact.reason_code == TransformReasonCode::UnsupportedContent
                    })
                    .count(),
                4
            );
        } else {
            assert!(!transformed.summary.facts.iter().any(|fact| matches!(
                fact.outcome,
                TransformOutcomeKind::ControlledLossMinor
                    | TransformOutcomeKind::ControlledLossMajor
            )));
        }
    }
}

#[test]
fn anthropic_target_tool_references_and_result_order_are_strict() {
    let cases = [
        json!({
            "model":"claude","max_tokens":64,
            "messages":[{"role":"assistant","content":[
                {"type":"tool_use","id":"dangling","name":"lookup","input":{}}
            ]}]
        }),
        json!({
            "model":"claude","max_tokens":64,
            "messages":[
                {"role":"assistant","content":[
                    {"type":"tool_use","id":"duplicate","name":"lookup","input":{}},
                    {"type":"tool_use","id":"duplicate","name":"lookup","input":{}}
                ]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"duplicate","content":"ok"}]}
            ]
        }),
        json!({
            "model":"claude","max_tokens":64,
            "messages":[{"role":"user","content":[
                {"type":"tool_result","tool_use_id":"missing","content":"ok"}
            ]}]
        }),
        json!({
            "model":"claude","max_tokens":64,
            "messages":[
                {"role":"assistant","content":[{"type":"tool_use","id":"ordered","name":"lookup","input":{}}]},
                {"role":"user","content":[
                    {"type":"text","text":"too early"},
                    {"type":"tool_result","tool_use_id":"ordered","content":"ok"}
                ]}
            ]
        }),
        json!({
            "model":"claude","max_tokens":64,
            "messages":[
                {"role":"assistant","content":[{"type":"tool_use","name":"lookup","input":{}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"missing","content":"ok"}]}
            ]
        }),
    ];

    for request in cases {
        validate_final_generation_request_for_downstream(
            &request,
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Anthropic,
            &ChannelApiIdentity {
                channel_type: ChannelType::Anthropic,
                api_id: ChannelApiId::Messages,
            },
        )
        .expect_err("invalid tool references must fail before transport");
    }
}
