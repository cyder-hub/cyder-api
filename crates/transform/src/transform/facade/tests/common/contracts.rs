use super::*;

#[test]
fn test_transform_request_data_no_op_returns_original_payload() {
    let openai_request = json!({
        "model": "gpt-4",
        "messages": [{"role": "user", "content": "Hello"}]
    });

    let transformed = transform_request_data(
        &crate::test_transform_context(),
        openai_request.clone(),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("same-wire request passthrough must succeed");

    assert_eq!(openai_request, transformed.value);
    assert_eq!(
        transformed.summary.facts[0].outcome,
        TransformOutcomeKind::Passthrough
    );
}

#[test]
fn three_cross_wire_requests_preserve_order_merge_roles_and_map_portable_gemini_controls() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"openai-source",
                "messages":[
                    {"role":"system","content":"system-one"},
                    {"role":"developer","content":"developer-two"},
                    {"role":"user","content":"user-one"},
                    {"role":"user","content":"user-two"},
                    {"role":"assistant","content":"assistant-three"},
                    {"role":"user","content":"user-four"}
                ],
                "temperature":0.7,
                "max_tokens":64,
                "top_p":0.8,
                "stop":["STOP"],
                "seed":7,
                "presence_penalty":0.25,
                "frequency_penalty":-0.5,
                "n":1,
                "logprobs":false
            }),
            json!({
                "candidateCount":1,
                "temperature":0.7,
                "maxOutputTokens":64,
                "topP":0.8,
                "seed":7,
                "presencePenalty":0.25,
                "frequencyPenalty":-0.5,
                "stopSequences":["STOP"]
            }),
            vec!["system-one", "developer-two"],
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"responses-source",
                "instructions":"system-one",
                "input":[
                    {"role":"developer","content":"developer-two"},
                    {"role":"user","content":"user-one"},
                    {"role":"user","content":"user-two"},
                    {"role":"assistant","content":"assistant-three"},
                    {"role":"user","content":"user-four"}
                ],
                "temperature":0.6,
                "max_output_tokens":63,
                "top_p":0.75
            }),
            json!({
                "candidateCount":1,
                "temperature":0.6,
                "maxOutputTokens":63,
                "topP":0.75
            }),
            vec!["system-one", "developer-two"],
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"anthropic-source",
                "system":"system-one",
                "messages":[
                    {"role":"user","content":"user-one"},
                    {"role":"user","content":"user-two"},
                    {"role":"assistant","content":"assistant-three"},
                    {"role":"user","content":"user-four"}
                ],
                "temperature":0.5,
                "max_tokens":62,
                "top_p":0.7,
                "top_k":31,
                "stop_sequences":["STOP"]
            }),
            json!({
                "candidateCount":1,
                "temperature":0.5,
                "maxOutputTokens":62,
                "topP":0.7,
                "topK":31,
                "stopSequences":["STOP"]
            }),
            vec!["system-one"],
        ),
    ];

    for (protocol, request, expected_config, expected_system) in cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect("portable Gemini request should transform");
        let target = transformed.value;
        let system_parts = target["systemInstruction"]["parts"]
            .as_array()
            .expect("systemInstruction parts");
        assert_eq!(
            system_parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>(),
            expected_system,
            "{protocol:?}"
        );
        assert_eq!(
            target["contents"],
            json!([
                {"role":"user","parts":[{"text":"user-one"},{"text":"user-two"}]},
                {"role":"model","parts":[{"text":"assistant-three"}]},
                {"role":"user","parts":[{"text":"user-four"}]}
            ]),
            "{protocol:?}"
        );
        assert_eq!(target["generationConfig"], expected_config, "{protocol:?}");
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::Role
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.reason_code == TransformReasonCode::ConsecutiveRoleMerged
        }));
        if protocol != DownstreamProtocol::Anthropic {
            assert!(transformed.summary.facts.iter().any(|fact| {
                fact.semantic_unit == TransformSemanticUnit::Role
                    && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                    && fact.reason_code == TransformReasonCode::SystemInstructionMerged
            }));
        }
    }
}

#[test]
fn malformed_cross_protocol_request_is_an_explicit_downstream_input_failure() {
    let failure = transform_request_data(
        &crate::test_transform_context(),
        json!({"model": "gpt-4", "messages": "not-an-array"}),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect_err("invalid downstream request shape must fail");

    assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
    assert_eq!(failure.phase, TransformPhase::RequestDecode);
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::InvalidProtocolShape
    );
}

#[test]
fn unknown_protocol_envelope_controls_are_rejected_before_cross_contract_decode() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            json!({
                "model": "gpt-4",
                "messages": [{
                    "role": "user",
                    "content": "hello",
                    "vendor_message_extension": {"enabled": true}
                }],
                "vendor_request_extension": {"opaque": [1, 2, 3]}
            }),
        ),
        (
            DownstreamProtocol::Responses,
            UpstreamProtocol::Openai,
            json!({
                "model": "gpt-4",
                "input": "hello",
                "vendor_request_extension": {"enabled": true}
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Openai,
            json!({
                "model": "claude",
                "messages": [{
                    "role": "user",
                    "content": "hello",
                    "vendor_message_extension": {"enabled": true}
                }],
                "max_tokens": 64,
                "vendor_request_extension": {"enabled": true}
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Openai,
            json!({
                "contents": [{
                    "role": "user",
                    "parts": [{
                        "text": "hello",
                        "vendor_part_extension": {"enabled": true}
                    }],
                    "vendor_content_extension": true
                }],
                "vendor_request_extension": {"enabled": true}
            }),
        ),
    ];

    for (source, target, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            target,
            false,
        )
        .expect_err("unmapped controls must not disappear during Serde decoding");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(failure.phase, TransformPhase::RequestDecode);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnknownSemanticUnit
        );
        let diagnostic = format!("{failure:?}");
        assert!(!diagnostic.contains("vendor_request_extension"));
        assert!(!diagnostic.contains("vendor_message_extension"));
    }
}

#[test]
fn unknown_tagged_request_blocks_are_explicitly_rejected() {
    const PRIVATE_MARKER: &str = "unknown-tag-private-marker";
    let cases = [
        (
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            json!({
                "model": "gpt-4",
                "messages": [{
                    "role": "user",
                    "content": [{"type": "future_blob", "data": PRIVATE_MARKER}]
                }]
            }),
        ),
        (
            DownstreamProtocol::Responses,
            UpstreamProtocol::Openai,
            json!({
                "model": "gpt-4",
                "input": [{
                    "type": "message",
                    "role": "user",
                    "content": [{"type": "future_blob", "data": PRIVATE_MARKER}]
                }]
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Openai,
            json!({
                "model": "claude",
                "messages": [{
                    "role": "user",
                    "content": [{"type": "future_blob", "data": PRIVATE_MARKER}]
                }],
                "max_tokens": 64
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Openai,
            json!({
                "contents": [{
                    "role": "user",
                    "parts": [{"futurePart": {"data": PRIVATE_MARKER}}]
                }]
            }),
        ),
    ];

    for (source, target, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            target,
            false,
        )
        .expect_err("unknown tagged content must fail closed");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnknownSemanticUnit
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn known_safe_field_loss_remains_sendable_with_controlled_loss_diagnostic() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude",
            "messages": [{
                "role": "user",
                "content": [{
                    "type": "text",
                    "text": "hello",
                    "cache_control": {"type": "ephemeral"}
                }]
            }],
            "max_tokens": 64
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("safe cache metadata loss should remain sendable");

    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.semantic_unit == TransformSemanticUnit::Metadata
    }));
}

#[test]
fn rejection_after_diagnostic_detail_cap_still_fails_closed() {
    let mut input = (0..40)
        .map(|index| {
            json!({
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": format!("message {index}")}]
            })
        })
        .collect::<Vec<_>>();
    input.push(json!({
        "type": "message",
        "role": "user",
        "content": [{"type": "input_file", "file_url": "https://files.example.com/report.pdf"}]
    }));

    let failure = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "input": input,
            "reasoning": {"effort": "medium", "summary": "auto"}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("unsupported file URL must reject even after diagnostic detail overflow");

    assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
    assert_eq!(failure.phase, TransformPhase::RequestEncode);
    assert_eq!(failure.semantic_unit, TransformSemanticUnit::FileUrl);
    assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    assert!(failure.summary.dropped_diagnostic_count > 0);
    assert_eq!(
        failure
            .summary
            .action_counts
            .get(&cyder_domain::request_evidence::TransformAction::Reject),
        Some(&1)
    );
}

#[test]
fn successful_response_without_usage_leaves_observation_to_the_wire_producer() {
    const PRIVATE_MARKER: &str = "missing-usage-private-payload-marker";
    let transformed = transform_result_with_usage(
        &crate::test_transform_context(),
        json!({
            "id": "chatcmpl-missing-usage",
            "object": "chat.completion",
            "created": 1677652288,
            "model": "gpt-4",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": PRIVATE_MARKER},
                "finish_reason": "stop"
            }]
        }),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Openai,
    )
    .expect("valid same-wire response without usage must remain successful");

    assert_eq!(transformed.value.projection_usage, None);
    assert!(
        transformed
            .summary
            .facts
            .iter()
            .all(|fact| fact.reason_code != TransformReasonCode::UpstreamUsageMissing)
    );
    assert!(!format!("{:?}", transformed.summary).contains(PRIVATE_MARKER));
}

#[test]
fn test_transform_result_on_deserialization_error_is_explicit_failure() {
    let malformed_openai_result = json!({
        "id": "chatcmpl-123",
        "choices": "this should be an array"
    });

    let failure = transform_result(
        &crate::test_transform_context(),
        malformed_openai_result.clone(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    )
    .expect_err("malformed cross-protocol response must fail");

    assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(failure.phase, TransformPhase::ResponseDecode);
    assert_eq!(failure.reason_code, TransformReasonCode::SourceDecodeFailed);
    assert_eq!(failure.summary.total_fact_count, 1);
    assert_ne!(
        failure.summary.facts[0]
            .safe_summary
            .as_ref()
            .unwrap()
            .sha256,
        malformed_openai_result.to_string()
    );
}

#[test]
fn portable_function_definitions_reject_invalid_names_parameters_descriptions_and_parallel_controls()
 {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[],"tools":[{"type":"function","function":{"name":"","parameters":{}}}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":1,"messages":[],"tools":[{"name":"lookup","description":7,"input_schema":{}}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[],"tools":[{"functionDeclarations":[{"name":"lookup","parameters":"object"}]}]}),
        ),
    ];
    for (protocol, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect_err("invalid portable function definition must reject");
        assert_eq!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput,
            "{protocol:?}"
        );
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::ToolDefinitions,
            "{protocol:?}"
        );
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape,
            "{protocol:?}"
        );
    }

    let invalid_same_wire = transform_request_data(&crate::test_transform_context(),
        json!({"model":"gpt-5","input":"hi","tools":[{"type":"function","name":"lookup","parameters":[]}]}),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("same-wire transform stays transparent until final target validation");
    let final_error = validate_final_generation_request(
        &invalid_same_wire.value,
        UpstreamProtocol::Responses,
        &ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        },
    )
    .expect_err("invalid same-wire function parameters must fail final validation");
    assert_eq!(final_error.path, "/tools");

    let invalid_parallel = transform_request_data(
        &crate::test_transform_context(),
        json!({"model":"gpt-5","messages":[],"parallel_tool_calls":"yes"}),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .expect_err("invalid parallel control must reject");
    assert_eq!(
        invalid_parallel.semantic_unit,
        TransformSemanticUnit::ToolDefinitions
    );
}

#[test]
fn explicit_then_idless_results_consume_the_remaining_call_in_multi_call_order() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            json!({
                "model":"gpt-5","messages":[
                    {"role":"assistant","content":null,"tool_calls":[
                        {"id":"call-a","type":"function","function":{"name":"a","arguments":"{}"}},
                        {"id":"call-b","type":"function","function":{"name":"b","arguments":"{}"}}
                    ]},
                    {"role":"tool","tool_call_id":"call-a","content":"first"},
                    {"role":"tool","content":"second"}
                ]
            }),
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"gpt-5","input":[
                    {"type":"function_call","id":"fc-a","call_id":"call-a","name":"a","arguments":"{}"},
                    {"type":"function_call","id":"fc-b","call_id":"call-b","name":"b","arguments":"{}"},
                    {"type":"function_call_output","id":"fco-a","call_id":"call-a","output":"first"},
                    {"type":"function_call_output","id":"fco-b","output":"second"}
                ]
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model":"claude","max_tokens":16,"messages":[
                    {"role":"assistant","content":[
                        {"type":"tool_use","id":"call-a","name":"a","input":{}},
                        {"type":"tool_use","id":"call-b","name":"b","input":{}}
                    ]},
                    {"role":"user","content":[
                        {"type":"tool_result","tool_use_id":"call-a","content":"first"},
                        {"type":"tool_result","content":"second"}
                    ]}
                ]
            }),
        ),
    ];

    for (protocol, request) in cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("mixed explicit/idless multi-call lifecycle must transform");
        assert_eq!(
            transformed.value["input"][2]["call_id"], "call-a",
            "{protocol:?}"
        );
        assert_eq!(
            transformed.value["input"][3]["call_id"], "call-b",
            "{protocol:?}"
        );
    }
}
