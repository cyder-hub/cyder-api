use super::*;
use cyder_domain::{
    enums::UpstreamProtocol as Wire,
    sensitive_content::{
        BudgetKind, CompiledPolicy, ExactRuleDraft, PolicyDraft, PresetId, Replacement, RuleAction,
        SensitivePolicy, TextLimits,
    },
};
use serde_json::{Value, json};

const SECRET: &str = "synthetic-sensitive";
const TARGET: &str = "PUBLIC_MARKER";
fn exact(original: &str, target: &str, action: RuleAction) -> ExactRuleDraft {
    ExactRuleDraft {
        id: None,
        enabled: true,
        action,
        original: original.into(),
        replacement: Replacement::Custom {
            text: target.into(),
        },
    }
}
fn policy(rules: Vec<ExactRuleDraft>) -> CompiledPolicy {
    CompiledPolicy::compile(
        SensitivePolicy::from_draft(PolicyDraft {
            exact_rules: rules,
            ..PolicyDraft::default()
        })
        .unwrap()
        .0,
    )
    .unwrap()
}
fn enabled() -> CompiledPolicy {
    policy(vec![exact(SECRET, TARGET, RuleAction::Replace)])
}
fn limits() -> TextLimits {
    TextLimits {
        max_input_bytes: 4 * 1024 * 1024,
        max_output_bytes: 4 * 1024 * 1024,
    }
}
fn protect(wire: Wire, payload: &mut Value) -> RequestProtection {
    protect_request(wire, payload, &enabled(), limits(), || false).unwrap()
}
fn args(wire: Wire, text: &str) -> Value {
    match wire {
        Wire::Openai => {
            json!({"messages":[{"role":"assistant","tool_calls":[{"id":SECRET,"type":"function","function":{"name":SECRET,"arguments":text}}]}]})
        }
        Wire::Responses => {
            json!({"input":[{"type":"function_call","call_id":SECRET,"name":SECRET,"arguments":text}]})
        }
        _ => panic!("encoded argument wire"),
    }
}
fn encoded_args(wire: Wire, payload: &Value) -> &str {
    match wire {
        Wire::Openai => payload["messages"][0]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .unwrap(),
        Wire::Responses => payload["input"][0]["arguments"].as_str().unwrap(),
        _ => panic!("encoded argument wire"),
    }
}
fn schema() -> Value {
    json!({"title":SECRET,"description":SECRET,"properties":{
        SECRET:{"type":"string","title":SECRET,"description":SECRET,"enum":[SECRET],"default":SECRET,"examples":[SECRET]},
        "nested":{"allOf":[{"description":SECRET,"const":SECRET}],"$defs":{"private":{"title":SECRET}}}
    },"required":[SECRET],"$ref":SECRET,"unknown":{"description":SECRET}})
}
fn assert_schema(schema: &Value) {
    assert_eq!(schema["title"], TARGET);
    assert_eq!(schema["description"], TARGET);
    assert_eq!(schema["properties"][SECRET]["title"], TARGET);
    assert_eq!(schema["properties"][SECRET]["description"], TARGET);
    assert_eq!(schema["properties"][SECRET]["enum"][0], SECRET);
    assert_eq!(schema["properties"][SECRET]["default"], SECRET);
    assert_eq!(schema["properties"][SECRET]["examples"][0], SECRET);
    assert_eq!(
        schema["properties"]["nested"]["allOf"][0]["description"],
        TARGET
    );
    assert_eq!(schema["properties"]["nested"]["allOf"][0]["const"], SECRET);
    assert_eq!(
        schema["properties"]["nested"]["$defs"]["private"]["title"],
        TARGET
    );
    assert_eq!(schema["required"][0], SECRET);
    assert_eq!(schema["$ref"], SECRET);
    assert_eq!(schema["unknown"]["description"], SECRET);
}

#[test]
fn sensitive_content_openai_visits_all_roles_plain_reasoning_refusal_tools_and_schema_annotations()
{
    let mut payload = json!({"model":SECRET,"metadata":{"content":SECRET},"unknown":SECRET,
        "messages":[
            {"role":"system","content":SECRET},{"role":"developer","content":SECRET},
            {"role":"user","content":[{"type":"text","text":SECRET},{"type":"image_url","image_url":{"url":SECRET},"text":SECRET},{"type":"input_audio","input_audio":{"data":SECRET,"format":"wav"}}]},
            {"role":"assistant","content":SECRET,"reasoning_content":SECRET,"refusal":SECRET,
             "tool_calls":[{"id":SECRET,"type":"function","function":{"name":SECRET,"arguments":format!(r#"{{"name":"{SECRET}","id":"{SECRET}","flag":true,"count":4,"null":null}}"#),"unknown":SECRET}}],
             "function_call":{"name":SECRET,"arguments":format!(r#"{{"result":"{SECRET}"}}"#)}},
            {"role":"tool","tool_call_id":SECRET,"content":format!(r#"{{ "name": "{SECRET}", "id": "{SECRET}" }}"#)},
            {"role":"function","name":SECRET,"content":SECRET}],
        "tools":[{"type":"function","function":{"name":SECRET,"description":SECRET,"parameters":schema()}}],
        "response_format":{"type":"json_schema","json_schema":{"name":SECRET,"schema":schema()}}});
    let result = protect(Wire::Openai, &mut payload);
    assert!(result.changed);
    assert_eq!(result.restore_map.len(), 1);
    for i in [0, 1, 3, 5] {
        assert_eq!(payload["messages"][i]["content"], TARGET);
    }
    assert_eq!(payload["messages"][2]["content"][0]["text"], TARGET);
    assert_eq!(payload["messages"][2]["content"][1]["text"], SECRET);
    assert_eq!(
        payload["messages"][2]["content"][1]["image_url"]["url"],
        SECRET
    );
    assert_eq!(
        payload["messages"][2]["content"][2]["input_audio"]["data"],
        SECRET
    );
    assert_eq!(payload["messages"][3]["reasoning_content"], TARGET);
    assert_eq!(payload["messages"][3]["refusal"], TARGET);
    let function = &payload["messages"][3]["tool_calls"][0]["function"];
    let arguments: Value = serde_json::from_str(function["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(
        arguments,
        json!({"name":TARGET,"id":TARGET,"flag":true,"count":4,"null":null})
    );
    assert_eq!(function["name"], SECRET);
    assert_eq!(payload["messages"][3]["tool_calls"][0]["id"], SECRET);
    assert_eq!(function["unknown"], SECRET);
    let output: Value =
        serde_json::from_str(payload["messages"][4]["content"].as_str().unwrap()).unwrap();
    assert_eq!(output, json!({"name":TARGET,"id":TARGET}));
    assert_schema(&payload["tools"][0]["function"]["parameters"]);
    assert_schema(&payload["response_format"]["json_schema"]["schema"]);
    assert_eq!(payload["tools"][0]["function"]["description"], TARGET);
    assert_eq!(payload["tools"][0]["function"]["name"], SECRET);
    for field in ["model", "unknown"] {
        assert_eq!(payload[field], SECRET);
    }
    assert_eq!(payload["metadata"]["content"], SECRET);
}

#[test]
fn sensitive_content_responses_visits_instruction_shorthand_items_tool_output_and_plain_summary() {
    let mut payload = json!({"model":SECRET,"instructions":SECRET,"input":[
        {"role":"developer","content":SECRET},
        {"type":"message","role":"user","id":SECRET,"content":[{"type":"input_text","text":SECRET},{"type":"input_image","image_url":SECRET}]},
        {"type":"message","role":"assistant","content":[{"type":"output_text","text":SECRET,"annotations":[{"title":SECRET}]},{"type":"refusal","refusal":SECRET}]},
        {"type":"function_call","id":SECRET,"call_id":SECRET,"name":SECRET,"arguments":format!(r#"{{"name":"{SECRET}"}}"#)},
        {"type":"function_call_output","call_id":SECRET,"output":{"name":SECRET,"id":SECRET}},
        {"type":"function_call_output","output":[{"type":"text","text":format!(r#"{{"name":"{SECRET}"}}"#)},{"type":"image","image_url":SECRET,"text":SECRET}]},
        {"type":"reasoning","encrypted_content":SECRET,"summary":[{"type":"summary_text","text":SECRET}],"content":[{"type":"reasoning_text","text":SECRET}]},
        {"type":"unknown","content":SECRET},{"content":SECRET,"unknown":SECRET}],
        "tools":[{"type":"function","name":SECRET,"description":SECRET,"parameters":schema()}],
        "text":{"format":{"type":"json_schema","name":SECRET,"schema":schema()}}});
    protect(Wire::Responses, &mut payload);
    assert_eq!(payload["instructions"], TARGET);
    assert_eq!(payload["input"][0]["content"], TARGET);
    assert_eq!(payload["input"][1]["content"][0]["text"], TARGET);
    assert_eq!(payload["input"][1]["content"][1]["image_url"], SECRET);
    assert_eq!(payload["input"][2]["content"][0]["text"], TARGET);
    assert_eq!(
        payload["input"][2]["content"][0]["annotations"][0]["title"],
        SECRET
    );
    assert_eq!(payload["input"][2]["content"][1]["refusal"], TARGET);
    assert_eq!(payload["input"][3]["name"], SECRET);
    assert_eq!(
        payload["input"][4]["output"],
        json!({"name":TARGET,"id":TARGET})
    );
    assert_eq!(payload["input"][5]["output"][1]["text"], SECRET);
    assert_eq!(payload["input"][6]["summary"][0]["text"], TARGET);
    assert_eq!(payload["input"][6]["content"][0]["text"], TARGET);
    assert_eq!(payload["input"][6]["encrypted_content"], SECRET);
    assert_eq!(payload["input"][7]["content"], SECRET);
    assert_eq!(payload["input"][8]["content"], SECRET);
    assert_schema(&payload["tools"][0]["parameters"]);
    assert_schema(&payload["text"]["format"]["schema"]);
    let mut string_input = json!({"input":SECRET,"instructions":SECRET});
    protect(Wire::Responses, &mut string_input);
    assert_eq!(string_input, json!({"input":TARGET,"instructions":TARGET}));
}

#[test]
fn sensitive_content_anthropic_preserves_entire_thinking_signed_media_and_unknown_blocks() {
    let mut payload = json!({"model":SECRET,"system":[{"type":"text","text":SECRET}],"messages":[
        {"role":"user","content":SECRET},
        {"role":"assistant","content":[{"type":"text","text":SECRET},
            {"type":"tool_use","id":SECRET,"name":SECRET,"input":{"name":SECRET,"id":SECRET}},
            {"type":"thinking","thinking":SECRET,"text":SECRET,"signature":"synthetic-signature"},
            {"type":"redacted_thinking","data":SECRET,"text":SECRET},
            {"type":"image","source":{"data":SECRET},"text":SECRET},
            {"type":"text","text":SECRET,"signature":"synthetic-signature"},
            {"type":"unknown","text":SECRET}]},
        {"role":"user","content":[{"type":"tool_result","tool_use_id":SECRET,"content":format!(r#"{{"name":"{SECRET}"}}"#)},
            {"type":"tool_result","content":[{"type":"text","text":SECRET},{"type":"image","source":{"data":SECRET}}]}]}],
        "tools":[{"name":SECRET,"description":SECRET,"input_schema":schema()}],
        "output_config":{"format":{"type":"json_schema","schema":schema()}}});
    let frozen = payload["messages"][1]["content"].as_array().unwrap()[2..].to_vec();
    protect(Wire::Anthropic, &mut payload);
    assert_eq!(payload["system"][0]["text"], TARGET);
    assert_eq!(payload["messages"][0]["content"], TARGET);
    assert_eq!(payload["messages"][1]["content"][0]["text"], TARGET);
    assert_eq!(
        payload["messages"][1]["content"][1]["input"],
        json!({"name":TARGET,"id":TARGET})
    );
    assert_eq!(
        &payload["messages"][1]["content"].as_array().unwrap()[2..],
        frozen.as_slice()
    );
    assert_eq!(payload["messages"][1]["content"][1]["name"], SECRET);
    assert_eq!(
        payload["messages"][2]["content"][1]["content"][0]["text"],
        TARGET
    );
    assert_schema(&payload["tools"][0]["input_schema"]);
    assert_schema(&payload["output_config"]["format"]["schema"]);
    let mut string_system = json!({"system":SECRET,"messages":[]});
    protect(Wire::Anthropic, &mut string_system);
    assert_eq!(string_system["system"], TARGET);
}

#[test]
fn sensitive_content_gemini_covers_business_name_id_code_and_unsigned_parts_only() {
    let mut payload = json!({"systemInstruction":{"parts":[{"text":SECRET}]},"contents":[{"role":"user","parts":[
        {"text":SECRET},{"functionCall":{"name":SECRET,"id":SECRET,"args":{"name":SECRET,"id":SECRET}}},
        {"functionResponse":{"name":SECRET,"id":SECRET,"response":{"name":SECRET,"id":SECRET}}},
        {"executableCode":{"language":SECRET,"code":SECRET}},{"codeExecutionResult":{"outcome":SECRET,"output":SECRET}},
        {"functionCall":{"name":SECRET,"args":{"name":SECRET}},"thoughtSignature":"synthetic-signature","text":SECRET},
        {"text":SECRET,"thought":true},{"inlineData":{"data":SECRET,"mimeType":SECRET}},
        {"fileData":{"fileUri":SECRET,"displayName":SECRET}},{"unknown":{"text":SECRET}}]}],
        "tools":[{"functionDeclarations":[{"name":SECRET,"description":SECRET,"parameters":schema()}]}],
        "generationConfig":{"responseSchema":schema(),"responseJsonSchema":schema(),"responseFormat":{"text":{"schema":schema()}}}});
    let frozen = payload["contents"][0]["parts"].as_array().unwrap()[5..].to_vec();
    protect(Wire::Gemini, &mut payload);
    assert_eq!(payload["systemInstruction"]["parts"][0]["text"], TARGET);
    assert_eq!(payload["contents"][0]["parts"][0]["text"], TARGET);
    assert_eq!(
        payload["contents"][0]["parts"][1]["functionCall"]["args"],
        json!({"name":TARGET,"id":TARGET})
    );
    assert_eq!(
        payload["contents"][0]["parts"][1]["functionCall"]["name"],
        SECRET
    );
    assert_eq!(
        payload["contents"][0]["parts"][1]["functionCall"]["id"],
        SECRET
    );
    assert_eq!(
        payload["contents"][0]["parts"][2]["functionResponse"]["response"],
        json!({"name":TARGET,"id":TARGET})
    );
    assert_eq!(
        payload["contents"][0]["parts"][3]["executableCode"]["code"],
        TARGET
    );
    assert_eq!(
        payload["contents"][0]["parts"][3]["executableCode"]["language"],
        SECRET
    );
    assert_eq!(
        payload["contents"][0]["parts"][4]["codeExecutionResult"]["output"],
        TARGET
    );
    assert_eq!(
        &payload["contents"][0]["parts"].as_array().unwrap()[5..],
        frozen.as_slice()
    );
    assert_schema(&payload["tools"][0]["functionDeclarations"][0]["parameters"]);
    for key in ["responseSchema", "responseJsonSchema"] {
        assert_schema(&payload["generationConfig"][key]);
    }
    assert_schema(&payload["generationConfig"]["responseFormat"]["text"]["schema"]);
}

#[test]
fn sensitive_content_encoded_json_preserves_primitive_lexemes_keys_whitespace_and_one_decode_layer()
{
    for wire in [Wire::Openai, Wire::Responses] {
        let raw = format!(
            r#"{{ "{SECRET}" : "{SECRET}", "name":"{SECRET}", "number":184467440737095516161, "huge":1e999, "bool": true, "null":null, "nested":"{{\"x\":\"{SECRET}\"}}" }}"#
        );
        let mut payload = args(wire, &raw);
        protect(wire, &mut payload);
        let expected = raw
            .replacen(
                &format!(r#""{SECRET}" : "{SECRET}""#),
                &format!(r#""{SECRET}" : "{TARGET}""#),
                1,
            )
            .replace(
                &format!(r#""name":"{SECRET}""#),
                &format!(r#""name":"{TARGET}""#),
            )
            .replace(
                &format!(r#""nested":"{{\"x\":\"{SECRET}\"}}""#),
                &format!(r#""nested":"{{\"x\":\"{TARGET}\"}}""#),
            );
        assert_eq!(encoded_args(wire, &payload), expected);
    }
}

#[test]
fn sensitive_content_multiline_private_key_in_encoded_json_matches_whole_block_and_reencodes_safely()
 {
    let key = "-----BEGIN PRIVATE KEY-----\nsynthetic-body\n-----END PRIVATE KEY-----";
    let mut draft = PolicyDraft::default();
    draft.presets[PresetId::PrivateKey as usize].enabled = true;
    let compiled = CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0).unwrap();
    for wire in [Wire::Openai, Wire::Responses] {
        let mut payload = args(
            wire,
            &json!({"name":key,"quoted":"quote \" \\ 汉\n","nested":{"id":key}}).to_string(),
        );
        let result = protect_request(wire, &mut payload, &compiled, limits(), || false).unwrap();
        let decoded: Value = serde_json::from_str(encoded_args(wire, &payload)).unwrap();
        assert!(
            decoded["name"]
                .as_str()
                .unwrap()
                .starts_with("PRIVATE_KEY_HIDDEN_BY_CYDER_")
        );
        assert_eq!(decoded["name"], decoded["nested"]["id"]);
        assert_eq!(decoded["quoted"], "quote \" \\ 汉\n");
        assert_eq!(result.stats.replacements, 2);
        assert_eq!(
            result
                .restore_map
                .restore(decoded["name"].as_str().unwrap(), 4096, || false)
                .unwrap()
                .text
                .unwrap()
                .expose(),
            key
        );
    }
}

#[test]
fn sensitive_content_invalid_declared_json_has_safe_path_while_plain_tool_results_remain_text() {
    for wire in [Wire::Openai, Wire::Responses] {
        let mut payload = args(wire, &format!("{{{SECRET}"));
        let before = payload.clone();
        let error =
            protect_request(wire, &mut payload, &enabled(), limits(), || false).unwrap_err();
        assert_eq!(
            error.error,
            TextProtectionError::Access(TextAccessError::InvalidJson)
        );
        assert_eq!(error.path.unwrap().field, TextField::ToolArguments);
        assert!(!format!("{error:?} {error}").contains(SECRET));
        assert_eq!(payload, before);
    }
    let text = format!("{} {SECRET}", "{".repeat(65));
    let mut payload = json!({"messages":[{"role":"tool","content":text}]});
    protect(Wire::Openai, &mut payload);
    assert_eq!(
        payload["messages"][0]["content"],
        format!("{} {TARGET}", "{".repeat(65))
    );
}

#[test]
fn sensitive_content_no_match_and_disabled_keep_original_json_encoding_and_unknown_fields() {
    let raw = r#"{  "name" : "\u0061", "num":1.00, "key":"unmatched" }"#;
    for wire in [Wire::Openai, Wire::Responses] {
        let mut payload = args(wire, raw);
        let before = payload.clone();
        let result = protect(wire, &mut payload);
        assert!(!result.changed);
        assert!(result.restore_map.is_empty());
        assert_eq!(payload, before);
        let disabled = CompiledPolicy::compile(SensitivePolicy::empty()).unwrap();
        let mut invalid = args(wire, "{invalid JSON");
        let before = invalid.clone();
        assert!(
            !protect_request(wire, &mut invalid, &disabled, limits(), || false)
                .unwrap()
                .changed
        );
        assert_eq!(invalid, before);
    }
}

#[test]
fn sensitive_content_json_depth_64_passes_and_65_fails_for_native_and_encoded_values() {
    let safe = enabled();
    for depth in [64, 65] {
        let mut value = json!(SECRET);
        for _ in 0..depth {
            value = json!([value]);
        }
        for wire in [Wire::Anthropic, Wire::Gemini] {
            let mut payload = if wire == Wire::Anthropic {
                json!({"messages":[{"role":"assistant","content":[{"type":"tool_use","input":value}]}]})
            } else {
                json!({"contents":[{"parts":[{"functionCall":{"name":"test","args":value}}]}]})
            };
            let result = protect_request(wire, &mut payload, &safe, limits(), || false);
            if depth == 64 {
                assert!(result.unwrap().changed);
            } else {
                assert_eq!(
                    result.unwrap_err().error,
                    TextProtectionError::Access(TextAccessError::JsonDepth)
                );
            }
        }
        for wire in [Wire::Openai, Wire::Responses] {
            let raw = format!("{}\"{SECRET}\"{}", "[".repeat(depth), "]".repeat(depth));
            let mut payload = args(wire, &raw);
            let result = protect_request(wire, &mut payload, &safe, limits(), || false);
            if depth == 64 {
                assert!(result.unwrap().changed);
            } else {
                assert_eq!(
                    result.unwrap_err().error,
                    TextProtectionError::Access(TextAccessError::JsonDepth)
                );
            }
        }
    }
}

#[test]
fn sensitive_content_block_in_later_field_prevents_any_earlier_document_patch() {
    let compiled = policy(vec![
        exact(SECRET, TARGET, RuleAction::Replace),
        exact("deny-synthetic", "DENY_MARKER", RuleAction::Block),
    ]);
    let mut payload = json!({"messages":[{"role":"system","content":SECRET},{"role":"tool","content":r#"{"name":"deny-synthetic"}"#}]});
    let before = payload.clone();
    let error =
        protect_request(Wire::Openai, &mut payload, &compiled, limits(), || false).unwrap_err();
    assert_eq!(
        error.error,
        TextProtectionError::Core(ProcessingError::Blocked)
    );
    assert_eq!(error.stats.candidates, 2);
    assert_eq!(payload, before);
}

#[test]
fn sensitive_content_outer_json_escape_budget_is_exact_and_failure_does_not_mutate() {
    let target = "replacement-\"\\\n汉字";
    let compiled = policy(vec![exact(SECRET, target, RuleAction::Replace)]);
    for wire in [Wire::Openai, Wire::Responses] {
        let input = args(wire, &json!({"name":SECRET,"id":SECRET}).to_string());
        let mut expected = input.clone();
        protect_request(wire, &mut expected, &compiled, limits(), || false).unwrap();
        let exact = serde_json::to_vec(&expected).unwrap().len();
        for bound in [exact, exact - 1] {
            let mut payload = input.clone();
            let result = protect_request(
                wire,
                &mut payload,
                &compiled,
                TextLimits {
                    max_output_bytes: bound,
                    ..limits()
                },
                || false,
            );
            if bound == exact {
                assert_eq!(payload, expected);
                assert!(result.unwrap().changed);
            } else {
                let failure = result.unwrap_err();
                assert_eq!(
                    failure.error,
                    TextProtectionError::Core(ProcessingError::LimitExceeded(
                        BudgetKind::OutputBytes
                    ))
                );
                assert_eq!(failure.stats.candidates, 2);
                assert_eq!(failure.stats.replacements, 0);
                assert_eq!(failure.stats.mappings, 0);
                assert_eq!(payload, input);
            }
        }
    }
}

#[test]
fn sensitive_content_final_budget_allows_a_later_shrink_after_an_earlier_expansion() {
    let large = "x".repeat(200);
    let compiled = policy(vec![
        exact(SECRET, &large, RuleAction::Replace),
        exact(&large, "SHORT_MARKER", RuleAction::Replace),
    ]);
    let input =
        json!({"messages":[{"role":"user","content":SECRET},{"role":"assistant","content":large}]});
    let expected = json!({"messages":[{"role":"user","content":large},{"role":"assistant","content":"SHORT_MARKER"}]});
    let bound = serde_json::to_vec(&expected).unwrap().len();
    let mut payload = input;
    protect_request(
        Wire::Openai,
        &mut payload,
        &compiled,
        TextLimits {
            max_output_bytes: bound,
            ..limits()
        },
        || false,
    )
    .unwrap();
    assert_eq!(payload, expected);
}

#[test]
fn sensitive_content_decoded_unicode_byte_accounting_and_cancellation_leave_document_untouched() {
    let compiled = policy(vec![exact("汉", TARGET, RuleAction::Replace)]);
    let mut payload = args(Wire::Openai, r#"{"a":"\u6c49","b":"\ud83d\ude00"}"#);
    payload["messages"][0]["content"] = json!("q".repeat(33));
    let result = protect_request(
        Wire::Openai,
        &mut payload,
        &compiled,
        TextLimits {
            max_input_bytes: 40,
            ..limits()
        },
        || false,
    )
    .unwrap();
    assert_eq!(result.stats.replacements, 1);
    let mut payload = args(Wire::Openai, &json!({"name":SECRET}).to_string());
    let before = payload.clone();
    assert_eq!(
        protect_request(Wire::Openai, &mut payload, &enabled(), limits(), || true)
            .unwrap_err()
            .error,
        TextProtectionError::Core(ProcessingError::Cancelled)
    );
    assert_eq!(payload, before);
}

#[test]
fn sensitive_content_tool_argument_one_mib_input_and_reencoded_output_limits_are_independent() {
    use cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES;
    fn payload(wire: Wire, value: Value) -> Value {
        match wire {
            Wire::Openai | Wire::Responses => args(wire, &value.to_string()),
            Wire::Anthropic => {
                json!({"messages":[{"content":[{"type":"tool_use","input":value}]}]})
            }
            Wire::Gemini => json!({"contents":[{"parts":[{"functionCall":{"args":value}}]}]}),
        }
    }
    let overhead = json!({"name":""}).to_string().len();
    let compiled = policy(vec![exact(SECRET, &"X".repeat(256), RuleAction::Replace)]);
    for wire in Wire::ALL {
        for extra in [0, 1] {
            let value = json!({"name":"p".repeat(MAX_TOOL_ARGUMENT_BYTES-overhead+extra)});
            let mut document = payload(wire, value);
            let before = document.clone();
            let result = protect_request(wire, &mut document, &compiled, limits(), || false);
            if extra == 0 {
                assert!(!result.unwrap().changed);
            } else {
                assert_eq!(
                    result.unwrap_err().error,
                    TextProtectionError::Core(ProcessingError::LimitExceeded(
                        BudgetKind::InputBytes
                    ))
                );
            }
            assert_eq!(document, before);
        }
        let value = json!({"name":format!("{}{SECRET}", "p".repeat(MAX_TOOL_ARGUMENT_BYTES-overhead-SECRET.len()))});
        let mut document = payload(wire, value);
        let before = document.clone();
        assert_eq!(
            protect_request(wire, &mut document, &compiled, limits(), || false)
                .unwrap_err()
                .error,
            TextProtectionError::Core(ProcessingError::LimitExceeded(BudgetKind::OutputBytes))
        );
        assert_eq!(document, before);
    }
}
