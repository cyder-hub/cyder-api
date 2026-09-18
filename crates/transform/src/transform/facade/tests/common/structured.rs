use super::*;

#[test]
fn anthropic_structured_output_synthesizes_a_stable_openai_name() {
    let request = json!({
        "model":"claude",
        "max_tokens":128,
        "messages":[{"role":"user","content":"answer as JSON"}],
        "output_config":{"format":{
            "type":"json_schema",
            "schema":{
                "type":"object",
                "properties":{"answer":{"type":"string","pattern":"^[A-Z]+$"}},
                "required":["answer"],
                "additionalProperties":false
            }
        }}
    });
    let first = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Anthropic structured output must map to OpenAI");
    let second = transform_request_data(
        &crate::test_transform_context(),
        request,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("repeated Anthropic structured output must map identically");

    let first_definition = &first.value["response_format"]["json_schema"];
    let second_definition = &second.value["response_format"]["json_schema"];
    assert_eq!(first_definition["name"], second_definition["name"]);
    assert!(
        first_definition["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("cyder_schema_"))
    );
    assert_eq!(first_definition["strict"], json!(true));
    assert_eq!(
        first_definition["schema"]["properties"]["answer"]["pattern"],
        json!("^[A-Z]+$")
    );
    assert!(first.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Synthesize
            && fact.semantic_unit == TransformSemanticUnit::StructuredOutput
    }));
}

#[test]
fn anthropic_structured_output_combines_with_tools_thinking_and_stream() {
    let schema = json!({
        "type":"object",
        "properties":{"answer":{"type":"string"}},
        "required":["answer"],
        "additionalProperties":false
    });
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","messages":[{"role":"user","content":"answer"}],
            "max_tokens":128,"stream":true,"reasoning_effort":"high",
            "tools":[{"type":"function","function":{
                "name":"lookup","description":"Lookup","parameters":{"type":"object"},"strict":true
            }}],
            "tool_choice":"auto","parallel_tool_calls":false,
            "response_format":{"type":"json_schema","json_schema":{
                "name":"answer_contract","description":"A stable answer",
                "schema":schema,"strict":true
            }}
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        true,
    )
    .expect("structured output must combine with tools, thinking, and streaming");
    assert_eq!(transformed.value["stream"], true);
    assert_eq!(transformed.value["thinking"], json!({"type":"adaptive"}));
    assert_eq!(transformed.value["tools"][0]["name"], "lookup");
    assert_eq!(
        transformed.value["output_config"],
        json!({
            "effort":"high",
            "format":{"type":"json_schema","schema":schema}
        })
    );
    validate_final_generation_request_for_downstream(
        &transformed.value,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("combined Anthropic target must pass final validation");

    let disabled = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":"answer",
            "reasoning":{"effort":"none"},
            "text":{"format":{"type":"json_schema","name":"answer_contract",
                "schema":{"type":"object"},"strict":true}}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("disabled thinking may be combined with structured output");
    assert_eq!(disabled.value["thinking"], json!({"type":"disabled"}));
    assert!(disabled.value["output_config"].get("effort").is_none());
    assert_eq!(
        disabled.value["output_config"]["format"],
        json!({"type":"json_schema","schema":{"type":"object"}})
    );
}

#[test]
fn grammar_non_json_and_conflicting_structured_formats_fail_closed() {
    const PRIVATE_MARKER: &str = "structured-private-marker";
    let cases = [
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5",
                "input":"hello",
                "text":{"format":{"type":"grammar","grammar":PRIVATE_MARKER}}
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude",
                "max_tokens":64,
                "messages":[{"role":"user","content":"hello"}],
                "output_config":{"format":{"type":"grammar","grammar":PRIVATE_MARKER}}
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[{"role":"user","parts":[{"text":"hello"}]}],
                "generationConfig":{
                    "responseMimeType":"text/x.enum",
                    "responseSchema":{"description":PRIVATE_MARKER}
                }
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[{"role":"user","parts":[{"text":"hello"}]}],
                "generationConfig":{
                    "responseMimeType":"application/json",
                    "responseSchema":{"description":PRIVATE_MARKER},
                    "responseJsonSchema":{"description":PRIVATE_MARKER}
                }
            }),
        ),
    ];

    for (source, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Openai,
            false,
        )
        .expect_err("unrepresentable structured output must reject");
        assert!(matches!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability
        ));
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::StructuredOutput
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn three_cross_wire_structured_outputs_use_only_gemini_response_json_schema() {
    let schema = json!({
        "$defs":{"answer":{"type":"string","x-future":{"keep":true}}},
        "type":"object",
        "properties":{"answer":{"$ref":"#/$defs/answer"}},
        "required":["answer"],
        "additionalProperties":false
    });
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":"json"}],
                "response_format":{"type":"json_schema","json_schema":{
                    "name":"answer_contract","description":"private outer description",
                    "schema":schema,"strict":true
                }}
            }),
            TransformReasonCode::StructuredOutputOuterMetadataNotPortable,
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5","input":"json","text":{"format":{
                    "type":"json_schema","name":"answer_contract",
                    "description":"private outer description","schema":schema,"strict":true
                }}
            }),
            TransformReasonCode::StructuredOutputOuterMetadataNotPortable,
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":64,"messages":[{"role":"user","content":"json"}],
                "output_config":{"format":{"type":"json_schema","schema":schema}}
            }),
            TransformReasonCode::StructuredOutputEnvelopeNotPortable,
        ),
    ];

    for (source, request, expected_reason) in cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect("portable schema must reach Gemini");
        validate_final_generation_request_for_downstream(
            &transformed.value,
            source,
            UpstreamProtocol::Gemini,
            &ChannelApiIdentity {
                channel_type: ChannelType::Gemini,
                api_id: ChannelApiId::GenerateContent,
            },
        )
        .expect("structured Gemini body must pass final validation");
        let config = &transformed.value["generationConfig"];
        assert_eq!(config["responseMimeType"], "application/json", "{source:?}");
        assert_eq!(config["responseJsonSchema"], schema, "{source:?}");
        assert!(config.get("responseSchema").is_none(), "{source:?}");
        assert!(config.get("responseFormat").is_none(), "{source:?}");
        assert!(
            !transformed
                .value
                .to_string()
                .contains("private outer description")
        );
        assert!(
            transformed.summary.facts.iter().any(|fact| {
                fact.reason_code == expected_reason
                    && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                    && fact.action == TransformAction::Drop
                    && fact.safe_summary.is_none()
            }),
            "{source:?}/{expected_reason:?}"
        );
    }

    for (source, request) in [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":"json"}],
                "response_format":{"type":"json_object"}}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":"json","text":{"format":{"type":"json_object"}}}),
        ),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect("JSON object mode must reach Gemini");
        let config = &transformed.value["generationConfig"];
        assert_eq!(config["responseMimeType"], "application/json");
        assert!(config.get("responseJsonSchema").is_none());
    }
}

#[test]
fn gemini_structured_target_rejects_unknown_outer_metadata_and_legacy_forms() {
    const PRIVATE_MARKER: &str = "gemini-structured-private-marker";
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":"json"}],
            "response_format":{"type":"json_schema","json_schema":{
                "name":"answer","schema":{"type":"object"},"strict":true,
                "future":PRIVATE_MARKER
            }}}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":"json","text":{"format":{
                "type":"json_schema","name":"answer","schema":{"type":"object"},
                "strict":true,"future":PRIVATE_MARKER
            }}}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":"json"}],
                "output_config":{"format":{"type":"json_schema","schema":{"type":"object"},
                    "future":PRIVATE_MARKER}}}),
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
        .expect_err("unknown structured envelope metadata must fail closed");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::StructuredOutput
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn missing_tool_call_ids_are_stable_and_structured_results_are_canonical_text() {
    let mut request = json!({
        "model": "claude-sonnet",
        "max_tokens": 64,
        "messages": [
            {"role": "assistant", "content": [{
                "type": "tool_use",
                "name": "weather",
                "input": {"city": "Paris"}
            }]},
            {"role": "user", "content": [{
                "type": "tool_result",
                "content": {"z": 1, "a": 2},
                "is_error": true
            }]}
        ]
    });
    let explicit_error = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("synthesized IDs must not hide unmapped explicit error state");
    assert_eq!(
        explicit_error.reason_code,
        TransformReasonCode::UnsupportedContent
    );
    assert!(
        explicit_error
            .summary
            .facts
            .iter()
            .any(|fact| fact.reason_code == TransformReasonCode::SyntheticCorrelationId)
    );
    request["messages"][1]["content"][0]["is_error"] = json!(false);
    let first = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("missing Anthropic IDs must be synthesized");
    let second = transform_request_data(
        &crate::test_transform_context(),
        request,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("repeated transform must succeed");

    let call_id = first.value["messages"][0]["tool_calls"][0]["id"]
        .as_str()
        .expect("synthesized call id");
    assert_eq!(first.value["messages"][1]["tool_call_id"], call_id);
    assert_eq!(first.value, second.value);
    assert_eq!(first.value["messages"][1]["content"], "{\"a\":2,\"z\":1}");
    assert!(first.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ToolResult
            && fact.outcome == TransformOutcomeKind::ControlledLossMajor
            && fact.reason_code == TransformReasonCode::DeterministicTextDowngrade
    }));
}
