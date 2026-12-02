use super::*;
use cyder_domain::{
    enums::{DownstreamProtocol as Wire, UpstreamProtocol},
    sensitive_content::{
        BudgetKind, CompiledPolicy, ExactRuleDraft, PolicyDraft, Replacement, RuleAction,
        SensitivePolicy, TextLimits,
    },
};
use serde_json::{Value, json};

const ORIGINAL: &str = "synthetic-\"secret\\\n汉";
const TARGET: &str = "PUBLIC_RESPONSE_MARKER";
fn limits() -> TextLimits {
    TextLimits {
        max_input_bytes: 4 * 1024 * 1024,
        max_output_bytes: 4 * 1024 * 1024,
    }
}
fn mapping(original: &str, target: &str) -> cyder_domain::sensitive_content::RestoreMap {
    let policy = SensitivePolicy::from_draft(PolicyDraft {
        exact_rules: vec![ExactRuleDraft {
            id: None,
            enabled: true,
            action: RuleAction::Replace,
            original: original.into(),
            replacement: Replacement::Custom {
                text: target.into(),
            },
        }],
        ..PolicyDraft::default()
    })
    .unwrap()
    .0;
    CompiledPolicy::compile(policy)
        .unwrap()
        .protect(&[original], limits(), || false)
        .unwrap()
        .restore_map
}
fn text_response(wire: Wire, text: &str) -> Value {
    match wire {
        Wire::Openai => {
            json!({"model":TARGET,"choices":[{"index":0,"message":{"role":"assistant","content":text},"finish_reason":"stop"}],"usage":{"total_tokens":7}})
        }
        Wire::Responses => {
            json!({"model":TARGET,"output":[{"type":"message","id":TARGET,"content":[{"type":"output_text","text":text}]}],"usage":{"total_tokens":7},"status":"completed"})
        }
        Wire::Anthropic => {
            json!({"model":TARGET,"content":[{"type":"text","text":text}],"usage":{"output_tokens":7},"stop_reason":"end_turn"})
        }
        Wire::Gemini => {
            json!({"modelVersion":TARGET,"candidates":[{"index":0,"content":{"parts":[{"text":text}]},"finishReason":"STOP"}],"usageMetadata":{"totalTokenCount":7}})
        }
    }
}
fn text<'a>(wire: Wire, value: &'a Value) -> &'a str {
    match wire {
        Wire::Openai => value["choices"][0]["message"]["content"].as_str().unwrap(),
        Wire::Responses => value["output"][0]["content"][0]["text"].as_str().unwrap(),
        Wire::Anthropic => value["content"][0]["text"].as_str().unwrap(),
        Wire::Gemini => value["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap(),
    }
}
fn restore(wire: Wire, value: &mut Value, mode: JsonOutputMode) -> ResponseRestoration {
    restore_response(
        wire,
        value,
        &mapping(ORIGINAL, TARGET),
        mode,
        limits(),
        || false,
    )
    .unwrap()
}

#[test]
fn sensitive_content_response_text_in_all_wire_families_preserves_usage_identity_and_unknowns() {
    for wire in Wire::ALL {
        let mut value = text_response(wire, &format!("{TARGET} unknown PUBLIC_RESPONSE_MAR"));
        value["unknown"] = json!({"text":TARGET,"id":TARGET});
        let result = restore(wire, &mut value, JsonOutputMode::Plain);
        assert!(result.changed);
        assert_eq!(result.restorations, 1);
        assert_eq!(
            text(wire, &value),
            format!("{ORIGINAL} unknown PUBLIC_RESPONSE_MAR")
        );
        assert_eq!(value["unknown"], json!({"text":TARGET,"id":TARGET}));
        if wire == Wire::Gemini {
            assert_eq!(value["usageMetadata"]["totalTokenCount"], 7);
            assert_eq!(value["modelVersion"], TARGET);
        } else {
            assert_eq!(value["model"], TARGET);
        }
    }
}

#[test]
fn sensitive_content_response_json_output_restores_only_values_with_correct_quote_layers() {
    for wire in Wire::ALL {
        let raw = format!(
            r#"{{ "{TARGET}" : "{TARGET}", "name":"{TARGET}", "n":184467440737095516161, "flag":true, "empty":null }}"#
        );
        let mut value = text_response(wire, &raw);
        let result = restore(wire, &mut value, JsonOutputMode::DeclaredJson);
        assert_eq!(result.restorations, 2);
        let actual = text(wire, &value);
        let escaped = serde_json::to_string(ORIGINAL).unwrap();
        let expected = raw
            .replacen(
                &format!(r#""{TARGET}" : "{TARGET}""#),
                &format!(r#""{TARGET}" : {escaped}"#),
                1,
            )
            .replace(
                &format!(r#""name":"{TARGET}""#),
                &format!(r#""name":{escaped}"#),
            );
        assert_eq!(actual, expected);
        // Syntax is validated without rounding the non-string numeric lexeme.
        assert!(serde_json::from_str::<&serde_json::value::RawValue>(actual).is_ok());
    }
}

#[test]
fn sensitive_content_response_tools_decode_business_name_id_and_preserve_protocol_identity() {
    let arguments = json!({"name":TARGET,"id":TARGET,"key":true,"amount":7,"empty":null});
    for wire in Wire::ALL {
        let mut value = match wire {
            Wire::Openai => {
                json!({"choices":[{"message":{"tool_calls":[{"id":TARGET,"function":{"name":TARGET,"arguments":arguments.to_string()}}]}}]})
            }
            Wire::Responses => {
                json!({"output":[{"type":"function_call","id":TARGET,"call_id":TARGET,"name":TARGET,"arguments":arguments.to_string()}]})
            }
            Wire::Anthropic => {
                json!({"content":[{"type":"tool_use","id":TARGET,"name":TARGET,"input":arguments}]})
            }
            Wire::Gemini => {
                json!({"candidates":[{"content":{"parts":[{"functionCall":{"id":TARGET,"name":TARGET,"args":arguments}}]}}]})
            }
        };
        let result = restore(wire, &mut value, JsonOutputMode::Plain);
        assert_eq!(result.restorations, 2);
        let (business, identity) = match wire {
            Wire::Openai => (
                serde_json::from_str::<Value>(
                    value["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"]
                        .as_str()
                        .unwrap(),
                )
                .unwrap(),
                value["choices"][0]["message"]["tool_calls"][0]["id"].clone(),
            ),
            Wire::Responses => (
                serde_json::from_str(value["output"][0]["arguments"].as_str().unwrap()).unwrap(),
                value["output"][0]["call_id"].clone(),
            ),
            Wire::Anthropic => (
                value["content"][0]["input"].clone(),
                value["content"][0]["id"].clone(),
            ),
            Wire::Gemini => (
                value["candidates"][0]["content"]["parts"][0]["functionCall"]["args"].clone(),
                value["candidates"][0]["content"]["parts"][0]["functionCall"]["id"].clone(),
            ),
        };
        assert_eq!(
            business,
            json!({"name":ORIGINAL,"id":ORIGINAL,"key":true,"amount":7,"empty":null})
        );
        assert_eq!(identity, TARGET);
    }
}

#[test]
fn sensitive_content_response_plain_reasoning_refusal_and_opaque_blocks_obey_field_contract() {
    let mut openai = json!({"choices":[{"message":{"content":TARGET,"reasoning_content":TARGET,"refusal":TARGET,
        "tool_calls":[{"id":TARGET,"function":{"name":TARGET,"arguments":format!(r#"{{"x":"{TARGET}"}}"#)}}]}}]});
    assert_eq!(
        restore(Wire::Openai, &mut openai, JsonOutputMode::Plain).restorations,
        4
    );
    for field in ["content", "reasoning_content", "refusal"] {
        assert_eq!(openai["choices"][0]["message"][field], ORIGINAL);
    }
    let mut responses = json!({"output":[
        {"type":"reasoning","encrypted_content":TARGET,"summary":[{"type":"summary_text","text":TARGET}],"content":[{"type":"reasoning_text","text":TARGET}]},
        {"type":"message","content":[{"type":"refusal","refusal":TARGET},{"type":"input_image","image_url":TARGET},{"type":"unknown","text":TARGET}]}
    ]});
    assert_eq!(
        restore(
            Wire::Responses,
            &mut responses,
            JsonOutputMode::DeclaredJson
        )
        .restorations,
        3
    );
    assert_eq!(responses["output"][0]["encrypted_content"], TARGET);
    assert_eq!(responses["output"][1]["content"][1]["image_url"], TARGET);
    assert_eq!(responses["output"][1]["content"][2]["text"], TARGET);
    let mut anthropic = json!({"content":[{"type":"text","text":TARGET},
        {"type":"thinking","thinking":TARGET,"signature":"synthetic-signature"},{"type":"redacted_thinking","data":TARGET},
        {"type":"text","text":TARGET,"signature":"synthetic-signature"},{"type":"image","source":{"data":TARGET}}]});
    let frozen = anthropic["content"].as_array().unwrap()[1..].to_vec();
    assert_eq!(
        restore(Wire::Anthropic, &mut anthropic, JsonOutputMode::Plain).restorations,
        1
    );
    assert_eq!(
        &anthropic["content"].as_array().unwrap()[1..],
        frozen.as_slice()
    );
}

#[test]
fn sensitive_content_response_gemini_unsigned_code_function_result_and_null_signature_are_restored()
{
    let mut value = json!({"candidates":[{"content":{"parts":[
        {"functionCall":{"name":TARGET,"args":{"name":TARGET}},"thoughtSignature":"synthetic-signature"},
        {"text":TARGET,"thought":true},{"text":TARGET,"thoughtSignature":"synthetic-signature"},
        {"functionCall":{"name":TARGET,"args":{"name":TARGET}},"thoughtSignature":null},
        {"functionResponse":{"name":TARGET,"response":{"id":TARGET}}},
        {"executableCode":{"language":TARGET,"code":TARGET}},{"codeExecutionResult":{"outcome":TARGET,"output":TARGET}}
    ]}}]});
    let frozen = value["candidates"][0]["content"]["parts"]
        .as_array()
        .unwrap()[..3]
        .to_vec();
    assert_eq!(
        restore(Wire::Gemini, &mut value, JsonOutputMode::Plain).restorations,
        4
    );
    assert_eq!(
        &value["candidates"][0]["content"]["parts"]
            .as_array()
            .unwrap()[..3],
        frozen.as_slice()
    );
    assert_eq!(
        value["candidates"][0]["content"]["parts"][3]["functionCall"]["args"]["name"],
        ORIGINAL
    );
    assert_eq!(
        value["candidates"][0]["content"]["parts"][3]["functionCall"]["name"],
        TARGET
    );
}

#[test]
fn sensitive_content_response_invalid_declared_output_and_tool_json_fail_without_repair_or_root_mutation()
 {
    for wire in Wire::ALL {
        let mut value = text_response(wire, &format!("{{{TARGET}"));
        let before = value.clone();
        let failure = restore_response(
            wire,
            &mut value,
            &mapping(ORIGINAL, TARGET),
            JsonOutputMode::DeclaredJson,
            limits(),
            || false,
        )
        .unwrap_err();
        assert_eq!(
            failure.error,
            TextProtectionError::Access(TextAccessError::InvalidJson)
        );
        assert!(!format!("{failure:?}").contains(TARGET));
        assert_eq!(value, before);
    }
    let mut value = json!({"choices":[{"message":{"content":TARGET,"tool_calls":[{"function":{"arguments":"{broken-json"}}]}}]});
    let before = value.clone();
    assert_eq!(
        restore_response(
            Wire::Openai,
            &mut value,
            &mapping(ORIGINAL, TARGET),
            JsonOutputMode::Plain,
            limits(),
            || false
        )
        .unwrap_err()
        .error,
        TextProtectionError::Access(TextAccessError::InvalidJson)
    );
    assert_eq!(value, before);
}

#[test]
fn sensitive_content_response_unknown_markers_no_map_and_untouched_json_keep_original_encoding() {
    for wire in Wire::ALL {
        let raw = r#"{ "name" : "\u0061", "value":"unmatched", "count":1.00 }"#;
        let mut value = text_response(wire, raw);
        let before = value.clone();
        let result = restore(wire, &mut value, JsonOutputMode::DeclaredJson);
        assert!(!result.changed);
        assert_eq!(result.restorations, 0);
        assert_eq!(value, before);
        let empty = cyder_domain::sensitive_content::RestoreMap::default();
        let mut invalid = text_response(wire, "{broken JSON");
        let before = invalid.clone();
        assert!(
            !restore_response(
                wire,
                &mut invalid,
                &empty,
                JsonOutputMode::Plain,
                limits(),
                || false
            )
            .unwrap()
            .changed
        );
        assert_eq!(invalid, before);
    }
}

#[test]
fn sensitive_content_response_outer_escape_expansion_is_limited_before_all_document_patches() {
    for wire in Wire::ALL {
        let input = text_response(wire, &format!(r#"{{"name":"{TARGET}"}}"#));
        let mut expected = input.clone();
        restore(wire, &mut expected, JsonOutputMode::DeclaredJson);
        let bound = serde_json::to_vec(&expected).unwrap().len();
        for limit in [bound, bound - 1] {
            let mut value = input.clone();
            let result = restore_response(
                wire,
                &mut value,
                &mapping(ORIGINAL, TARGET),
                JsonOutputMode::DeclaredJson,
                TextLimits {
                    max_output_bytes: limit,
                    ..limits()
                },
                || false,
            );
            if limit == bound {
                assert_eq!(value, expected);
                assert_eq!(result.unwrap().restorations, 1);
            } else {
                assert_eq!(
                    result.unwrap_err().error,
                    TextProtectionError::Core(ProcessingError::LimitExceeded(
                        BudgetKind::OutputBytes
                    ))
                );
                assert_eq!(value, input);
            }
        }
    }
}

#[test]
fn sensitive_content_response_declared_json_output_can_exceed_tool_limit_within_decoded_body_limit()
{
    use cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES;
    let large = "p".repeat(MAX_TOOL_ARGUMENT_BYTES + 1);
    let content = json!({"large":large,"name":TARGET}).to_string();
    let mut value = text_response(Wire::Openai, &content);
    assert_eq!(
        restore(Wire::Openai, &mut value, JsonOutputMode::DeclaredJson).restorations,
        1
    );
    let decoded: Value = serde_json::from_str(text(Wire::Openai, &value)).unwrap();
    assert_eq!(
        decoded["large"].as_str().unwrap().len(),
        MAX_TOOL_ARGUMENT_BYTES + 1
    );
    assert_eq!(decoded["name"], ORIGINAL);
}

#[test]
fn sensitive_content_response_nonrecursive_restore_preserves_a_target_inside_generated_original() {
    let first = "first-original-PUBLIC_TARGET_B";
    let second = "second-original";
    let draft = PolicyDraft {
        exact_rules: vec![
            ExactRuleDraft {
                id: None,
                enabled: true,
                action: RuleAction::Replace,
                original: first.into(),
                replacement: Replacement::Custom {
                    text: "PUBLIC_TARGET_A".into(),
                },
            },
            ExactRuleDraft {
                id: None,
                enabled: true,
                action: RuleAction::Replace,
                original: second.into(),
                replacement: Replacement::Custom {
                    text: "PUBLIC_TARGET_B".into(),
                },
            },
        ],
        ..PolicyDraft::default()
    };
    let compiled = CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0).unwrap();
    let mapping = compiled
        .protect(&[first, second], limits(), || false)
        .unwrap()
        .restore_map;
    let mut value = text_response(Wire::Openai, "PUBLIC_TARGET_A PUBLIC_TARGET_B");
    let result = restore_response(
        Wire::Openai,
        &mut value,
        &mapping,
        JsonOutputMode::Plain,
        limits(),
        || false,
    )
    .unwrap();
    assert_eq!(text(Wire::Openai, &value), format!("{first} {second}"));
    assert_eq!(result.restorations, 2);
}

#[test]
fn sensitive_content_response_json_declaration_is_taken_from_generation_format_only() {
    for protocol in UpstreamProtocol::ALL {
        let declared = match protocol {
            UpstreamProtocol::Openai => json!({"response_format":{"type":"json_schema"}}),
            UpstreamProtocol::Responses => json!({"text":{"format":{"type":"json_object"}}}),
            UpstreamProtocol::Anthropic => {
                json!({"output_config":{"format":{"type":"json_schema"}}})
            }
            UpstreamProtocol::Gemini => {
                json!({"generationConfig":{"responseMimeType":"application/json"}})
            }
        };
        assert_eq!(
            json_output_mode(protocol, &declared),
            JsonOutputMode::DeclaredJson
        );
        assert_eq!(
            json_output_mode(
                protocol,
                &json!({"metadata":{"content_type":"application/json"},"tools":[{"parameters":{"type":"object"}}]})
            ),
            JsonOutputMode::Plain
        );
    }
}
