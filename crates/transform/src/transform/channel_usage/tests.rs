use super::*;
use crate::wire_usage::WireValue;
use cyder_domain::channel::{ChannelApiId, ChannelType};
use serde_json::json;

fn observe(api_id: ChannelApiId, usage: Value) -> WireUsageObservation {
    let body = serde_json::to_vec(&json!({"usage":usage})).unwrap();
    observe_channel_generation_usage_bytes(
        &body,
        &ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        },
        true,
    )
    .unwrap()
    .unwrap()
}
fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
    match observation.meters().get(meter) {
        WireValue::Known { quantity, .. } => Some(quantity.get()),
        _ => None,
    }
}
#[test]
fn deepseek_chat_trusts_direct_splits_without_requiring_total_or_adding_reasoning() {
    let observation = observe(
        ChannelApiId::ChatCompletions,
        json!({"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40,"completion_tokens_details":{"reasoning_tokens":32}}),
    );
    assert_eq!(
        observation.profile(),
        WireUsageProfile::DeepseekChatConversation
    );
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&observation, M::TokenCacheRead), Some(60));
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    assert!(observation.issues().is_empty());
    assert_eq!(
        observation.details().get(D::ReasoningOutputTokens),
        crate::wire_usage::WireValue::known(32, S::ProviderReported).unwrap()
    );
    assert_eq!(
        observation.meters().get(M::TokenCacheWrite),
        WireValue::NotApplicable
    );
}
#[test]
fn deepseek_cache_alias_conflict_does_not_choose_one_value_or_invalidate_independent_miss() {
    let observation = observe(
        ChannelApiId::ChatCompletions,
        json!({"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_tokens_details":{"cached_tokens":61},"prompt_cache_miss_tokens":20,"completion_tokens":40}),
    );
    assert_eq!(known(&observation, M::TokenCacheRead), None);
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    assert!(
        observation
            .issues()
            .iter()
            .any(|issue| issue.reason == R::ComponentConflict)
    );
}
#[test]
fn deepseek_responses_preserves_output_with_unknown_input_and_cache_and_no_total() {
    let observation = observe(ChannelApiId::Responses, json!({"output_tokens":40}));
    assert_eq!(
        observation.profile(),
        WireUsageProfile::DeepseekResponsesConversation
    );
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    assert_eq!(known(&observation, M::TokenUncachedInput), None);
    assert_eq!(known(&observation, M::TokenCacheRead), None);
    assert_eq!(
        observation.details().get(D::ReasoningOutputTokens),
        WireValue::Unavailable
    );
}
#[test]
fn deepseek_responses_terminal_snapshot_has_the_same_meter_values_as_nonstream() {
    let usage = json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40,"output_tokens_details":{"reasoning_tokens":32},"total_tokens":120});
    let plain = observe(ChannelApiId::Responses, usage.clone());
    for terminal in [
        "response.completed",
        "response.incomplete",
        "response.failed",
    ] {
        let body =
            serde_json::to_vec(&json!({"type":terminal,"response":{"usage":usage}})).unwrap();
        let stream = observe_channel_generation_usage_bytes(
            &body,
            &ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::Responses,
            },
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plain, stream);
    }
}
#[test]
fn deepseek_malformed_overflow_and_component_conflicts_degrade_only_related_fields() {
    for value in [json!(-1), json!("60"), json!(1.5), json!(u64::MAX)] {
        let observation = observe(
            ChannelApiId::ChatCompletions,
            json!({"prompt_cache_hit_tokens":value,"prompt_cache_miss_tokens":20,"completion_tokens":40}),
        );
        assert_eq!(known(&observation, M::TokenCacheRead), None);
        assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
        assert_eq!(known(&observation, M::TokenOutput), Some(40));
    }
    let observation = observe(
        ChannelApiId::ChatCompletions,
        json!({"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":21,"completion_tokens":40}),
    );
    assert_eq!(known(&observation, M::TokenCacheRead), None);
    assert_eq!(known(&observation, M::TokenUncachedInput), None);
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    let observation = observe(
        ChannelApiId::Responses,
        json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40,"output_tokens_details":{"reasoning_tokens":41}}),
    );
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&observation, M::TokenOutput), None);
}
#[test]
fn deepseek_messages_does_not_adopt_cache_creation_or_reasoning_by_wire_association() {
    let observation = observe(
        ChannelApiId::Messages,
        json!({"input_tokens":20,"cache_read_input_tokens":60,"cache_creation_input_tokens":0,"output_tokens":40}),
    );
    assert_eq!(
        observation.profile(),
        WireUsageProfile::DeepseekMessagesConversation
    );
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&observation, M::TokenCacheRead), Some(60));
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    assert_eq!(
        observation.meters().get(M::TokenCacheWrite),
        WireValue::NotApplicable
    );
    assert_eq!(
        observation.details().get(D::ReasoningOutputTokens),
        WireValue::NotApplicable
    );
}
#[test]
fn channel_usage_requires_an_exact_supported_generation_identity_and_preserves_old_observer() {
    let body=br#"{"usage":{"prompt_tokens":80,"prompt_tokens_details":{"cached_tokens":60},"completion_tokens":40,"total_tokens":120,"completion_tokens_details":{"reasoning_tokens":32}}}"#;
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::OpenaiCompatible,
        api_id: ChannelApiId::ChatCompletions,
    };
    assert_eq!(
        observe_channel_generation_usage_bytes(body, &identity, true).unwrap(),
        super::super::providers::openai::observe_openai_response_usage_bytes(body, true).unwrap()
    );
    assert!(
        observe_channel_generation_usage_bytes(
            body,
            &ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::Embeddings
            },
            true
        )
        .is_err()
    );
    assert!(
        observe_channel_generation_usage_bytes(
            body,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Embeddings
            },
            true
        )
        .is_err()
    );
    assert!(
        observe_channel_generation_usage_bytes(b"invalid", &identity, false)
            .unwrap()
            .is_none()
    );
}

fn event(value: Value) -> crate::SseEvent {
    crate::SseEvent {
        id: None,
        event: value.get("type").and_then(Value::as_str).map(str::to_owned),
        data: value.to_string(),
        retry: None,
    }
}
#[test]
fn frozen_channel_stream_reducers_preserve_native_profiles_and_never_sum_snapshots() {
    use crate::transform::stream::usage::WireUsageStreamReducer;
    for api_id in [ChannelApiId::ChatCompletions, ChannelApiId::Responses] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
        let usage = if api_id == ChannelApiId::ChatCompletions {
            json!({"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40})
        } else {
            json!({"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40})
        };
        let value = if api_id == ChannelApiId::ChatCompletions {
            json!({"choices":[],"usage":usage})
        } else {
            json!({"type":"response.completed","response":{"usage":usage}})
        };
        assert!(reducer.observe_event(&event(value.clone())).usage_observed);
        let first = reducer.take_observation(false).unwrap().unwrap();
        assert!(reducer.observe_event(&event(value)).usage_observed);
        let final_value = reducer.take_observation(true).unwrap().unwrap();
        assert_eq!(first, final_value);
        assert_eq!(known(&final_value, M::TokenOutput), Some(40));
        assert_eq!(
            final_value.profile(),
            WireUsageProfile::for_channel_api(&identity).unwrap()
        );
        assert!(reducer.take_observation(true).unwrap().is_none());
    }
}
#[test]
fn deepseek_messages_stream_keeps_start_input_and_cumulative_output_without_cache_write() {
    use crate::transform::stream::usage::WireUsageStreamReducer;
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    reducer.observe_event(&event(json!({"type":"message_start","message":{"usage":{"input_tokens":20,"cache_read_input_tokens":60,"output_tokens":0}}})));
    let start = reducer.take_observation(false).unwrap().unwrap();
    assert_eq!(known(&start, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&start, M::TokenOutput), Some(0));
    for output in [10, 40] {
        reducer.observe_event(&event(
            json!({"type":"message_delta","usage":{"output_tokens":output}}),
        ));
    }
    let final_value = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(
        final_value.profile(),
        WireUsageProfile::DeepseekMessagesConversation
    );
    assert_eq!(known(&final_value, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&final_value, M::TokenCacheRead), Some(60));
    assert_eq!(known(&final_value, M::TokenOutput), Some(40));
    assert_eq!(
        final_value.meters().get(M::TokenCacheWrite),
        WireValue::NotApplicable
    );
    assert!(final_value.issues().is_empty());
}
#[test]
fn channel_stream_snapshot_regression_and_early_finish_do_not_turn_unknown_into_zero() {
    use crate::transform::stream::usage::WireUsageStreamReducer;
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let mut empty = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    let absent = empty.take_observation(true).unwrap().unwrap();
    assert_eq!(
        absent.profile(),
        WireUsageProfile::DeepseekResponsesConversation
    );
    assert_eq!(known(&absent, M::TokenOutput), None);
    let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    for output in [40, 39] {
        reducer.observe_event(&event(json!({"type":"response.completed","response":{"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":output}}})));
    }
    let observation = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(known(&observation, M::TokenOutput), None);
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
    assert!(
        observation
            .issues()
            .iter()
            .any(|issue| issue.reason == R::SnapshotRegression)
    );
}

#[test]
fn independent_quantities_with_an_overflowing_sum_remain_freezable_without_fabricated_totals() {
    for (api_id, usage) in [
        (
            ChannelApiId::ChatCompletions,
            json!({"prompt_cache_hit_tokens":i64::MAX,"prompt_cache_miss_tokens":1,"completion_tokens":40}),
        ),
        (
            ChannelApiId::Messages,
            json!({"input_tokens":i64::MAX,"cache_read_input_tokens":1,"output_tokens":40}),
        ),
        (
            ChannelApiId::Responses,
            json!({"input_tokens":i64::MAX,"input_tokens_details":{"cached_tokens":0},"output_tokens":1}),
        ),
    ] {
        let observation = observe(api_id, usage);
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert_eq!(known(&observation, M::TokenCacheRead), None);
        assert!(
            observation
                .issues()
                .iter()
                .any(|issue| issue.reason == R::ArithmeticOverflow)
        );
        assert!(!observation.issues().is_empty());
    }
}

#[test]
fn channel_response_content_and_usage_projection_do_not_require_total_or_cache_creation() {
    use cyder_domain::enums::DownstreamProtocol;
    for (api_id, body) in [
        (
            ChannelApiId::ChatCompletions,
            json!({"id":"c-1","object":"chat.completion","created":0,"model":"deepseek-flash","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"hello"}}],"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40}}),
        ),
        (
            ChannelApiId::Responses,
            json!({"id":"r-1","object":"response","created_at":0,"model":"deepseek-flash","status":"completed","output":[{"id":"msg-1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"hello","annotations":[]}]}],"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40}}),
        ),
        (
            ChannelApiId::Messages,
            json!({"id":"m-1","type":"message","role":"assistant","model":"deepseek-flash","content":[{"type":"text","text":"hello"}],"stop_reason":"end_turn","stop_sequence":null,"usage":{"input_tokens":20,"cache_read_input_tokens":60,"output_tokens":40}}),
        ),
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let result = crate::transform_result_for_channel_api(
                &crate::test_transform_context(),
                body.clone(),
                &identity,
                target,
                Some("public-model"),
            )
            .unwrap_or_else(|failure| panic!("{api_id:?}->{target:?}: {failure:?}"));
            let usage = result.value.projection_usage.unwrap();
            assert_eq!(usage.input_tokens, 80);
            assert_eq!(usage.output_tokens, 40);
            assert_eq!(usage.total_tokens, 120);
            assert_eq!(usage.cached_tokens, Some(60));
            assert_eq!(usage.cache_write_tokens, None);
            let delivered = &result.value.value;
            let text = match target {
                DownstreamProtocol::Openai => &delivered["choices"][0]["message"]["content"],
                DownstreamProtocol::Responses => &delivered["output"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["type"] == "message")
                    .unwrap()["content"][0]["text"],
                DownstreamProtocol::Anthropic => &delivered["content"][0]["text"],
                DownstreamProtocol::Gemini => {
                    &delivered["candidates"][0]["content"]["parts"][0]["text"]
                }
            };
            assert_eq!(text, "hello", "{api_id:?}->{target:?}");
            if crate::protocols_share_wire_format(
                target,
                identity
                    .definition()
                    .unwrap()
                    .request_contract
                    .wire_protocol(),
            ) {
                assert_eq!(result.value.value["usage"], body["usage"]);
            }
        }
    }
}

#[test]
fn deepseek_plain_thinking_crosses_protocols_without_inventing_signed_or_encrypted_state() {
    use cyder_domain::enums::DownstreamProtocol;
    let body = json!({"id":"m-1","type":"message","role":"assistant","model":"deepseek-flash","content":[{"type":"thinking","thinking":"plan"},{"type":"text","text":"hello"}],"stop_reason":"end_turn","stop_sequence":null,"usage":{"input_tokens":20,"cache_read_input_tokens":60,"output_tokens":40}});
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let result = crate::transform_result_for_channel_api(
            &crate::test_transform_context(),
            body.clone(),
            &identity,
            target,
            None,
        )
        .unwrap_or_else(|failure| panic!("{target:?}: {failure:?}"));
        let encoded = serde_json::to_string(&result.value.value).unwrap();
        assert!(encoded.contains("plan"));
        if let Some(items) = result.value.value["output"].as_array() {
            for item in items {
                assert!(item.get("encrypted_content").is_none_or(Value::is_null));
            }
        }
        if let Some(blocks) = result.value.value["content"].as_array() {
            for block in blocks {
                assert!(block.get("signature").is_none_or(Value::is_null));
            }
        }
        assert_eq!(result.value.projection_usage.unwrap().output_tokens, 40);
    }
    let mut signed = body.clone();
    signed["content"][0]["signature"] = json!("OPAQUE_STATE_MUST_NOT_BE_RELABELED");
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let failure = crate::transform_result_for_channel_api(
            &crate::test_transform_context(),
            signed.clone(),
            &identity,
            target,
            None,
        )
        .unwrap_err();
        assert_eq!(
            failure.reason_code,
            crate::transform::TransformReasonCode::UnsupportedReasoning
        );
        assert!(!format!("{failure:?}").contains("OPAQUE_STATE_MUST_NOT_BE_RELABELED"));
    }
    let native = crate::transform_result_for_channel_api(
        &crate::test_transform_context(),
        signed.clone(),
        &identity,
        DownstreamProtocol::Anthropic,
        None,
    )
    .unwrap();
    assert_eq!(native.value.value["content"], signed["content"]);
}

#[test]
fn deepseek_anthropic_server_web_search_response_passes_through_same_wire() {
    use cyder_domain::enums::DownstreamProtocol;

    let body = json!({
        "id":"msg-search-1",
        "type":"message",
        "role":"assistant",
        "model":"deepseek-flash",
        "content":[
            {
                "type":"server_tool_use",
                "id":"srvtoolu-search-1",
                "name":"web_search",
                "input":{"query":"DeepSeek Harness DSH agent"}
            },
            {
                "type":"web_search_tool_result",
                "tool_use_id":"srvtoolu-search-1",
                "content":[{
                    "type":"web_search_result",
                    "url":"https://example.com/result",
                    "title":"DeepSeek Harness",
                    "encrypted_content":"opaque-search-result"
                }]
            },
            {"type":"text","text":"Search completed."}
        ],
        "stop_reason":"end_turn",
        "stop_sequence":null,
        "usage":{"input_tokens":20,"cache_read_input_tokens":0,"output_tokens":40}
    });
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };

    let result = crate::transform_result_for_channel_api(
        &crate::test_transform_context(),
        body.clone(),
        &identity,
        DownstreamProtocol::Anthropic,
        None,
    )
    .expect("DeepSeek server-side web search response must remain native");

    assert_eq!(result.value.value, body);
    assert_eq!(result.value.projection_usage.unwrap().output_tokens, 40);
}

#[test]
fn duplicate_wire_usage_keys_are_conflicts_and_do_not_choose_the_last_quantity() {
    for (api_id, body, affected) in [
        (
            ChannelApiId::ChatCompletions,
            r#"{"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40,"completion_tokens":41}}"#,
            M::TokenOutput,
        ),
        (
            ChannelApiId::Responses,
            r#"{"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60,"cached_tokens":61},"output_tokens":40}}"#,
            M::TokenCacheRead,
        ),
        (
            ChannelApiId::Messages,
            r#"{"usage":{"input_tokens":20,"input_tokens":21,"cache_read_input_tokens":60,"output_tokens":40}}"#,
            M::TokenUncachedInput,
        ),
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        let observation = observe_channel_generation_usage_bytes(body.as_bytes(), &identity, true)
            .unwrap()
            .unwrap();
        assert_eq!(known(&observation, affected), None);
        assert!(
            observation
                .issues()
                .iter()
                .any(|issue| issue.reason == R::ComponentConflict)
        );
        if affected != M::TokenOutput {
            assert_eq!(known(&observation, M::TokenOutput), Some(40));
        }
    }
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let duplicate_containers =
        br#"{"usage":{"output_tokens":40},"response":{"usage":{"output_tokens":41}}}"#;
    assert_eq!(
        known(
            &observe_channel_generation_usage_bytes(duplicate_containers, &identity, true)
                .unwrap()
                .unwrap(),
            M::TokenOutput
        ),
        None
    );
    let business_json = br#"{"metadata":{"usage":{"completion_tokens":400,"completion_tokens":401}},"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40}}"#;
    let observation = observe_channel_generation_usage_bytes(business_json, &identity, true)
        .unwrap()
        .unwrap();
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    assert!(observation.issues().is_empty());
}

#[test]
fn deepseek_malformed_native_responses_are_not_success_and_platform_errors_remain_failures() {
    use cyder_domain::enums::DownstreamProtocol;
    for (api_id, target, malformed) in [
        (
            ChannelApiId::ChatCompletions,
            DownstreamProtocol::Openai,
            json!({}),
        ),
        (
            ChannelApiId::Responses,
            DownstreamProtocol::Responses,
            json!({"status":"completed","output":"invalid"}),
        ),
        (
            ChannelApiId::Messages,
            DownstreamProtocol::Anthropic,
            json!({"id":"m-1","type":"message","role":"assistant","model":"deepseek-flash","content":[]}),
        ),
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        assert!(
            crate::transform_result_for_channel_api(
                &crate::test_transform_context(),
                malformed,
                &identity,
                target,
                None
            )
            .is_err()
        );
        let error = json!({"error":{"type":"server_error","message":"safe fixture"}});
        let result = crate::transform_result_for_channel_api(
            &crate::test_transform_context(),
            error.clone(),
            &identity,
            target,
            None,
        )
        .unwrap();
        assert_eq!(
            result.value.application_outcome,
            crate::ResponseApplicationOutcome::Failed
        );
        assert_eq!(result.value.value, error);
        assert!(result.value.projection_usage.is_none());
    }
}

#[test]
fn deepseek_native_apply_patch_response_keeps_raw_input_and_cross_protocol_conversion_is_controlled()
 {
    use cyder_domain::enums::DownstreamProtocol;
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let body = json!({"id":"r-1","object":"response","created_at":0,"status":"completed","model":"deepseek-flash","output":[{"type":"custom_tool_call","id":"ct-1","call_id":"patch-1","name":"apply_patch","input":"*** Begin Patch\n*** End Patch"}],"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40}});
    let native = crate::transform_result_for_channel_api(
        &crate::test_transform_context(),
        body.clone(),
        &identity,
        DownstreamProtocol::Responses,
        None,
    )
    .unwrap();
    assert_eq!(native.value.value, body);
    assert_eq!(
        native.value.application_outcome,
        crate::ResponseApplicationOutcome::Success
    );
    assert_eq!(native.value.projection_usage.unwrap().output_tokens, 40);
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let failure = crate::transform_result_for_channel_api(
            &crate::test_transform_context(),
            body.clone(),
            &identity,
            target,
            None,
        )
        .unwrap_err();
        assert_eq!(
            failure.reason_code,
            crate::transform::TransformReasonCode::UnsupportedContent
        );
    }
    let mut malformed = body;
    malformed["output"][0]["input"] = json!({"patch":"must remain raw string"});
    assert!(
        crate::transform_result_for_channel_api(
            &crate::test_transform_context(),
            malformed,
            &identity,
            DownstreamProtocol::Responses,
            None
        )
        .is_err()
    );
}

#[test]
fn deepseek_chat_and_responses_plain_reasoning_survives_each_target_and_is_not_added_to_output() {
    use cyder_domain::enums::DownstreamProtocol;
    for (api_id, body) in [
        (
            ChannelApiId::ChatCompletions,
            json!({"id":"c-1","object":"chat.completion","created":0,"model":"deepseek-flash","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"hello","reasoning_content":"plan"}}],"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40,"completion_tokens_details":{"reasoning_tokens":32}}}),
        ),
        (
            ChannelApiId::Responses,
            json!({"id":"r-1","object":"response","created_at":0,"status":"completed","model":"deepseek-flash","output":[{"id":"rs-1","type":"reasoning","content":[{"type":"reasoning_text","text":"plan"}]},{"id":"msg-1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"hello","annotations":[]}]}],"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40,"output_tokens_details":{"reasoning_tokens":32}}}),
        ),
    ] {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let result = crate::transform_result_for_channel_api(
                &crate::test_transform_context(),
                body.clone(),
                &identity,
                target,
                None,
            )
            .unwrap_or_else(|failure| panic!("{api_id:?}->{target:?}: {failure:?}"));
            assert!(
                serde_json::to_string(&result.value.value)
                    .unwrap()
                    .contains("plan")
            );
            let usage = result.value.projection_usage.unwrap();
            assert_eq!(usage.output_tokens, 40);
            assert_eq!(usage.reasoning_tokens, Some(32));
            assert_eq!(usage.total_tokens, 120);
        }
    }
}

#[test]
fn deepseek_messages_stream_duplicate_fields_and_overflow_are_freezable() {
    use crate::transform::stream::usage::WireUsageStreamReducer;
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    reducer.observe_event(&crate::SseEvent { data:r#"{"type":"message_start","message":{"usage":{"input_tokens":20,"input_tokens":21,"cache_read_input_tokens":60,"output_tokens":0}}}"#.into(), ..Default::default() });
    reducer.observe_event(&crate::SseEvent {
        data: r#"{"type":"message_delta","usage":{"output_tokens":40}}"#.into(),
        ..Default::default()
    });
    let observation = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(known(&observation, M::TokenUncachedInput), None);
    assert_eq!(known(&observation, M::TokenCacheRead), Some(60));
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    assert!(
        observation
            .issues()
            .iter()
            .any(|issue| issue.reason == R::ComponentConflict)
    );
    assert!(!observation.issues().is_empty());
    let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    reducer.observe_event(&crate::SseEvent { data:json!({"type":"message_start","message":{"usage":{"input_tokens":i64::MAX,"cache_read_input_tokens":1,"output_tokens":0}}}).to_string(), ..Default::default() });
    let observation = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(known(&observation, M::TokenUncachedInput), None);
    assert_eq!(known(&observation, M::TokenCacheRead), None);
    assert_eq!(known(&observation, M::TokenOutput), Some(0));
    assert!(!observation.issues().is_empty());
}

#[test]
fn deepseek_nonstream_original_byte_projection_does_not_adopt_last_duplicate_usage_value() {
    use cyder_domain::enums::DownstreamProtocol;
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let body=br#"{"id":"c-1","object":"chat.completion","created":0,"model":"deepseek-flash","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"hello"}}],"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40,"completion_tokens":41}}"#;
    for target in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let result = crate::transform_result_for_channel_api_bytes(
            &crate::test_transform_context(),
            body,
            &identity,
            target,
            None,
        )
        .unwrap();
        assert!(result.value.projection_usage.is_none(), "{target:?}");
        assert!(result.summary.facts.iter().any(|fact| fact.semantic_unit
            == crate::transform::TransformSemanticUnit::Usage
            && fact.reason_code == crate::transform::TransformReasonCode::UsageComponentConflict));
        assert!(
            serde_json::to_string(&result.value.value)
                .unwrap()
                .contains("hello")
        );
        if target != DownstreamProtocol::Openai {
            assert!(result.value.value["usage"].is_null());
        }
    }
}

#[test]
fn duplicate_cache_input_does_not_produce_a_trusted_derived_uncached_quantity() {
    let identity = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let raw=br#"{"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_hit_tokens":61,"completion_tokens":40}}"#;
    let observation = observe_channel_generation_usage_bytes(raw, &identity, true)
        .unwrap()
        .unwrap();
    assert_eq!(known(&observation, M::TokenUncachedInput), None);
    assert_eq!(known(&observation, M::TokenCacheRead), None);
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
    let raw=br#"{"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_hit_tokens":61,"prompt_cache_miss_tokens":20,"completion_tokens":40}}"#;
    let observation = observe_channel_generation_usage_bytes(raw, &identity, true)
        .unwrap()
        .unwrap();
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(20));
    assert_eq!(known(&observation, M::TokenCacheRead), None);
    assert_eq!(known(&observation, M::TokenOutput), Some(40));
}

#[test]
fn deepseek_nonstream_function_ids_and_business_arguments_are_preserved_for_each_target() {
    use cyder_domain::enums::DownstreamProtocol;
    let args = json!({"k":1,"metadata":{"type":"thinking","signature":"business value","usage":{"output_tokens":999}}});
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let calls:Vec<_>=(1..=2).map(|index|match api_id {
            ChannelApiId::ChatCompletions =>json!({"id":format!("call-{index}"),"type":"function","function":{"name":"lookup","arguments":args.to_string()}}),
            ChannelApiId::Responses =>json!({"id":format!("fc-{index}"),"type":"function_call","call_id":format!("call-{index}"),"name":"lookup","arguments":args.to_string(),"status":"completed"}),
            _=>json!({"type":"tool_use","id":format!("call-{index}"),"name":"lookup","input":args}),
        }).collect();
        let body = match api_id {
            ChannelApiId::ChatCompletions => {
                json!({"id":"c-1","object":"chat.completion","created":0,"model":"deepseek-flash","choices":[{"index":0,"finish_reason":"tool_calls","message":{"role":"assistant","content":null,"reasoning_content":"plan","tool_calls":calls}}],"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":60,"prompt_cache_miss_tokens":20,"completion_tokens":40}})
            }
            ChannelApiId::Responses => {
                json!({"id":"r-1","object":"response","created_at":0,"status":"completed","model":"deepseek-flash","output":calls,"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":60},"output_tokens":40}})
            }
            _ => {
                json!({"id":"m-1","type":"message","role":"assistant","model":"deepseek-flash","content":calls,"stop_reason":"tool_use","usage":{"input_tokens":20,"cache_read_input_tokens":60,"output_tokens":40}})
            }
        };
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let result = crate::transform_result_for_channel_api_bytes(
                &crate::test_transform_context(),
                &serde_json::to_vec(&body).unwrap(),
                &identity,
                target,
                None,
            )
            .unwrap_or_else(|failure| panic!("{api_id:?}->{target:?}: {failure:?}"));
            let delivered = &result.value.value;
            let mut actual = std::collections::BTreeMap::new();
            match target {
                DownstreamProtocol::Openai => {
                    for call in delivered["choices"][0]["message"]["tool_calls"]
                        .as_array()
                        .unwrap()
                    {
                        actual.insert(
                            call["id"].as_str().unwrap().to_owned(),
                            serde_json::from_str::<Value>(
                                call["function"]["arguments"].as_str().unwrap(),
                            )
                            .unwrap(),
                        );
                    }
                }
                DownstreamProtocol::Responses => {
                    for call in delivered["output"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|item| item["type"] == "function_call")
                    {
                        actual.insert(
                            call["call_id"].as_str().unwrap().to_owned(),
                            serde_json::from_str::<Value>(call["arguments"].as_str().unwrap())
                                .unwrap(),
                        );
                    }
                }
                DownstreamProtocol::Anthropic => {
                    for call in delivered["content"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|item| item["type"] == "tool_use")
                    {
                        actual.insert(
                            call["id"].as_str().unwrap().to_owned(),
                            call["input"].clone(),
                        );
                    }
                }
                DownstreamProtocol::Gemini => {
                    for part in delivered["candidates"][0]["content"]["parts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|part| part.get("functionCall").is_some())
                    {
                        let call = &part["functionCall"];
                        actual.insert(
                            call["id"].as_str().unwrap().to_owned(),
                            call["args"].clone(),
                        );
                    }
                }
            }
            assert_eq!(
                actual,
                [
                    ("call-1".to_owned(), args.clone()),
                    ("call-2".to_owned(), args.clone())
                ]
                .into_iter()
                .collect(),
                "{api_id:?}->{target:?}"
            );
            assert_eq!(result.value.projection_usage.unwrap().output_tokens, 40);
        }
    }
}
