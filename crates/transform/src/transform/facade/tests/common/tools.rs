use super::*;

#[test]
fn gemini_tool_id_and_signature_boundaries_are_deterministic_and_payload_free() {
    const SIGNATURE: &str = "private-thought-signature-marker";
    let provider_id_response = json!({
        "responseId":"response-tool-real",
        "candidates":[{
            "index":0,
            "content":{"role":"model","parts":[{
                "functionCall":{"id":"provider-call-real","name":"weather","args":{"city":"Shanghai"}},
                "thoughtSignature":SIGNATURE
            }]},
            "finishReason":"STOP"
        }]
    });
    for (downstream, id_pointer) in [
        (
            DownstreamProtocol::Openai,
            "/choices/0/message/tool_calls/0/id",
        ),
        (DownstreamProtocol::Responses, "/output/0/call_id"),
        (DownstreamProtocol::Anthropic, "/content/0/id"),
    ] {
        let transformed = transform_result(
            &crate::test_transform_context(),
            provider_id_response.clone(),
            UpstreamProtocol::Gemini,
            downstream,
        )
        .expect("Gemini provider tool id should transform");
        assert_eq!(
            transformed.value.0.pointer(id_pointer),
            Some(&json!("provider-call-real")),
            "{downstream:?}"
        );
        assert!(!transformed.value.0.to_string().contains(SIGNATURE));
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::Metadata
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.reason_code == TransformReasonCode::ThoughtSignatureNotPortable
                && fact.safe_summary.is_none()
        }));
    }

    let legacy = json!({
        "responseId":"response-tool-legacy",
        "candidates":[{
            "index":0,
            "content":{"role":"model","parts":[{
                "functionCall":{"name":"weather","args":{}},
                "thoughtSignature":SIGNATURE
            }]},
            "finishReason":"STOP"
        }]
    });
    let first = transform_result(
        &crate::test_transform_context(),
        legacy.clone(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Openai,
    )
    .expect("legacy Gemini tool response should synthesize a stable id");
    let second = transform_result(
        &crate::test_transform_context(),
        legacy,
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Openai,
    )
    .expect("repeated legacy Gemini tool response should synthesize the same id");
    let first_id = first.value.0["choices"][0]["message"]["tool_calls"][0]["id"]
        .as_str()
        .expect("synthetic tool id");
    assert_eq!(
        Some(first_id),
        second.value.0["choices"][0]["message"]["tool_calls"][0]["id"].as_str()
    );
    assert!(first_id.starts_with("gemini-call-"));
    assert!(!first_id.contains(SIGNATURE));

    let missing_seed = transform_result(
        &crate::test_transform_context(),
        json!({
            "candidates":[{
                "index":0,
                "content":{"role":"model","parts":[{"functionCall":{"name":"weather","args":{}}}]},
                "finishReason":"STOP"
            }]
        }),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Openai,
    )
    .expect_err("legacy tool response without provider id or responseId must reject");
    assert_eq!(missing_seed.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(
        missing_seed.reason_code,
        TransformReasonCode::ToolCorrelationSeedRequired
    );
}

#[test]
fn cross_wire_tool_history_requires_a_gemini_thought_signature() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"source",
                "messages":[
                    {"role":"assistant","tool_calls":[{
                        "id":"call-weather","type":"function",
                        "function":{"name":"weather","arguments":"{}"}
                    }]},
                    {"role":"tool","tool_call_id":"call-weather","content":"ok"}
                ]
            }),
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"source",
                "input":[
                    {"type":"function_call","id":"fc-weather","call_id":"call-weather","name":"weather","arguments":"{}"},
                    {"type":"function_call_output","id":"fco-weather","call_id":"call-weather","output":"ok"}
                ]
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"source","max_tokens":64,
                "messages":[
                    {"role":"assistant","content":[{"type":"tool_use","id":"call-weather","name":"weather","input":{}}]},
                    {"role":"user","content":[{"type":"tool_result","tool_use_id":"call-weather","content":"ok"}]}
                ]
            }),
        ),
    ];
    for (protocol, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("cross-wire Gemini tool history without signature must reject");
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::ThoughtSignatureRequired
        );
        assert!(failure.summary.control_fact().is_some());
    }

    const SIGNATURE: &str = "private-history-signature";
    let source = json!({
        "contents":[
            {"role":"model","parts":[{
                "functionCall":{"id":"provider-call","name":"weather","args":{}},
                "thoughtSignature":SIGNATURE
            }]},
            {"role":"user","parts":[{
                "functionResponse":{"id":"provider-call","name":"weather","response":{"ok":true}}
            }]}
        ]
    });
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        source.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("signed Gemini history can map away from Gemini with explicit loss");
    assert!(!transformed.value.to_string().contains(SIGNATURE));
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.reason_code == TransformReasonCode::ThoughtSignatureNotPortable
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.safe_summary.is_none()
    }));

    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        source.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("native Gemini tool history must remain raw");
    assert_eq!(same_wire.value, source);
}

#[test]
fn optional_nonportable_tools_drop_but_forced_selection_rejects() {
    let optional = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "input": "search",
            "tools": [{"type": "web_search_preview"}],
            "tool_choice": "auto"
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("optional built-in tool may be removed");
    assert!(optional.value.get("tools").is_none());
    assert!(optional.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ToolDefinitions
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
    }));

    let optional_to_responses = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","messages":[{"role":"user","content":"lookup"}],
            "tools":[
                {"type":"custom","name":"private_tool"},
                {"type":"function","function":{"name":"lookup","parameters":{"type":"object"}}}
            ],
            "tool_choice":"auto"
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("optional nonportable OpenAI tool may be removed before Responses");
    assert_eq!(
        optional_to_responses.value["tools"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(optional_to_responses.value["tools"][0]["name"], "lookup");
    assert!(optional_to_responses.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ToolDefinitions
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.safe_summary.is_none()
    }));

    let forced = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "input": "search",
            "tools": [{"type": "web_search_preview"}],
            "tool_choice": "required"
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("forced built-in tool must reject");
    assert_eq!(forced.origin, TransformFailureOrigin::DownstreamInput);
    assert_eq!(forced.semantic_unit, TransformSemanticUnit::ToolDefinitions);
    assert_eq!(
        forced.reason_code,
        TransformReasonCode::UnsupportedToolDefinitions
    );

    let optional_to_anthropic = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":"search",
            "tools":[
                {"type":"web_search_preview"},
                {"type":"function","name":"lookup","parameters":{"type":"object"}}
            ],
            "tool_choice":"auto"
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("optional built-in tool may be removed before Anthropic");
    assert_eq!(
        optional_to_anthropic.value["tools"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(optional_to_anthropic.value["tools"][0]["name"], "lookup");
    assert!(optional_to_anthropic.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ToolDefinitions
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.safe_summary.is_none()
    }));

    let forced_to_anthropic = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":"search",
            "tools":[{"type":"web_search_preview"}],
            "tool_choice":"required"
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect_err("forced built-in tool must reject before Anthropic");
    assert_eq!(
        forced_to_anthropic.reason_code,
        TransformReasonCode::UnsupportedToolDefinitions
    );

    let same_wire_server_tool = json!({
        "model":"claude-sonnet","max_tokens":64,
        "messages":[{"role":"user","content":"search"}],
        "tools":[{"type":"web_search_20250305","name":"web_search","max_uses":2}],
        "tool_choice":{"type":"tool","name":"web_search"}
    });
    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        same_wire_server_tool.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("same-wire server tool must pass through");
    assert_eq!(same_wire.value, same_wire_server_tool);
    validate_final_generation_request_for_downstream(
        &same_wire.value,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("same-wire server tool must pass final validation");
}

#[test]
fn every_idless_tool_protocol_synthesizes_stable_call_result_correlation() {
    let cases = [
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5",
                "input":[
                    {"type":"function_call","name":"lookup","arguments":"{}"},
                    {"type":"function_call_output","output":"ok"}
                ]
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude-sonnet","max_tokens":64,
                "messages":[
                    {"role":"assistant","content":[{"type":"tool_use","name":"lookup","input":{}}]},
                    {"role":"user","content":[{"type":"tool_result","content":"ok"}]}
                ]
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[
                    {"role":"model","parts":[{"functionCall":{"name":"lookup","args":{}}}]},
                    {"role":"user","parts":[{"functionResponse":{"name":"lookup","response":{"result":"ok"}}}]}
                ]
            }),
        ),
    ];
    for (protocol, request) in cases {
        let first = transform_request_data(
            &crate::test_transform_context(),
            request.clone(),
            protocol,
            UpstreamProtocol::Openai,
            false,
        )
        .expect("idless tool lifecycle must transform")
        .value;
        let second = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Openai,
            false,
        )
        .expect("repeated idless tool lifecycle must transform")
        .value;
        let first_call_id = first["messages"][0]["tool_calls"][0]["id"]
            .as_str()
            .expect("synthetic tool call ID");
        assert_eq!(first["messages"][1]["tool_call_id"], first_call_id);
        assert_eq!(
            second["messages"][0]["tool_calls"][0]["id"], first_call_id,
            "{protocol:?}"
        );
    }

    let openai = json!({
        "model":"gpt-5",
        "messages":[
            {"role":"assistant","content":null,"tool_calls":[{
                "type":"function","function":{"name":"lookup","arguments":"{}"}
            }]},
            {"role":"tool","content":"ok"}
        ]
    });
    let converted = transform_request_data(
        &crate::test_transform_context(),
        openai,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("idless OpenAI lifecycle must transform")
    .value;
    assert_eq!(
        converted["input"][0]["call_id"],
        converted["input"][1]["call_id"]
    );
    assert!(
        converted["input"][0]["call_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("call-openai-"))
    );
}
