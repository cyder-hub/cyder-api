use super::*;
use serde_json::json;

const TARGETS: [UpstreamProtocol; 4] = [
    UpstreamProtocol::Openai,
    UpstreamProtocol::Responses,
    UpstreamProtocol::Anthropic,
    UpstreamProtocol::Gemini,
];

#[test]
fn openai_participant_names_without_cross_contract_mapping_are_not_silently_erased() {
    for role in ["user", "assistant", "system", "developer"] {
        reject_cross_and_preserve_same(
            DownstreamProtocol::Openai,
            json!({"model":"public-model","messages":[{"role":role,"name":"PRIVATE_CONTROL_MARKER","content":"hello"}]}),
            TransformReasonCode::UnsupportedContent,
        );
    }
}

#[test]
fn responses_item_identity_and_lifecycle_are_bounded_named_losses_only_cross_contract() {
    let payload = json!({"model":"public-model","input":[{
        "type":"message","id":"PRIVATE_CONTROL_MARKER","status":"completed",
        "role":"user","content":[{"type":"input_text","text":"hello"}]
    }],"store":false});
    for target in TARGETS {
        let result = transform_request_data(
            &crate::test_transform_context(),
            payload.clone(),
            DownstreamProtocol::Responses,
            target,
            false,
        )
        .unwrap_or_else(|failure| panic!("Responses->{target:?}: {failure:?}"));
        if target == UpstreamProtocol::Responses {
            assert_eq!(result.value, payload);
            assert_eq!(
                result
                    .summary
                    .outcome_counts
                    .get(&TransformOutcomeKind::ControlledLossMinor)
                    .copied()
                    .unwrap_or(0),
                0
            );
        } else {
            assert_eq!(
                result
                    .summary
                    .outcome_counts
                    .get(&TransformOutcomeKind::ControlledLossMinor)
                    .copied()
                    .unwrap_or(0),
                1
            );
            assert!(result.summary.facts.iter().any(|fact| fact.semantic_unit
                == TransformSemanticUnit::Metadata
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.action == TransformAction::Drop
                && fact.reason_code == TransformReasonCode::UnsupportedContent));
            assert!(!result.summary.facts.iter().any(|fact| fact.semantic_unit
                == TransformSemanticUnit::Lifecycle
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor));
            assert!(!format!("{:?}", result.summary).contains("PRIVATE_CONTROL_MARKER"));
        }
    }
}

#[test]
fn anthropic_nested_tool_content_controls_are_not_business_json() {
    for part in [
        json!({"type":"text","text":"hi","PRIVATE_CONTROL_MARKER":true}),
        json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ==","PRIVATE_CONTROL_MARKER":true}}),
        json!({"type":"document","title":"fixture.pdf","source":{"type":"base64","media_type":"application/pdf","data":"ZmFrZQ=="},"PRIVATE_CONTROL_MARKER":true}),
        json!({"type":"future_tool_content","PRIVATE_CONTROL_MARKER":true}),
    ] {
        let mut payload = business_call(
            DownstreamProtocol::Anthropic,
            &json!({}),
            &json!({"type":"object"}),
        );
        payload["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call-opaque","content":[part]}]}));
        reject_cross_and_preserve_same(
            DownstreamProtocol::Anthropic,
            payload,
            TransformReasonCode::UnknownSemanticUnit,
        );
    }
}

#[test]
fn malformed_known_anthropic_tool_content_is_rejected_even_on_native_wire() {
    for part in [
        json!(42),
        json!({"type":"text","text":42}),
        json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"not base64"}}),
    ] {
        let mut payload = business_call(
            DownstreamProtocol::Anthropic,
            &json!({}),
            &json!({"type":"object"}),
        );
        payload["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call-opaque","content":[part]}]}));
        for target in TARGETS {
            let failure = transform_request_data(
                &crate::test_transform_context(),
                payload.clone(),
                DownstreamProtocol::Anthropic,
                target,
                false,
            )
            .expect_err("known nested tool content shapes must not be ignored");
            assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::InvalidProtocolShape
            );
        }
    }
}

#[test]
fn tool_result_media_maps_between_anthropic_and_responses_as_real_content() {
    let parts = json!([
        {"type":"text","text":"typed result"},
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}},
        {"type":"document","title":"fixture.pdf","source":{"type":"base64","media_type":"application/pdf","data":"ZmFrZQ=="}}
    ]);
    let mut payload = business_call(
        DownstreamProtocol::Anthropic,
        &json!({}),
        &json!({"type":"object"}),
    );
    payload["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call-opaque","content":parts}]}));
    let responses = transform_request_data(
        &crate::test_transform_context(),
        payload.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Responses,
        false,
    )
    .unwrap()
    .value;
    let output = &responses["input"][1]["output"];
    assert!(output.is_array());
    assert_eq!(output[0]["text"], "typed result");
    assert_eq!(output[1]["image_url"], "data:image/png;base64,ZmFrZQ==");
    assert_eq!(
        output[2]["file_url"],
        "data:application/pdf;base64,ZmFrZQ=="
    );
    assert_eq!(output[2]["filename"], "fixture.pdf");
    let anthropic = transform_request_data(
        &crate::test_transform_context(),
        responses.clone(),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        false,
    )
    .unwrap()
    .value;
    assert_eq!(anthropic["messages"][1]["content"][0]["content"], parts);
    for hint in [
        json!({"type":"ephemeral"}),
        json!({"type":"ephemeral","ttl":"5m"}),
        json!({"type":"ephemeral","ttl":"1h"}),
    ] {
        let mut cached = payload.clone();
        cached["messages"][1]["content"][0]["content"][0]["cache_control"] = hint;
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            cached,
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Responses,
            false,
        )
        .unwrap();
        assert_eq!(transformed.value["input"][1]["output"], *output);
        assert!(
            transformed
                .summary
                .facts
                .iter()
                .any(|fact| fact.semantic_unit == TransformSemanticUnit::Metadata
                    && fact.action == TransformAction::Drop
                    && fact.outcome == TransformOutcomeKind::ControlledLossMinor)
        );
    }
    for part in [
        json!({"type":"file","filename":"missing-content.pdf"}),
        json!({"type":"image","image_url":"https://example.com/a.png","file_url":"https://example.com/b.png"}),
    ] {
        let mut incomplete = responses.clone();
        incomplete["input"][1]["output"] = json!([part]);
        let failure = transform_request_data(
            &crate::test_transform_context(),
            incomplete,
            DownstreamProtocol::Responses,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect_err("required media references and explicit carrier conflicts cannot be guessed");
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    }
    for (source, body) in [
        (DownstreamProtocol::Anthropic, payload),
        (DownstreamProtocol::Responses, responses),
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            body,
            source,
            UpstreamProtocol::Openai,
            false,
        )
        .expect_err("chat tool text cannot carry actual image/file result semantics");
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    }
}

fn base(protocol: DownstreamProtocol) -> Value {
    match protocol {
        DownstreamProtocol::Openai => {
            json!({"model":"model","messages":[{"role":"user","content":"hi"}]})
        }
        DownstreamProtocol::Responses => {
            json!({"model":"model","input":[{"role":"user","content":"hi"}],"store":false})
        }
        DownstreamProtocol::Anthropic => {
            json!({"model":"model","messages":[{"role":"user","content":"hi"}],"max_tokens":32})
        }
        DownstreamProtocol::Gemini => json!({"contents":[{"role":"user","parts":[{"text":"hi"}]}]}),
    }
}

fn reject_cross_and_preserve_same(
    source: DownstreamProtocol,
    payload: Value,
    expected: TransformReasonCode,
) {
    for target in TARGETS {
        let result = transform_request_data(
            &crate::test_transform_context(),
            payload.clone(),
            source,
            target,
            false,
        );
        if crate::protocols_share_wire_format(source, target) {
            assert_eq!(
                result.unwrap().value,
                payload,
                "{source:?} same-contract extensions must remain raw"
            );
        } else {
            let failure =
                result.expect_err("unknown protocol controls must not survive only as silent loss");
            assert_eq!(
                failure.origin,
                TransformFailureOrigin::DownstreamInput,
                "{source:?}->{target:?}"
            );
            assert_eq!(failure.phase, TransformPhase::RequestDecode);
            assert_eq!(failure.reason_code, expected, "{source:?}->{target:?}");
            assert!(!format!("{failure:?}").contains("PRIVATE_CONTROL_MARKER"));
        }
    }
}

#[test]
fn nested_message_extensions_are_refused_in_all_twelve_cross_contract_cells() {
    for (source, pointer) in [
        (DownstreamProtocol::Openai, "/messages/0"),
        (DownstreamProtocol::Responses, "/input/0"),
        (DownstreamProtocol::Anthropic, "/messages/0"),
        (DownstreamProtocol::Gemini, "/contents/0/parts/0"),
    ] {
        let mut payload = base(source);
        payload
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("PRIVATE_CONTROL_MARKER".into(), json!({"opaque":true}));
        reject_cross_and_preserve_same(source, payload, TransformReasonCode::UnknownSemanticUnit);
    }
}

fn function_payload(source: DownstreamProtocol) -> Value {
    let mut payload = base(source);
    payload["tools"] = match source {
        DownstreamProtocol::Openai => {
            json!([{"type":"function","function":{"name":"lookup","parameters":{"type":"object"}}}])
        }
        DownstreamProtocol::Responses => {
            json!([{"type":"function","name":"lookup","parameters":{"type":"object"}}])
        }
        DownstreamProtocol::Anthropic => {
            json!([{"name":"lookup","input_schema":{"type":"object"}}])
        }
        DownstreamProtocol::Gemini => {
            json!([{"functionDeclarations":[{"name":"lookup","parameters":{"type":"object"}}]}])
        }
    };
    payload
}

#[test]
fn function_definition_extensions_are_refused_before_tool_normalization() {
    for (source, pointer) in [
        (DownstreamProtocol::Openai, "/tools/0/function"),
        (DownstreamProtocol::Openai, "/tools/0"),
        (DownstreamProtocol::Responses, "/tools/0"),
        (DownstreamProtocol::Anthropic, "/tools/0"),
        (
            DownstreamProtocol::Gemini,
            "/tools/0/functionDeclarations/0",
        ),
        (DownstreamProtocol::Gemini, "/tools/0"),
    ] {
        let mut payload = function_payload(source);
        payload
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("PRIVATE_CONTROL_MARKER".into(), json!(true));
        reject_cross_and_preserve_same(source, payload, TransformReasonCode::UnknownSemanticUnit);
    }
}

#[test]
fn media_and_generation_extensions_are_refused_only_at_protocol_positions() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            "content",
            json!([{"type":"image_url","image_url":{"url":"data:image/png;base64,AA==","PRIVATE_CONTROL_MARKER":true}}]),
        ),
        (
            DownstreamProtocol::Openai,
            "content",
            json!([{"type":"input_audio","input_audio":{"data":"AA==","format":"wav","PRIVATE_CONTROL_MARKER":true}}]),
        ),
        (
            DownstreamProtocol::Openai,
            "content",
            json!([{"type":"file","file":{"file_data":"AA==","filename":"fixture.pdf","PRIVATE_CONTROL_MARKER":true}}]),
        ),
        (
            DownstreamProtocol::Anthropic,
            "content",
            json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA==","PRIVATE_CONTROL_MARKER":true}}]),
        ),
        (
            DownstreamProtocol::Responses,
            "content",
            json!([{"type":"input_image","image_url":"data:image/png;base64,AA==","PRIVATE_CONTROL_MARKER":true}]),
        ),
        (
            DownstreamProtocol::Gemini,
            "parts",
            json!([{"inlineData":{"mimeType":"image/png","data":"AA==","PRIVATE_CONTROL_MARKER":true}}]),
        ),
    ];
    for (source, key, value) in cases {
        let mut payload = base(source);
        let pointer = match source {
            DownstreamProtocol::Openai | DownstreamProtocol::Anthropic => "/messages/0",
            DownstreamProtocol::Responses => "/input/0",
            DownstreamProtocol::Gemini => "/contents/0",
        };
        payload.pointer_mut(pointer).unwrap()[key] = value;
        reject_cross_and_preserve_same(source, payload, TransformReasonCode::UnknownSemanticUnit);
    }
    let mut payload = base(DownstreamProtocol::Gemini);
    payload["generationConfig"] = json!({"temperature":0.5,"PRIVATE_CONTROL_MARKER":true});
    reject_cross_and_preserve_same(
        DownstreamProtocol::Gemini,
        payload,
        TransformReasonCode::UnknownSemanticUnit,
    );
}

#[test]
fn unmapped_responses_verbosity_is_preserved_same_contract_and_refused_cross_contract() {
    for format in [
        json!({"type":"text"}),
        json!({"type":"json_schema","name":"answer","schema":{"type":"object"},"strict":false}),
    ] {
        let mut payload = base(DownstreamProtocol::Responses);
        payload["text"] = json!({"format":format,"verbosity":"low"});
        reject_cross_and_preserve_same(
            DownstreamProtocol::Responses,
            payload,
            TransformReasonCode::UnsupportedContent,
        );
    }
}

fn business_call(source: DownstreamProtocol, arguments: &Value, schema: &Value) -> Value {
    let mut payload = function_payload(source);
    match source {
        DownstreamProtocol::Openai => {
            payload["tools"][0]["function"]["parameters"] = schema.clone();
            payload["messages"] = json!([{"role":"assistant","tool_calls":[{"id":"call-opaque","type":"function","function":{"name":"lookup","arguments":arguments.to_string()}}]}]);
        }
        DownstreamProtocol::Responses => {
            payload["tools"][0]["parameters"] = schema.clone();
            payload["input"] = json!([{"type":"function_call","call_id":"call-opaque","name":"lookup","arguments":arguments.to_string()}]);
        }
        DownstreamProtocol::Anthropic => {
            payload["tools"][0]["input_schema"] = schema.clone();
            payload["messages"] = json!([{"role":"assistant","content":[{"type":"tool_use","id":"call-opaque","name":"lookup","input":arguments}]}]);
        }
        DownstreamProtocol::Gemini => {
            payload["tools"][0]["functionDeclarations"][0]["parameters"] = schema.clone();
            payload["contents"] = json!([{"role":"model","parts":[{"functionCall":{"id":"call-opaque","name":"lookup","args":arguments}}]}]);
        }
    }
    payload
}

fn target_arguments(target: UpstreamProtocol, payload: &Value) -> Value {
    match target {
        UpstreamProtocol::Openai => serde_json::from_str(
            payload["messages"][0]["tool_calls"][0]["function"]["arguments"]
                .as_str()
                .unwrap(),
        )
        .unwrap(),
        UpstreamProtocol::Responses => {
            serde_json::from_str(payload["input"][0]["arguments"].as_str().unwrap()).unwrap()
        }
        UpstreamProtocol::Anthropic => payload["messages"][0]["content"][0]["input"].clone(),
        UpstreamProtocol::Gemini => {
            payload["contents"][0]["parts"][0]["functionCall"]["args"].clone()
        }
    }
}

fn target_schema(target: UpstreamProtocol, payload: &Value) -> &Value {
    match target {
        UpstreamProtocol::Openai => &payload["tools"][0]["function"]["parameters"],
        UpstreamProtocol::Responses => &payload["tools"][0]["parameters"],
        UpstreamProtocol::Anthropic => &payload["tools"][0]["input_schema"],
        UpstreamProtocol::Gemini => &payload["tools"][0]["functionDeclarations"][0]["parameters"],
    }
}

#[test]
fn business_arguments_and_schema_keywords_survive_all_sixteen_codec_cells() {
    let arguments = json!({"PRIVATE_CONTROL_MARKER":{"generationConfig":{"temperature":900}},
        "google":{"thinking_config":{"reasoning_effort":"opaque"}},
        "stream_options":{"include_usage":"business"},"logit_bias":[1,2,3],
        "call_id":42,"id":null,"tool_use_id":{"opaque":true}});
    let schema = json!({"type":"object","properties":{
        "PRIVATE_CONTROL_MARKER":{"type":"object"},"generationConfig":{"const":900},
        "google":{"properties":{"thinking_config":{"const":true}}},"logit_bias":{"type":"array"}},
        "vendor_schema_keyword":{"nested":{"temperature":900}}});
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        for target in TARGETS {
            let transformed = transform_request_data(
                &crate::test_transform_context(),
                business_call(source, &arguments, &schema),
                source,
                target,
                false,
            )
            .unwrap_or_else(|failure| panic!("{source:?}->{target:?}: {failure:?}"));
            assert_eq!(
                target_arguments(target, &transformed.value),
                arguments,
                "{source:?}->{target:?}"
            );
            assert_eq!(
                target_schema(target, &transformed.value),
                &schema,
                "{source:?}->{target:?}"
            );
        }
    }
}

#[test]
fn malformed_explicit_correlation_ids_are_refused_before_normalization_in_all_cells() {
    let arguments = json!({"opaque":true});
    let schema = json!({"type":"object"});
    for (source, pointer) in [
        (DownstreamProtocol::Openai, "/messages/0/tool_calls/0/id"),
        (DownstreamProtocol::Responses, "/input/0/call_id"),
        (DownstreamProtocol::Anthropic, "/messages/0/content/0/id"),
        (
            DownstreamProtocol::Gemini,
            "/contents/0/parts/0/functionCall/id",
        ),
    ] {
        for invalid in [
            json!(42),
            json!({"PRIVATE_CONTROL_MARKER":true}),
            json!(""),
            json!(" "),
        ] {
            let mut payload = business_call(source, &arguments, &schema);
            *payload.pointer_mut(pointer).unwrap() = invalid;
            for target in TARGETS {
                let failure = transform_request_data(
                    &crate::test_transform_context(),
                    payload.clone(),
                    source,
                    target,
                    false,
                )
                .expect_err("explicit malformed IDs must not be replaced by invented IDs");
                assert_eq!(
                    failure.reason_code,
                    TransformReasonCode::InvalidProtocolShape
                );
                assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolCall);
                assert!(!format!("{failure:?}").contains("PRIVATE_CONTROL_MARKER"));
            }
        }
    }
}

#[test]
fn conflicting_token_aliases_and_scalar_tool_calls_are_never_normalized_away() {
    let mut aliases = base(DownstreamProtocol::Openai);
    aliases["max_tokens"] = json!(8);
    aliases["max_completion_tokens"] = json!(16);
    let mut calls = base(DownstreamProtocol::Openai);
    calls["messages"] = json!([{"role":"assistant","tool_calls":[42]}]);
    for payload in [aliases, calls] {
        for target in TARGETS {
            let failure = transform_request_data(
                &crate::test_transform_context(),
                payload.clone(),
                DownstreamProtocol::Openai,
                target,
                false,
            )
            .expect_err("invalid explicit controls must fail closed without a normalization panic");
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::InvalidProtocolShape
            );
        }
    }
}

#[test]
fn invalid_explicit_source_ranges_are_not_hidden_by_cross_contract_mapping() {
    for (source, key, value) in [
        (DownstreamProtocol::Openai, "temperature", json!(3)),
        (DownstreamProtocol::Responses, "top_p", json!(2)),
        (DownstreamProtocol::Anthropic, "temperature", json!(1.5)),
        (DownstreamProtocol::Anthropic, "top_k", json!(1.5)),
        (
            DownstreamProtocol::Gemini,
            "generationConfig",
            json!({"temperature":3}),
        ),
        (DownstreamProtocol::Openai, "max_tokens", json!(0)),
    ] {
        let mut payload = base(source);
        payload[key] = value;
        for target in TARGETS {
            let failure = transform_request_data(
                &crate::test_transform_context(),
                payload.clone(),
                source,
                target,
                false,
            )
            .expect_err("source control ranges must be checked before mapping or dropping fields");
            assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
            assert_eq!(failure.phase, TransformPhase::RequestDecode);
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::InvalidProtocolShape
            );
        }
    }
}

#[test]
fn malformed_explicit_result_ids_are_not_repaired_using_pending_calls() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        for invalid in [
            json!(42),
            json!({"PRIVATE_CONTROL_MARKER":true}),
            json!(""),
            json!(" "),
            Value::Null,
        ] {
            if source == DownstreamProtocol::Gemini && invalid.is_null() {
                continue; // Established optional nullable Gemini ID contract.
            }
            let mut payload = business_call(source, &json!({}), &json!({"type":"object"}));
            match source {
                DownstreamProtocol::Openai => payload["messages"].as_array_mut().unwrap().push(json!({"role":"tool","tool_call_id":invalid,"content":"{}"})),
                DownstreamProtocol::Responses => payload["input"].as_array_mut().unwrap().push(json!({"type":"function_call_output","call_id":invalid,"output":"{}"})),
                DownstreamProtocol::Anthropic => payload["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":invalid,"content":"{}"}]})),
                DownstreamProtocol::Gemini => payload["contents"].as_array_mut().unwrap().push(json!({"role":"user","parts":[{"functionResponse":{"id":invalid,"name":"lookup","response":{}}}]})),
            }
            for target in TARGETS {
                let failure = transform_request_data(&crate::test_transform_context(), payload.clone(), source, target, false)
                    .expect_err("an explicit invalid result reference must not be replaced by the preceding call");
                assert_eq!(
                    failure.reason_code,
                    TransformReasonCode::InvalidProtocolShape
                );
                assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolResult);
                assert!(!format!("{failure:?}").contains("PRIVATE_CONTROL_MARKER"));
            }
        }
    }
}

#[test]
fn anthropic_unmapped_document_controls_are_not_discarded_as_file_metadata() {
    for (key, value) in [
        ("context", json!("PRIVATE_CONTROL_MARKER")),
        ("citations", json!({"enabled":true})),
        ("citations", json!({"enabled":false})),
    ] {
        let mut payload = base(DownstreamProtocol::Anthropic);
        payload["messages"][0]["content"] = json!([{"type":"document","title":"fixture.pdf","source":{"type":"base64","media_type":"application/pdf","data":"ZmFrZQ=="}}]);
        payload["messages"][0]["content"][0][key] = value;
        reject_cross_and_preserve_same(
            DownstreamProtocol::Anthropic,
            payload,
            TransformReasonCode::UnsupportedContent,
        );
    }
}

#[test]
fn anthropic_optional_cache_loss_is_limited_to_registered_hint_controls() {
    for pointer in ["/messages/0/content/0", "/system/0"] {
        let mut payload = base(DownstreamProtocol::Anthropic);
        payload["messages"][0]["content"] = json!([{"type":"text","text":"hi"}]);
        payload["system"] = json!([{"type":"text","text":"system"}]);
        payload.pointer_mut(pointer).unwrap()["cache_control"] =
            json!({"type":"ephemeral","PRIVATE_CONTROL_MARKER":true});
        reject_cross_and_preserve_same(
            DownstreamProtocol::Anthropic,
            payload.clone(),
            TransformReasonCode::UnknownSemanticUnit,
        );
        for hint in [
            json!({"type":"ephemeral"}),
            json!({"type":"ephemeral","ttl":"5m"}),
            json!({"type":"ephemeral","ttl":"1h"}),
        ] {
            payload.pointer_mut(pointer).unwrap()["cache_control"] = hint;
            for target in TARGETS {
                let positive = transform_request_data(
                    &crate::test_transform_context(),
                    payload.clone(),
                    DownstreamProtocol::Anthropic,
                    target,
                    false,
                )
                .unwrap();
                if target == UpstreamProtocol::Anthropic {
                    assert_eq!(positive.value, payload);
                } else {
                    assert!(positive.summary.facts.iter().any(|fact| fact.outcome
                        == TransformOutcomeKind::ControlledLossMinor
                        && fact.semantic_unit == TransformSemanticUnit::Metadata
                        && fact.action == TransformAction::Drop));
                }
            }
        }
    }
}

#[test]
fn unknown_hosted_tools_and_options_are_not_blanket_optional_omissions() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut payload = base(source);
        payload["tools"] = json!([{"type":"PRIVATE_CONTROL_MARKER","name":"lookup"}]);
        reject_cross_and_preserve_same(source, payload, TransformReasonCode::UnknownSemanticUnit);
    }
    for (source, tool) in [
        (
            DownstreamProtocol::Responses,
            json!({"type":"web_search_preview","PRIVATE_CONTROL_MARKER":true}),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"type":"custom","name":"lookup","PRIVATE_CONTROL_MARKER":true}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"type":"web_search_20250305","name":"web_search","max_uses":2,"PRIVATE_CONTROL_MARKER":true}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"googleSearch":{"PRIVATE_CONTROL_MARKER":true}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"codeExecution":{"PRIVATE_CONTROL_MARKER":true}}),
        ),
    ] {
        let mut payload = base(source);
        payload["tools"] = json!([tool]);
        reject_cross_and_preserve_same(source, payload, TransformReasonCode::UnknownSemanticUnit);
    }
}

#[test]
fn registered_optional_hosted_tools_keep_bounded_loss_and_forced_selection_refuses() {
    for (source, tool, forced) in [
        (
            DownstreamProtocol::Responses,
            json!({"type":"web_search_preview"}),
            json!("required"),
        ),
        (
            DownstreamProtocol::Openai,
            json!({"type":"custom","name":"lookup"}),
            json!("required"),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"type":"web_search_20250305","name":"web_search","max_uses":2}),
            json!({"type":"any"}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"googleSearch":{}}),
            json!({"functionCallingConfig":{"mode":"ANY"}}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"codeExecution":{}}),
            json!({"functionCallingConfig":{"mode":"ANY"}}),
        ),
    ] {
        let mut payload = base(source);
        payload["tools"] = json!([tool]);
        let choice_key = if source == DownstreamProtocol::Gemini {
            "toolConfig"
        } else {
            "tool_choice"
        };
        for target in TARGETS {
            if crate::protocols_share_wire_format(source, target) {
                continue;
            }
            let transformed = transform_request_data(
                &crate::test_transform_context(),
                payload.clone(),
                source,
                target,
                false,
            )
            .unwrap_or_else(|failure| panic!("{source:?}->{target:?}: {failure:?}"));
            assert!(
                transformed
                    .summary
                    .facts
                    .iter()
                    .any(
                        |fact| fact.semantic_unit == TransformSemanticUnit::ToolDefinitions
                            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                            && fact.action == TransformAction::Drop
                    )
            );
            let mut required = payload.clone();
            required[choice_key] = forced.clone();
            let failure = transform_request_data(
                &crate::test_transform_context(),
                required,
                source,
                target,
                false,
            )
            .expect_err("forcing an omitted hosted tool must reject");
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnsupportedToolDefinitions
            );
        }
    }
}

#[test]
fn responses_request_annotations_logprobs_and_encrypted_reasoning_never_disappear() {
    for (key, metadata) in [
        (
            "annotations",
            json!([{"type":"url_citation","url":"https://example.com","start_index":0,"end_index":1,"title":"PRIVATE_CONTROL_MARKER"}]),
        ),
        (
            "logprobs",
            json!([{"token":"PRIVATE_CONTROL_MARKER","logprob":-1.0,"bytes":[1],"top_logprobs":[]}]),
        ),
    ] {
        let mut payload = base(DownstreamProtocol::Responses);
        payload["input"] = json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hi","annotations":[]}]}]);
        payload["input"][0]["content"][0][key] = metadata;
        reject_cross_and_preserve_same(
            DownstreamProtocol::Responses,
            payload,
            TransformReasonCode::UnsupportedContent,
        );
    }
    let mut payload = base(DownstreamProtocol::Responses);
    payload["input"] = json!([{"type":"reasoning","id":"rs-1","summary":[],"encrypted_content":"PRIVATE_CONTROL_MARKER"}]);
    reject_cross_and_preserve_same(
        DownstreamProtocol::Responses,
        payload,
        TransformReasonCode::UnsupportedReasoning,
    );
}

#[test]
fn responses_typed_tool_result_extensions_are_refused_before_deserialization() {
    for part in [
        json!({"type":"future_tool_content","PRIVATE_CONTROL_MARKER":true}),
        json!({"type":"output_text","text":"hi","PRIVATE_CONTROL_MARKER":true}),
        json!({"type":"file","filename":"fixture.pdf","file_url":"https://example.com/fixture.pdf","PRIVATE_CONTROL_MARKER":true}),
        json!({"type":"image","image_url":"https://example.com/fixture.png","PRIVATE_CONTROL_MARKER":true}),
    ] {
        let mut payload = base(DownstreamProtocol::Responses);
        payload["input"] = json!([{"type":"function_call","id":"fc-1","call_id":"call-1","name":"lookup","arguments":"{}"},{"type":"function_call_output","id":"fco-1","call_id":"call-1","output":[part]}]);
        reject_cross_and_preserve_same(
            DownstreamProtocol::Responses,
            payload,
            TransformReasonCode::UnknownSemanticUnit,
        );
    }
    for part in [
        json!({"type":42}),
        json!({"type":"output_text","text":42}),
        json!({"type":"text"}),
        json!({"type":"file","filename":42}),
        json!({"type":"image","image_url":{"opaque":true}}),
    ] {
        let mut payload = base(DownstreamProtocol::Responses);
        payload["input"] = json!([{"type":"function_call","id":"fc-1","call_id":"call-1","name":"lookup","arguments":"{}"},{"type":"function_call_output","id":"fco-1","call_id":"call-1","output":[part]}]);
        for target in TARGETS {
            let failure = transform_request_data(
                &crate::test_transform_context(),
                payload.clone(),
                DownstreamProtocol::Responses,
                target,
                false,
            )
            .expect_err(
                "explicit typed control values must refuse even without cross-contract conversion",
            );
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::InvalidProtocolShape
            );
            assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolResult);
            assert_eq!(failure.phase, TransformPhase::RequestDecode);
        }
    }
}

#[test]
fn tagged_business_tool_results_are_preserved_or_explicitly_refused_in_all_codec_cells() {
    for business in [
        json!({"result":42}),
        json!({"result":[{"type":"text","text":"hello"},{"type":"file","file_url":"https://example.com/fixture.pdf"}]}),
        json!({"type":"text","text":"hello"}),
        json!({"type":"file","filename":"fixture.pdf","file_url":"https://example.com/fixture.pdf"}),
        json!({"type":"image","image_url":"https://example.com/fixture.png"}),
        json!({"error":"business error field, not protocol is_error"}),
        json!({"type":"text","text":"hi","PRIVATE_CONTROL_MARKER":{"google":{"temperature":900}},"result":42}),
        json!({"type":"file","filename":42,"file_url":{"opaque":true},"reasoning_effort":"business"}),
        json!({"type":"image","image_url":"https://example.com/fixture.png","stream_options":{"include_usage":"business"}}),
        json!({"result":{"ok":true},"temperature":900,"logit_bias":{"business":true}}),
    ] {
        for source in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let mut payload = business_call(source, &json!({}), &json!({"type":"object"}));
            match source {
                DownstreamProtocol::Openai => payload["messages"].as_array_mut().unwrap().push(json!({"role":"tool","tool_call_id":"call-opaque","content":business.to_string()})),
                DownstreamProtocol::Responses => payload["input"].as_array_mut().unwrap().push(json!({"type":"function_call_output","call_id":"call-opaque","output":business})),
                DownstreamProtocol::Anthropic => payload["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call-opaque","content":business}]})),
                DownstreamProtocol::Gemini => payload["contents"].as_array_mut().unwrap().push(json!({"role":"user","parts":[{"functionResponse":{"id":"call-opaque","name":"lookup","response":business}}]})),
            }
            for target in TARGETS {
                let result = transform_request_data(
                    &crate::test_transform_context(),
                    payload.clone(),
                    source,
                    target,
                    false,
                );
                if target == UpstreamProtocol::Gemini && source != DownstreamProtocol::Gemini {
                    let failure = result.expect_err(
                        "cross-contract tool history without a thought signature must refuse",
                    );
                    assert_eq!(
                        failure.reason_code,
                        TransformReasonCode::ThoughtSignatureRequired
                    );
                    assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                    continue;
                }
                let transformed =
                    result.unwrap_or_else(|failure| panic!("{source:?}->{target:?}: {failure:?}"));
                if target == UpstreamProtocol::Anthropic {
                    assert_ne!(
                        transformed.value["messages"][1]["content"][0]["is_error"],
                        json!(true),
                        "a business error key is not a protocol error flag"
                    );
                }
                let value = match target {
                    UpstreamProtocol::Openai => transformed.value["messages"][1]["content"].clone(),
                    UpstreamProtocol::Responses => transformed.value["input"][1]["output"].clone(),
                    UpstreamProtocol::Anthropic => {
                        transformed.value["messages"][1]["content"][0]["content"].clone()
                    }
                    UpstreamProtocol::Gemini => {
                        transformed.value["contents"][1]["parts"][0]["functionResponse"]["response"]
                            .clone()
                    }
                };
                let actual = match value {
                    Value::String(text) => {
                        serde_json::from_str::<Value>(&text).expect("JSON result text")
                    }
                    other => other,
                };
                assert_eq!(actual, business, "{source:?}->{target:?}");
            }
        }
    }
}

#[test]
fn tool_result_text_is_never_inferred_from_json_looking_business_bytes() {
    for text in [
        "\"hello\"",
        "  {\"type\":\"text\",\"text\":\"hello\"}  ",
        "[{\"type\":\"file\",\"file_url\":\"https://example.com/fixture.pdf\"}]",
        "null",
        "42",
        "ordinary tool result",
    ] {
        for source in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
        ] {
            let mut payload = business_call(source, &json!({}), &json!({"type":"object"}));
            match source {
                DownstreamProtocol::Openai => payload["messages"].as_array_mut().unwrap().push(json!({"role":"tool","tool_call_id":"call-opaque","content":text})),
                DownstreamProtocol::Responses => payload["input"].as_array_mut().unwrap().push(json!({"type":"function_call_output","call_id":"call-opaque","output":text})),
                DownstreamProtocol::Anthropic => payload["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call-opaque","content":text}]})),
                DownstreamProtocol::Gemini => unreachable!(),
            }
            for target in [
                UpstreamProtocol::Openai,
                UpstreamProtocol::Responses,
                UpstreamProtocol::Anthropic,
            ] {
                let transformed = transform_request_data(
                    &crate::test_transform_context(),
                    payload.clone(),
                    source,
                    target,
                    false,
                )
                .unwrap();
                let actual = match target {
                    UpstreamProtocol::Openai => &transformed.value["messages"][1]["content"],
                    UpstreamProtocol::Responses => &transformed.value["input"][1]["output"],
                    UpstreamProtocol::Anthropic => {
                        &transformed.value["messages"][1]["content"][0]["content"]
                    }
                    UpstreamProtocol::Gemini => unreachable!(),
                };
                assert_eq!(actual, &json!(text), "{source:?}->{target:?}");
            }
        }
    }
}

#[test]
fn declared_responses_tool_content_positions_keep_text_file_and_image_conversion() {
    let parts = json!([
        {"type":"text","text":"typed text"},
        {"type":"file","filename":"fixture.pdf","file_url":"https://example.com/fixture.pdf"},
        {"type":"image","image_url":"https://example.com/fixture.png"}
    ]);
    let mut payload = business_call(
        DownstreamProtocol::Responses,
        &json!({}),
        &json!({"type":"object"}),
    );
    payload["input"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"function_call_output","call_id":"call-opaque","output":parts}));
    for target in [
        UpstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
    ] {
        let result = transform_request_data(
            &crate::test_transform_context(),
            payload.clone(),
            DownstreamProtocol::Responses,
            target,
            false,
        );
        if target == UpstreamProtocol::Openai {
            let failure =
                result.expect_err("actual tool media must not become canonical JSON text");
            assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
            continue;
        }
        let transformed = result.unwrap();
        if target == UpstreamProtocol::Responses {
            assert_eq!(transformed.value["input"][1]["output"], parts);
        } else {
            let actual = &transformed.value["messages"][1]["content"][0]["content"];
            assert!(actual.is_array());
            assert_eq!(actual[0], parts[0]);
            assert_eq!(
                actual[1],
                json!({"type":"document","title":"fixture.pdf","source":{"type":"url","url":"https://example.com/fixture.pdf"}})
            );
            assert_eq!(
                actual[2],
                json!({"type":"image","source":{"type":"url","url":"https://example.com/fixture.png"}})
            );
        }
    }
}
