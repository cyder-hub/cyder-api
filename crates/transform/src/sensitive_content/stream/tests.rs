use super::*;
use cyder_domain::sensitive_content::{
    CompiledPolicy, ExactRuleDraft, PolicyDraft, Replacement, RestoreMap, RuleAction,
    SensitivePolicy, TextLimits,
};
pub(super) fn request_map(pairs: &[(&str, &str)]) -> RestoreMap {
    let draft = PolicyDraft {
        exact_rules: pairs
            .iter()
            .map(|(original, target)| ExactRuleDraft {
                id: None,
                enabled: true,
                action: RuleAction::Replace,
                original: (*original).into(),
                replacement: Replacement::Custom {
                    text: (*target).into(),
                },
            })
            .collect(),
        ..PolicyDraft::default()
    };
    CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0)
        .unwrap()
        .protect(
            &pairs.iter().map(|p| p.0).collect::<Vec<_>>(),
            TextLimits {
                max_input_bytes: 1024 * 1024,
                max_output_bytes: 1024 * 1024,
            },
            || false,
        )
        .unwrap()
        .restore_map
}
#[test]
fn sensitive_content_stream_text_all_utf8_and_byte_splits_match_one_shot_longest_semantics() {
    for marker in ["PUBLIC_MARKER", "汉字😀标记", &"m".repeat(256)] {
        let mapping = request_map(&[("original-secret", marker)]);
        let input = format!("prefix {marker} suffix");
        for split in 0..=input.len() {
            let mut state = TextFragments::default();
            let left = state
                .push_bytes(&input.as_bytes()[..split], &mapping, 4096, || false)
                .unwrap();
            assert!(state.pending_bytes() <= 258);
            let right = state
                .push_bytes(&input.as_bytes()[split..], &mapping, 4096, || false)
                .unwrap();
            let end = state.finish(&mapping, 4096, || false).unwrap();
            assert_eq!(
                format!(
                    "{}{}{}",
                    left.text.expose(),
                    right.text.expose(),
                    end.text.expose()
                ),
                "prefix original-secret suffix"
            );
            assert_eq!(left.restorations + right.restorations + end.restorations, 1);
            assert_eq!(state.pending_bytes(), 0);
        }
    }
    let mapping = request_map(&[
        ("first-secret", "PUBLIC_A"),
        ("second-secret", "PUBLIC_A_LONG"),
        ("overlap-secret", "fghijklmnop"),
        ("left-secret", "abcdefgh"),
    ]);
    for input in [
        "PUBLIC_A_LONG",
        "PUBLIC_A",
        "abcdefgh",
        "PUBLIC_A_LONG PUBLIC_A",
    ] {
        for split in 0..=input.len() {
            let mut state = TextFragments::default();
            let left = state
                .push(&input[..split], &mapping, 4096, || false)
                .unwrap();
            let right = state
                .push(&input[split..], &mapping, 4096, || false)
                .unwrap();
            let end = state.finish(&mapping, 4096, || false).unwrap();
            let whole = mapping
                .restore(input, 4096, || false)
                .unwrap()
                .text
                .unwrap();
            assert_eq!(
                format!(
                    "{}{}{}",
                    left.text.expose(),
                    right.text.expose(),
                    end.text.expose()
                ),
                whole.expose()
            );
        }
    }
}
#[test]
fn sensitive_content_stream_text_releases_unknown_data_and_partial_tail_on_finish_or_cancel() {
    let mapping = request_map(&[("original-secret", "PUBLIC_MARKER")]);
    let mut state = TextFragments::default();
    assert_eq!(
        state
            .push("unknown".repeat(10000).as_str(), &mapping, 100000, || false)
            .unwrap()
            .text
            .expose()
            .len(),
        70000
    );
    assert_eq!(state.pending_bytes(), 0);
    assert_eq!(
        state
            .push("PUBLIC_MAR", &mapping, 100000, || false)
            .unwrap()
            .text
            .expose(),
        ""
    );
    assert_eq!(state.pending_bytes(), 10);
    assert_eq!(
        state
            .finish(&mapping, 100000, || false)
            .unwrap()
            .text
            .expose(),
        "PUBLIC_MAR"
    );
    assert_eq!(
        state
            .finish(&mapping, 100000, || false)
            .unwrap()
            .text
            .expose(),
        ""
    );
    let mut state = TextFragments::default();
    state.push("PUBLIC_", &mapping, 1000, || false).unwrap();
    state.cancel();
    assert_eq!(state.pending_bytes(), 0);
}

#[test]
fn sensitive_content_stream_json_all_splits_preserve_keys_primitives_and_unmatched_escape_lexemes()
{
    let original = "original-\"\\\n汉";
    for target in ["PUBLIC_MARKER", "😀_PUBLIC_MARKER", "MARKER_\"\\_END"] {
        let mapping = request_map(&[(original, target)]);
        let raw = format!(
            r#"{{ "{target_key}": {value}, "name":{value}, "unknown":"\u0061", "n":184467440737095516161, "huge":1e999, "array":[true,false,null,-0.2e+2] }}"#,
            target_key = target.replace('\\', "\\\\").replace('"', "\\\""),
            value = serde_json::to_string(target).unwrap()
        );
        let original_json = serde_json::to_string(original).unwrap();
        let expected = raw
            .replacen(
                &format!(": {}", serde_json::to_string(target).unwrap()),
                &format!(": {original_json}"),
                1,
            )
            .replace(
                &format!(r#""name":{}"#, serde_json::to_string(target).unwrap()),
                &format!(r#""name":{original_json}"#),
            );
        for split in (0..=raw.len()).filter(|i| raw.is_char_boundary(*i)) {
            let mut state = JsonFragments::new(true, 4096);
            let left = state
                .push(&raw[..split], &mapping, 10000, || false)
                .unwrap();
            assert!(state.pending_text_bytes() <= 255);
            let right = state
                .push(&raw[split..], &mapping, 10000, || false)
                .unwrap();
            let end = state.finish(&mapping, 10000, || false).unwrap();
            assert_eq!(
                format!(
                    "{}{}{}",
                    left.text.expose(),
                    right.text.expose(),
                    end.text.expose()
                ),
                expected
            );
            assert_eq!(left.restorations + right.restorations + end.restorations, 2);
            assert_eq!(state.buffered_bytes(), 0);
        }
    }
}

#[test]
fn sensitive_content_stream_json_unicode_escapes_and_surrogate_pairs_decode_across_every_cut() {
    let mapping = request_map(&[
        ("original-secret", "PUBLIC_MARKER"),
        ("emoji-secret", "😀_PUBLIC_MARKER"),
    ]);
    let raw =
        r#"{"name":"\u0050UB\u004cIC_MARKER","id":"\ud83d\ude00_PUBLIC_MARKER","raw":"\u0061"}"#;
    for split in 0..=raw.len() {
        let mut state = JsonFragments::new(true, 4096);
        let left = state.push(&raw[..split], &mapping, 4096, || false).unwrap();
        let right = state.push(&raw[split..], &mapping, 4096, || false).unwrap();
        state.finish(&mapping, 4096, || false).unwrap();
        assert_eq!(
            format!("{}{}", left.text.expose(), right.text.expose()),
            r#"{"name":"original-secret","id":"emoji-secret","raw":"\u0061"}"#
        );
        assert_eq!(left.restorations + right.restorations, 2);
    }
}

#[test]
fn sensitive_content_stream_json_dense_unknown_values_release_bytes_and_invalid_grammar_is_fatal() {
    let mapping = request_map(&[("original-secret", "PUBLIC_MARKER")]);
    let mut state = JsonFragments::new(true, 4096);
    assert_eq!(
        state
            .push(r#"{"large":""#, &mapping, 4096, || false)
            .unwrap()
            .text
            .expose(),
        r#"{"large":""#
    );
    for _ in 0..100 {
        let result = state
            .push(&"x".repeat(1000), &mapping, 4096, || false)
            .unwrap();
        assert_eq!(result.text.expose().len(), 1000);
        assert_eq!(state.buffered_bytes(), 0);
    }
    state.push(r#""}"#, &mapping, 4096, || false).unwrap();
    state.finish(&mapping, 4096, || false).unwrap();
    for invalid in [
        r#"{"x":"\z"}"#,
        r#"{"x":"\ud800"}"#,
        r#"{"x":"\udfff"}"#,
        r#"{"x":01}"#,
        r#"{"x":1,}"#,
        r#"[true,]"#,
        r#"[truex]"#,
        r#"{"x":1e}"#,
        "null true",
        r#"{"x":}"#,
    ] {
        let mut state = JsonFragments::new(true, 4096);
        let result = state.push(invalid, &mapping, 4096, || false);
        assert!(
            result.is_err() || state.finish(&mapping, 4096, || false).is_err(),
            "{invalid}"
        );
        state.cancel();
        assert_eq!(state.buffered_bytes(), 0);
    }
    for valid in [
        "null",
        "true",
        "false",
        "0",
        "-0",
        "0.1",
        "1e+9",
        "[{}]",
        "{\"a\":[null]}",
    ] {
        let mut state = JsonFragments::new(true, 4096);
        state.push(valid, &mapping, 4096, || false).unwrap();
        state.finish(&mapping, 4096, || false).unwrap();
    }
}

#[test]
fn sensitive_content_stream_json_depth_tool_and_temporary_limits_are_enforced_before_growth() {
    let mapping = request_map(&[("original-secret", "PUBLIC_MARKER")]);
    for depth in [64, 65] {
        let raw = format!("{}null{}", "[".repeat(depth), "]".repeat(depth));
        let mut state = JsonFragments::new(true, 4096);
        let result = state.push(&raw, &mapping, 4096, || false);
        if depth == 64 {
            result.unwrap();
            state.finish(&mapping, 4096, || false).unwrap();
        } else {
            assert_eq!(result.unwrap_err(), StreamRestoreError::JsonDepth);
        }
    }
    let mut state = JsonFragments::new(true, 4);
    state.push("\"PUBL", &mapping, 4096, || false).unwrap();
    assert_eq!(state.buffered_bytes(), 4);
    assert_eq!(
        state.push("I", &mapping, 4096, || false).unwrap_err(),
        StreamRestoreError::TemporaryBytes
    );
    state.cancel();
    assert_eq!(state.buffered_bytes(), 0);
    let overhead = r#"{"x":""}"#.len();
    for extra in [0, 1] {
        let raw = format!(
            r#"{{"x":"{}"}}"#,
            "x".repeat(
                cyder_domain::sensitive_content::limits::MAX_TOOL_ARGUMENT_BYTES - overhead + extra
            )
        );
        let mut state = JsonFragments::new(true, 4096);
        let result = state.push(&raw, &mapping, 2 * 1024 * 1024, || false);
        if extra == 0 {
            result.unwrap();
            state.finish(&mapping, 4096, || false).unwrap();
        } else {
            assert_eq!(result.unwrap_err(), StreamRestoreError::ToolBytes);
        }
    }
    let original = "a".repeat(256);
    let mapping = request_map(&[(&original, "PUBLIC_MARKER")]);
    let raw = format!(r#"{{"x":"{}"}}"#, "PUBLIC_MARKER".repeat(5000));
    let mut state = JsonFragments::new(true, 4096);
    assert!(
        state
            .push(&raw, &mapping, 2 * 1024 * 1024, || false)
            .is_err()
    );
}
