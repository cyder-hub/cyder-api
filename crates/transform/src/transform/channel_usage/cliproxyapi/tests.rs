use super::*;
use crate::transform::stream::usage::WireUsageStreamReducer;
use crate::wire_usage::{WireEvidenceSource, WireIssueReason, WireValue};
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use serde_json::json;

fn identity(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Cliproxyapi,
        api_id,
    }
}

fn observe(api_id: ChannelApiId, body: Value) -> WireUsageObservation {
    super::super::observe_channel_generation_usage_bytes(
        &serde_json::to_vec(&body).unwrap(),
        &identity(api_id),
        true,
    )
    .unwrap()
    .unwrap()
}

fn observe_raw(api_id: ChannelApiId, body: &str) -> WireUsageObservation {
    super::super::observe_channel_generation_usage_bytes(body.as_bytes(), &identity(api_id), true)
        .unwrap()
        .unwrap()
}

fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
    observation.meters().get(meter).quantity()
}

fn event(value: Value) -> crate::SseEvent {
    crate::SseEvent {
        event: value.get("type").and_then(Value::as_str).map(str::to_owned),
        data: value.to_string(),
        ..Default::default()
    }
}

#[test]
fn four_cli_conversation_producers_keep_exact_wire_components_under_distinct_profiles() {
    let cases = [
        (
            ChannelApiId::ChatCompletions,
            json!({"usage":{"prompt_tokens":11,"completion_tokens":7,"total_tokens":18,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens_details":{"reasoning_tokens":4}}}),
            WireUsageProfile::CliproxyapiChatConversation,
            [Some(8), None, Some(3), Some(7)],
            Some(4),
        ),
        (
            ChannelApiId::Responses,
            json!({"usage":{"input_tokens":11,"output_tokens":7,"total_tokens":18,"input_tokens_details":{"cached_tokens":3},"output_tokens_details":{"reasoning_tokens":4}}}),
            WireUsageProfile::CliproxyapiResponsesConversation,
            [Some(8), None, Some(3), Some(7)],
            Some(4),
        ),
        (
            ChannelApiId::Messages,
            json!({"usage":{"input_tokens":8,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":7}}),
            WireUsageProfile::CliproxyapiMessagesConversation,
            [Some(8), Some(2), Some(3), Some(7)],
            None,
        ),
        (
            ChannelApiId::GenerateContent,
            json!({"usageMetadata":{"promptTokenCount":11,"cachedContentTokenCount":3,"candidatesTokenCount":3,"thoughtsTokenCount":4,"toolUsePromptTokenCount":0,"totalTokenCount":18}}),
            WireUsageProfile::CliproxyapiGeminiConversation,
            [Some(8), None, Some(3), Some(7)],
            Some(4),
        ),
    ];
    for (api_id, body, profile, expected, reasoning) in cases {
        let observation = observe(api_id, body);
        assert_eq!(observation.profile(), profile);
        for (meter, expected) in M::TOKEN_METERS.into_iter().zip(expected) {
            assert_eq!(known(&observation, meter), expected, "{profile}/{meter:?}");
        }
        assert_eq!(
            observation
                .details()
                .get(D::ReasoningOutputTokens)
                .quantity(),
            reasoning
        );
        assert!(observation.issues().is_empty(), "{profile:?}");
    }
}

#[test]
fn missing_optional_components_stay_unknown_and_are_never_filled_with_zero() {
    for (api_id, body, output) in [
        (
            ChannelApiId::ChatCompletions,
            json!({"usage":{"prompt_tokens":11,"completion_tokens":7,"total_tokens":18}}),
            Some(7),
        ),
        (
            ChannelApiId::Responses,
            json!({"usage":{"input_tokens":11,"output_tokens":7,"total_tokens":18}}),
            Some(7),
        ),
        (
            ChannelApiId::Messages,
            json!({"usage":{"input_tokens":8,"output_tokens":7}}),
            Some(7),
        ),
        (
            ChannelApiId::GenerateContent,
            json!({"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7,"totalTokenCount":18}}),
            None,
        ),
    ] {
        let observation = observe(api_id, body);
        assert_eq!(known(&observation, M::TokenOutput), output);
        assert_eq!(known(&observation, M::TokenCacheRead), None);
        assert_ne!(known(&observation, M::TokenCacheRead), Some(0));
    }
}

#[test]
fn duplicate_usage_fields_degrade_only_their_dependent_quantities() {
    let cases = [
        (
            ChannelApiId::ChatCompletions,
            r#"{"usage":{"prompt_tokens":11,"prompt_tokens":12,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens":7,"total_tokens":18}}"#,
        ),
        (
            ChannelApiId::Responses,
            r#"{"usage":{"input_tokens":11,"input_tokens":12,"input_tokens_details":{"cached_tokens":3},"output_tokens":7,"total_tokens":18}}"#,
        ),
        (
            ChannelApiId::Messages,
            r#"{"usage":{"input_tokens":8,"input_tokens":9,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":7}}"#,
        ),
        (
            ChannelApiId::GenerateContent,
            r#"{"usageMetadata":{"promptTokenCount":11,"promptTokenCount":12,"cachedContentTokenCount":3,"candidatesTokenCount":7,"thoughtsTokenCount":0,"toolUsePromptTokenCount":0,"totalTokenCount":18}}"#,
        ),
    ];
    for (api_id, raw) in cases {
        let observation = observe_raw(api_id, raw);
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert_eq!(known(&observation, M::TokenOutput), Some(7));
        assert!(
            observation
                .issues()
                .iter()
                .any(|issue| issue.reason == WireIssueReason::ComponentConflict)
        );
    }
}

#[test]
fn malformed_overflow_and_component_conflicts_do_not_poison_independent_output() {
    for bad in [json!(-1), json!(1.5), json!("3"), json!(u64::MAX)] {
        for (api_id, body) in [
            (
                ChannelApiId::ChatCompletions,
                json!({"usage":{"prompt_tokens":11,"prompt_tokens_details":{"cached_tokens":bad.clone()},"completion_tokens":7,"total_tokens":18}}),
            ),
            (
                ChannelApiId::Responses,
                json!({"usage":{"input_tokens":11,"input_tokens_details":{"cached_tokens":bad.clone()},"output_tokens":7,"total_tokens":18}}),
            ),
            (
                ChannelApiId::Messages,
                json!({"usage":{"input_tokens":8,"cache_creation_input_tokens":2,"cache_read_input_tokens":bad.clone(),"output_tokens":7}}),
            ),
            (
                ChannelApiId::GenerateContent,
                json!({"usageMetadata":{"promptTokenCount":11,"cachedContentTokenCount":bad,"candidatesTokenCount":3,"thoughtsTokenCount":4,"toolUsePromptTokenCount":0,"totalTokenCount":18}}),
            ),
        ] {
            let observation = observe(api_id, body);
            assert_eq!(known(&observation, M::TokenCacheRead), None);
            assert_eq!(known(&observation, M::TokenOutput), Some(7));
        }
    }
    let overlap = observe(
        ChannelApiId::ChatCompletions,
        json!({"usage":{"prompt_tokens":2,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens":7,"total_tokens":9}}),
    );
    assert_eq!(known(&overlap, M::TokenUncachedInput), None);
    assert_eq!(known(&overlap, M::TokenCacheRead), None);
    assert_eq!(known(&overlap, M::TokenOutput), Some(7));

    let messages = observe(
        ChannelApiId::Messages,
        json!({"usage":{"input_tokens":8,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":7}}),
    );
    assert_eq!(known(&messages, M::TokenUncachedInput), Some(8));
    assert_eq!(known(&messages, M::TokenCacheWrite), Some(2));
    assert_eq!(known(&messages, M::TokenCacheRead), Some(3));

    for (api_id, body) in [
        (
            ChannelApiId::ChatCompletions,
            json!({"usage":{"prompt_tokens":11,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens":7,"total_tokens":17}}),
        ),
        (
            ChannelApiId::Responses,
            json!({"usage":{"input_tokens":11,"input_tokens_details":{"cached_tokens":3},"output_tokens":7,"total_tokens":17}}),
        ),
        (
            ChannelApiId::GenerateContent,
            json!({"usageMetadata":{"promptTokenCount":11,"cachedContentTokenCount":3,"candidatesTokenCount":3,"thoughtsTokenCount":4,"toolUsePromptTokenCount":0,"totalTokenCount":17}}),
        ),
    ] {
        let observation = observe(api_id, body);
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert_eq!(known(&observation, M::TokenOutput), None);
        assert!(
            observation
                .issues()
                .iter()
                .any(|issue| issue.reason == WireIssueReason::ComponentConflict)
        );
    }
}

#[test]
fn usage_only_terminal_frames_replace_cumulative_snapshots_and_regression_is_sticky() {
    for (api_id, frames) in [
        (
            ChannelApiId::ChatCompletions,
            vec![
                json!({"choices":[],"usage":{"prompt_tokens":5,"prompt_tokens_details":{"cached_tokens":1},"completion_tokens":4,"total_tokens":9}}),
                json!({"choices":[],"usage":{"prompt_tokens":5,"prompt_tokens_details":{"cached_tokens":1},"completion_tokens":5,"total_tokens":10}}),
                json!({"choices":[],"usage":{"prompt_tokens":5,"prompt_tokens_details":{"cached_tokens":1},"completion_tokens":4,"total_tokens":9}}),
            ],
        ),
        (
            ChannelApiId::Responses,
            vec![
                json!({"type":"response.completed","response":{"usage":{"input_tokens":5,"input_tokens_details":{"cached_tokens":1},"output_tokens":4,"total_tokens":9}}}),
                json!({"type":"response.completed","response":{"usage":{"input_tokens":5,"input_tokens_details":{"cached_tokens":1},"output_tokens":5,"total_tokens":10}}}),
                json!({"type":"response.completed","response":{"usage":{"input_tokens":5,"input_tokens_details":{"cached_tokens":1},"output_tokens":4,"total_tokens":9}}}),
            ],
        ),
        (
            ChannelApiId::GenerateContent,
            vec![
                json!({"usageMetadata":{"promptTokenCount":5,"cachedContentTokenCount":1,"candidatesTokenCount":4,"thoughtsTokenCount":0,"toolUsePromptTokenCount":0,"totalTokenCount":9}}),
                json!({"usageMetadata":{"promptTokenCount":5,"cachedContentTokenCount":1,"candidatesTokenCount":5,"thoughtsTokenCount":0,"toolUsePromptTokenCount":0,"totalTokenCount":10}}),
                json!({"usageMetadata":{"promptTokenCount":5,"cachedContentTokenCount":1,"candidatesTokenCount":4,"thoughtsTokenCount":0,"toolUsePromptTokenCount":0,"totalTokenCount":9}}),
            ],
        ),
    ] {
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity(api_id)).unwrap();
        for (index, frame) in frames.into_iter().enumerate() {
            assert!(reducer.observe_event(&event(frame)).usage_observed);
            let observation = reducer.take_observation(index == 2).unwrap().unwrap();
            assert_eq!(
                known(&observation, M::TokenOutput),
                if index < 2 {
                    Some(4 + index as i64)
                } else {
                    None
                }
            );
        }
        let final_observation = reducer.take_observation(true).unwrap();
        assert!(final_observation.is_none());
    }
}

#[test]
fn messages_stream_merges_start_and_delta_while_eof_without_usage_is_unknown() {
    let mut reducer =
        WireUsageStreamReducer::new_for_channel_api(&identity(ChannelApiId::Messages)).unwrap();
    reducer.observe_event(&event(json!({"type":"message_start","message":{"usage":{"input_tokens":8,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":0}}})));
    assert!(reducer.take_observation(false).unwrap().is_some());
    for output in [4, 7] {
        reducer.observe_event(&event(
            json!({"type":"message_delta","usage":{"output_tokens":output}}),
        ));
    }
    let final_observation = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(
        final_observation.profile(),
        WireUsageProfile::CliproxyapiMessagesConversation
    );
    assert_eq!(known(&final_observation, M::TokenUncachedInput), Some(8));
    assert_eq!(known(&final_observation, M::TokenCacheWrite), Some(2));
    assert_eq!(known(&final_observation, M::TokenCacheRead), Some(3));
    assert_eq!(known(&final_observation, M::TokenOutput), Some(7));

    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
        ChannelApiId::GenerateContent,
    ] {
        let mut empty = WireUsageStreamReducer::new_for_channel_api(&identity(api_id)).unwrap();
        assert!(empty.take_observation(false).unwrap().is_none());
        let terminal = empty.take_observation(true).unwrap().unwrap();
        assert_eq!(
            terminal.profile(),
            WireUsageProfile::for_channel_api(&identity(api_id)).unwrap()
        );
        assert_eq!(known(&terminal, M::TokenOutput), None);
        assert!(terminal.issues().iter().any(|issue| {
            matches!(
                issue.reason,
                WireIssueReason::ExpectedFieldMissing | WireIssueReason::TerminalUsageNotObserved
            )
        }));
    }
}

#[test]
fn non_stream_content_success_does_not_require_usage_to_be_known() {
    let body = br#"{"id":"chat","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}"#;
    let absent = super::super::observe_channel_generation_usage_bytes(
        body,
        &identity(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap();
    assert!(absent.is_none());
    let required = super::super::observe_channel_generation_usage_bytes(
        body,
        &identity(ChannelApiId::ChatCompletions),
        true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(known(&required, M::TokenOutput), None);
    assert_eq!(
        required.meters().get(M::RequestCount),
        WireValue::known(1, WireEvidenceSource::DerivedExact).unwrap()
    );
}
