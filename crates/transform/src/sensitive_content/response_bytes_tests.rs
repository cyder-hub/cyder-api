use super::*;
use cyder_domain::{
    enums::DownstreamProtocol,
    sensitive_content::{
        CompiledPolicy, ExactRuleDraft, PolicyDraft, Replacement, RestoreMap, RuleAction,
        SensitivePolicy, TextLimits,
    },
};

fn mapping(original: &str) -> RestoreMap {
    let policy = SensitivePolicy::from_draft(PolicyDraft {
        exact_rules: vec![ExactRuleDraft {
            id: None,
            enabled: true,
            action: RuleAction::Replace,
            original: original.into(),
            replacement: Replacement::Custom {
                text: "WIRE_TARGET".into(),
            },
        }],
        ..PolicyDraft::default()
    })
    .unwrap()
    .0;
    CompiledPolicy::compile(policy)
        .unwrap()
        .protect(&[original], limits(4096), || false)
        .unwrap()
        .restore_map
}
fn limits(bytes: usize) -> TextLimits {
    TextLimits {
        max_input_bytes: bytes,
        max_output_bytes: bytes,
    }
}

#[test]
fn sensitive_content_response_json_projects_only_changed_fields_and_keeps_unknown_lexemes() {
    let map = mapping("synthetic-original-secret");
    let raw=br#" { "choices" : [{"index":0,"message":{"content":"WIRE_TARGET","extension":{"a":"first","a":"second","n":18446744073709551615123,"escaped":"\u0041"}}}], "id":"WIRE_TARGET", "usage":{"prompt_tokens":3} } "#;
    let restored = restore_response_json(
        DownstreamProtocol::Openai,
        raw,
        &map,
        JsonOutputMode::Plain,
        limits(4096),
        || false,
    )
    .unwrap();
    assert_eq!(restored.restorations, 1);
    let expected = std::str::from_utf8(raw).unwrap().replacen(
        "\"content\":\"WIRE_TARGET\"",
        "\"content\":\"synthetic-original-secret\"",
        1,
    );
    assert_eq!(restored.body.unwrap().expose(), expected);
}
#[test]
fn sensitive_content_response_json_no_hit_keeps_original_bytes_without_output_allocation() {
    let map = mapping("synthetic-original-secret");
    let raw = br#" {"choices":[{"message":{"content":"WIRE_TARGET_changed"}}]} "#;
    // A modified marker containing the exact marker is still a substring hit.
    let ordinary = br#" {"choices":[{"message":{"content":"WIRE_TARGE_modified"}}]} "#;
    assert!(
        restore_response_json(
            DownstreamProtocol::Openai,
            ordinary,
            &map,
            JsonOutputMode::Plain,
            limits(4096),
            || false
        )
        .unwrap()
        .body
        .is_none()
    );
    assert_eq!(
        restore_response_json(
            DownstreamProtocol::Openai,
            raw,
            &map,
            JsonOutputMode::Plain,
            limits(4096),
            || false
        )
        .unwrap()
        .restorations,
        1
    );
}
#[test]
fn sensitive_content_response_json_wire_budget_uses_actual_escapes_and_numeric_lexemes() {
    let original = "\"".repeat(128);
    let map = mapping(&original);
    let raw = br#"{"choices":[{"message":{"content":"WIRE_TARGET"}}],"extra":1e10}"#;
    let output = restore_response_json(
        DownstreamProtocol::Openai,
        raw,
        &map,
        JsonOutputMode::Plain,
        limits(4096),
        || false,
    )
    .unwrap()
    .body
    .unwrap();
    let mut exact = limits(4096);
    exact.max_output_bytes = output.expose().len();
    assert!(
        restore_response_json(
            DownstreamProtocol::Openai,
            raw,
            &map,
            JsonOutputMode::Plain,
            exact,
            || false
        )
        .is_ok()
    );
    exact.max_output_bytes -= 1;
    assert!(matches!(
        restore_response_json(
            DownstreamProtocol::Openai,
            raw,
            &map,
            JsonOutputMode::Plain,
            exact,
            || false
        )
        .unwrap_err()
        .error,
        TextProtectionError::Core(
            cyder_domain::sensitive_content::ProcessingError::LimitExceeded(_)
        )
    ));
}
#[test]
fn sensitive_content_response_json_declared_json_and_signed_native_arguments_keep_boundaries() {
    let map = mapping("synthetic-native-secret");
    let raw=br#"{"content":[{"type":"tool_use","id":"WIRE_TARGET","name":"WIRE_TARGET","input":{"WIRE_TARGET":"WIRE_TARGET","n":18446744073709551615123}},{"type":"tool_use","signature":"signed","input":{"s":"WIRE_TARGET"}},{"type":"thinking","thinking":"WIRE_TARGET"}]}"#;
    let out = restore_response_json(
        DownstreamProtocol::Anthropic,
        raw,
        &map,
        JsonOutputMode::Plain,
        limits(4096),
        || false,
    )
    .unwrap();
    assert_eq!(out.restorations, 1);
    let expected = std::str::from_utf8(raw).unwrap().replacen(
        "\"WIRE_TARGET\":\"WIRE_TARGET\"",
        "\"WIRE_TARGET\":\"synthetic-native-secret\"",
        1,
    );
    assert_eq!(out.body.unwrap().expose(), expected);
    let invalid = br#"{"choices":[{"message":{"content":"invalid JSON"}}]}"#;
    assert!(
        restore_response_json(
            DownstreamProtocol::Openai,
            invalid,
            &map,
            JsonOutputMode::DeclaredJson,
            limits(4096),
            || false
        )
        .is_err()
    );
    assert!(matches!(
        restore_response_json(
            DownstreamProtocol::Openai,
            invalid,
            &map,
            JsonOutputMode::Plain,
            limits(4096),
            || true
        )
        .unwrap_err()
        .error,
        TextProtectionError::Core(cyder_domain::sensitive_content::ProcessingError::Cancelled)
    ));
}
