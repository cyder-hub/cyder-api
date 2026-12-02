use super::*;
use crate::SseEvent;
use crate::transform::stream::usage::WireUsageStreamReducer;
use crate::wire_usage::WireValue;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use serde_json::json;

fn identity(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Siliconflow,
        api_id,
    }
}

fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
    match observation.meters().get(meter) {
        WireValue::Known { quantity, .. } => Some(quantity.get()),
        _ => None,
    }
}

fn issue(observation: &WireUsageObservation, reason: R, field: F) -> bool {
    observation
        .issues()
        .iter()
        .any(|issue| issue.reason == reason && issue.affected_fields.contains(field))
}

fn event(value: serde_json::Value) -> SseEvent {
    SseEvent {
        event: value.get("type").and_then(Value::as_str).map(str::to_owned),
        data: value.to_string(),
        ..Default::default()
    }
}

#[test]
fn profiles_are_owned_by_all_five_siliconflow_api_contracts() {
    for (api_id, profile, operation) in [
        (
            ChannelApiId::ChatCompletions,
            WireUsageProfile::SiliconflowChatConversation,
            crate::wire_usage::WireUsageOperation::Conversation,
        ),
        (
            ChannelApiId::Messages,
            WireUsageProfile::SiliconflowMessagesConversation,
            crate::wire_usage::WireUsageOperation::Conversation,
        ),
        (
            ChannelApiId::Embeddings,
            WireUsageProfile::SiliconflowEmbedding,
            crate::wire_usage::WireUsageOperation::Embedding,
        ),
        (
            ChannelApiId::Rerank,
            WireUsageProfile::SiliconflowRerank,
            crate::wire_usage::WireUsageOperation::Rerank,
        ),
        (
            ChannelApiId::ImagesGenerations,
            WireUsageProfile::SiliconflowImages,
            crate::wire_usage::WireUsageOperation::Images,
        ),
    ] {
        let selected = WireUsageProfile::for_channel_api(&identity(api_id)).unwrap();
        assert_eq!(selected, profile);
        assert_eq!(selected.operation(), operation);
        assert_eq!(selected, selected.as_str().parse().unwrap());
    }
}

#[test]
fn chat_fixture_reconciles_cache_aliases_without_double_counting_reasoning() {
    let body = include_bytes!(
        "../../testdata/cliproxy_siliconflow_sources/siliconflow-chat-response.json"
    );
    let observation =
        observe_generation_bytes(WireUsageProfile::SiliconflowChatConversation, body, true)
            .unwrap()
            .unwrap();
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(10));
    assert_eq!(known(&observation, M::TokenCacheRead), Some(5));
    assert_eq!(known(&observation, M::TokenOutput), Some(20));
    assert_eq!(
        observation.details().get(D::ReasoningOutputTokens),
        WireValue::known(12, S::ProviderReported).unwrap()
    );
    assert!(observation.issues().is_empty());
}

#[test]
fn chat_alias_component_and_total_conflicts_only_degrade_owned_quantities() {
    let alias = br#"{"usage":{"prompt_tokens":15,"prompt_tokens_details":{"cached_tokens":5},"prompt_cache_hit_tokens":6,"prompt_cache_miss_tokens":10,"completion_tokens":20,"total_tokens":35}}"#;
    let observed =
        observe_generation_bytes(WireUsageProfile::SiliconflowChatConversation, alias, true)
            .unwrap()
            .unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), Some(10));
    assert_eq!(known(&observed, M::TokenCacheRead), None);
    assert_eq!(known(&observed, M::TokenOutput), Some(20));
    assert!(issue(
        &observed,
        R::ComponentConflict,
        F::Meter(M::TokenCacheRead)
    ));

    let total = br#"{"usage":{"prompt_tokens":15,"prompt_cache_hit_tokens":5,"prompt_cache_miss_tokens":10,"completion_tokens":20,"total_tokens":34}}"#;
    let observed =
        observe_generation_bytes(WireUsageProfile::SiliconflowChatConversation, total, true)
            .unwrap()
            .unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), None);
    assert_eq!(known(&observed, M::TokenOutput), None);
}

#[test]
fn chat_missing_malformed_overflow_and_literal_duplicates_never_become_zero() {
    for body in [
        br#"{}"#.as_slice(),
        br#"{"usage":{"prompt_tokens":null,"completion_tokens":2}}"#,
        br#"{"usage":{"prompt_tokens":-1,"completion_tokens":2}}"#,
        br#"{"usage":{"prompt_tokens":18446744073709551615,"completion_tokens":2}}"#,
    ] {
        let observed =
            observe_generation_bytes(WireUsageProfile::SiliconflowChatConversation, body, true)
                .unwrap()
                .unwrap();
        assert_eq!(known(&observed, M::TokenUncachedInput), None);
        assert!(!observed.issues().is_empty());
    }
    let duplicate = br#"{"usage":{"prompt_tokens":15,"prompt_cache_hit_tokens":5,"prompt_cache_miss_tokens":10,"completion_tokens":20,"completion_tokens":21}}"#;
    let observed = observe_generation_bytes(
        WireUsageProfile::SiliconflowChatConversation,
        duplicate,
        true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), Some(10));
    assert_eq!(known(&observed, M::TokenOutput), None);
    assert!(issue(
        &observed,
        R::ComponentConflict,
        F::Meter(M::TokenOutput)
    ));
}

#[test]
fn messages_fixture_preserves_four_disjoint_platform_partitions() {
    let body = include_bytes!(
        "../../testdata/cliproxy_siliconflow_sources/siliconflow-messages-response.json"
    );
    let observation = observe_generation_bytes(
        WireUsageProfile::SiliconflowMessagesConversation,
        body,
        true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(13));
    assert_eq!(known(&observation, M::TokenCacheWrite), Some(2));
    assert_eq!(known(&observation, M::TokenCacheRead), Some(4));
    assert_eq!(known(&observation, M::TokenOutput), Some(9));
    assert!(observation.issues().is_empty());
}

#[test]
fn embedding_requires_prompt_tokens_and_uses_total_only_as_a_cross_check() {
    let body = include_bytes!(
        "../../testdata/cliproxy_siliconflow_sources/siliconflow-embeddings-response.json"
    );
    let observed = observe_utility_bytes(WireUsageProfile::SiliconflowEmbedding, body).unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), Some(8));
    for body in [
        br#"{"usage":{"total_tokens":8}}"#.as_slice(),
        br#"{"usage":{"prompt_tokens":8,"total_tokens":9}}"#,
        br#"{"usage":{"prompt_tokens":8,"prompt_tokens":9,"total_tokens":8}}"#,
    ] {
        let observed = observe_utility_bytes(WireUsageProfile::SiliconflowEmbedding, body).unwrap();
        assert_eq!(known(&observed, M::TokenUncachedInput), None);
        assert!(!observed.issues().is_empty());
    }
}

#[test]
fn rerank_trusts_only_meta_tokens_input_and_ignores_billed_units() {
    let body = include_bytes!(
        "../../testdata/cliproxy_siliconflow_sources/siliconflow-rerank-response.json"
    );
    let observed = observe_utility_bytes(WireUsageProfile::SiliconflowRerank, body).unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), Some(150));
    assert_eq!(known(&observed, M::TokenOutput), None);
    assert!(observed.issues().is_empty());

    let billed_only = br#"{"meta":{"billed_units":{"input_tokens":150,"search_units":1}}}"#;
    let observed = observe_utility_bytes(WireUsageProfile::SiliconflowRerank, billed_only).unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), None);
}

#[test]
fn utility_malformed_overflow_and_duplicate_paths_degrade_only_input() {
    for (profile, body) in [
        (
            WireUsageProfile::SiliconflowEmbedding,
            br#"{"usage":{"prompt_tokens":1.5}}"#.as_slice(),
        ),
        (
            WireUsageProfile::SiliconflowRerank,
            br#"{"meta":{"tokens":{"input_tokens":18446744073709551615}}}"#,
        ),
        (
            WireUsageProfile::SiliconflowRerank,
            br#"{"meta":{"tokens":{"input_tokens":7,"input_tokens":8}}}"#,
        ),
    ] {
        let observed = observe_utility_bytes(profile, body).unwrap();
        assert_eq!(known(&observed, M::TokenUncachedInput), None);
        assert!(!observed.issues().is_empty());
    }
}

#[test]
fn images_count_only_valid_finals_and_never_seed_or_timings() {
    let body = include_bytes!(
        "../../testdata/cliproxy_siliconflow_sources/siliconflow-images-response.json"
    );
    let observed = observe_images_bytes(body).unwrap();
    assert_eq!(known(&observed, M::ImageOutputCount), Some(2));
    assert_eq!(known(&observed, M::TokenUncachedInput), None);
    assert_eq!(observed.profile(), WireUsageProfile::SiliconflowImages);

    for body in [
        br#"{"images":[],"seed":2,"timings":{"inference":4}}"#.as_slice(),
        br#"{"images":[{"url":"https://x.invalid/a"}],"images":[{"url":"https://x.invalid/b"}]}"#,
    ] {
        let observed = observe_images_bytes(body).unwrap();
        assert_eq!(known(&observed, M::ImageOutputCount), None);
        assert!(!observed.issues().is_empty());
    }
}

#[test]
fn chat_stream_usage_only_terminal_is_absolute_and_regression_is_sticky() {
    let mut reducer =
        WireUsageStreamReducer::new_for_channel_api(&identity(ChannelApiId::ChatCompletions))
            .unwrap();
    for output in [20, 19] {
        assert!(
            reducer
                .observe_event(&event(json!({
                    "choices":[],
                    "usage":{
                        "prompt_tokens":15,
                        "prompt_cache_hit_tokens":5,
                        "prompt_cache_miss_tokens":10,
                        "completion_tokens":output,
                        "total_tokens":15+output
                    }
                })))
                .usage_observed
        );
    }
    let observed = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), Some(10));
    assert_eq!(known(&observed, M::TokenOutput), None);
    assert!(issue(
        &observed,
        R::SnapshotRegression,
        F::Meter(M::TokenOutput)
    ));
}

#[test]
fn messages_stream_and_missing_terminal_preserve_unknowns() {
    let mut reducer =
        WireUsageStreamReducer::new_for_channel_api(&identity(ChannelApiId::Messages)).unwrap();
    reducer.observe_event(&event(json!({
        "type":"message_start",
        "message":{"usage":{"input_tokens":13,"cache_creation_input_tokens":2,"cache_read_input_tokens":4,"output_tokens":0}}
    })));
    for output in [4, 9] {
        reducer.observe_event(&event(json!({
            "type":"message_delta",
            "usage":{"output_tokens":output}
        })));
    }
    let observed = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), Some(13));
    assert_eq!(known(&observed, M::TokenOutput), Some(9));

    let mut interrupted =
        WireUsageStreamReducer::new_for_channel_api(&identity(ChannelApiId::Messages)).unwrap();
    let observed = interrupted.take_observation(true).unwrap().unwrap();
    assert_eq!(known(&observed, M::TokenUncachedInput), None);
    assert_eq!(known(&observed, M::TokenOutput), None);
    assert!(issue(
        &observed,
        R::ExpectedFieldMissing,
        F::Meter(M::TokenOutput)
    ));
}

#[test]
fn actual_chat_stream_transformer_accepts_usage_only_terminal_and_done() {
    let mut transformer = crate::StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &identity(ChannelApiId::ChatCompletions),
        cyder_domain::enums::DownstreamProtocol::Openai,
        None,
    )
    .unwrap();
    for value in [
        json!({"id":"c-1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"reasoning_content":"think"},"finish_reason":null}]}),
        json!({"id":"c-1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"answer"},"finish_reason":"stop"}]}),
        json!({"id":"c-1","object":"chat.completion.chunk","choices":[],"usage":{"prompt_tokens":15,"completion_tokens":20,"total_tokens":35,"prompt_cache_hit_tokens":5,"prompt_cache_miss_tokens":10}}),
    ] {
        transformer
            .transform_event(event(value))
            .unwrap_or_else(|failure| panic!("{failure:?}"));
    }
    transformer
        .transform_event(SseEvent {
            data: "[DONE]".into(),
            ..Default::default()
        })
        .unwrap();
    transformer.validate_source_termination().unwrap();
}
