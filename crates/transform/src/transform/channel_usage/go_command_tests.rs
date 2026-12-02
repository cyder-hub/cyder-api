use super::*;
use crate::{SseEvent, transform::stream::usage::WireUsageStreamReducer, wire_usage::WireValue};
use cyder_domain::channel::{ChannelApiId as I, ChannelApiIdentity, ChannelType as C};

fn cases() -> [(C, I, WireUsageProfile); 7] {
    [
        (
            C::OpencodeGo,
            I::ChatCompletions,
            WireUsageProfile::OpencodeGoChatConversation,
        ),
        (
            C::OpencodeGo,
            I::Responses,
            WireUsageProfile::OpencodeGoResponsesConversation,
        ),
        (
            C::OpencodeGo,
            I::Messages,
            WireUsageProfile::OpencodeGoMessagesConversation,
        ),
        (
            C::OpencodeGo,
            I::GenerateContent,
            WireUsageProfile::OpencodeGoGeminiConversation,
        ),
        (
            C::CommandCode,
            I::ChatCompletions,
            WireUsageProfile::CommandCodeChatConversation,
        ),
        (
            C::CommandCode,
            I::Responses,
            WireUsageProfile::CommandCodeResponsesConversation,
        ),
        (
            C::CommandCode,
            I::Messages,
            WireUsageProfile::CommandCodeMessagesConversation,
        ),
    ]
}

fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
    match observation.meters().get(meter) {
        WireValue::Known { quantity, .. } => Some(quantity.get()),
        _ => None,
    }
}

#[test]
fn channel_go_command_profiles_are_independent_and_use_ordinary_wire_usage() {
    assert_eq!(WireUsageProfile::ALL.len(), 45);
    for (channel_type, api_id, expected) in cases() {
        let identity = ChannelApiIdentity {
            channel_type,
            api_id,
        };
        let profile = WireUsageProfile::for_channel_api(&identity).unwrap();
        assert_eq!(profile, expected);
        assert_eq!(
            profile.to_string().parse::<WireUsageProfile>().unwrap(),
            profile
        );
        assert_eq!(
            serde_json::from_str::<WireUsageProfile>(&serde_json::to_string(&profile).unwrap())
                .unwrap(),
            profile
        );
        let ordinary = WireUsageProfile::for_request(
            profile.protocol(),
            cyder_domain::enums::RequestOperation::Conversation,
        )
        .unwrap();
        assert_ne!(ordinary, profile);
        for meter in M::ALL {
            assert_eq!(
                profile.is_meter_applicable(meter),
                ordinary.is_meter_applicable(meter),
                "{profile}/{meter:?}"
            );
        }
        for detail in D::ALL {
            assert_eq!(
                profile.is_detail_applicable(detail),
                ordinary.is_detail_applicable(detail)
            );
        }
        let raw: &[u8] = match api_id {
            I::ChatCompletions => br#"{"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens_details":{"reasoning_tokens":1},"cost":999}}"#,
            I::Responses => br#"{"usage":{"input_tokens":10,"output_tokens":4,"total_tokens":14,"input_tokens_details":{"cached_tokens":3},"output_tokens_details":{"reasoning_tokens":1},"cost":999}}"#,
            I::Messages => br#"{"usage":{"input_tokens":7,"cache_read_input_tokens":3,"cache_creation_input_tokens":2,"output_tokens":4,"cost":999}}"#,
            I::GenerateContent => br#"{"usageMetadata":{"promptTokenCount":10,"cachedContentTokenCount":3,"toolUsePromptTokenCount":2,"candidatesTokenCount":3,"thoughtsTokenCount":1,"totalTokenCount":16,"cost":999}}"#,
            _ => unreachable!(),
        };
        let observed = observe_channel_generation_usage_bytes(raw, &identity, true)
            .unwrap()
            .unwrap();
        assert_eq!(observed.profile(), profile);
        assert_eq!(
            known(&observed, M::TokenUncachedInput),
            Some(if api_id == I::GenerateContent { 9 } else { 7 })
        );
        assert_eq!(known(&observed, M::TokenOutput), Some(4));
        assert_eq!(known(&observed, M::TokenCacheRead), Some(3));
        if api_id == I::Messages {
            assert_eq!(known(&observed, M::TokenCacheWrite), Some(2));
        }
    }
}

#[test]
fn channel_go_command_streams_retain_profile_and_duplicate_usage_is_not_trusted() {
    for (channel_type, api_id, profile) in cases() {
        let identity = ChannelApiIdentity {
            channel_type,
            api_id,
        };
        let frames = match api_id {
            I::ChatCompletions => vec![
                r#"{"id":"chat_1","object":"chat.completion.chunk","created":1,"model":"m","choices":[],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7,"prompt_tokens_details":{"cached_tokens":0}}}"#,
            ],
            I::Responses => vec![
                r#"{"type":"response.completed","response":{"usage":{"input_tokens":5,"output_tokens":2,"total_tokens":7,"input_tokens_details":{"cached_tokens":0}}}}"#,
            ],
            I::Messages => vec![
                r#"{"type":"message_start","message":{"usage":{"input_tokens":5,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":0}}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
            ],
            I::GenerateContent => vec![
                r#"{"candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":5,"cachedContentTokenCount":0,"candidatesTokenCount":2,"totalTokenCount":7}}"#,
            ],
            _ => unreachable!(),
        };
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
        for data in frames {
            reducer.observe_event(&SseEvent {
                data: data.into(),
                ..Default::default()
            });
        }
        let observed = reducer.take_observation(true).unwrap().unwrap();
        assert_eq!(observed.profile(), profile);
        assert_eq!(known(&observed, M::TokenUncachedInput), Some(5));
        assert_eq!(known(&observed, M::TokenOutput), Some(2));
        let duplicate: &[u8] = match api_id {
            I::ChatCompletions => br#"{"usage":{"prompt_tokens":5,"prompt_tokens":6,"completion_tokens":2}}"#,
            I::Responses => br#"{"usage":{"input_tokens":5,"input_tokens":6,"output_tokens":2}}"#,
            I::Messages => br#"{"usage":{"input_tokens":5,"input_tokens":6,"output_tokens":2}}"#,
            I::GenerateContent => br#"{"usageMetadata":{"promptTokenCount":5,"promptTokenCount":6,"candidatesTokenCount":2}}"#,
            _ => unreachable!(),
        };
        let observed = observe_channel_generation_usage_bytes(duplicate, &identity, true)
            .unwrap()
            .unwrap();
        assert_eq!(observed.profile(), profile);
        assert_eq!(known(&observed, M::TokenUncachedInput), None);
        assert_eq!(known(&observed, M::TokenOutput), Some(2));
    }
}

#[test]
fn channel_go_command_http_200_error_envelopes_keep_failure_in_all_seven_profiles() {
    use cyder_domain::enums::{DownstreamProtocol as P, UpstreamProtocol as U};
    for (channel_type, api_id, profile) in cases() {
        let identity = ChannelApiIdentity {
            channel_type,
            api_id,
        };
        let native = match profile.protocol() {
            U::Openai => P::Openai,
            U::Responses => P::Responses,
            U::Anthropic => P::Anthropic,
            U::Gemini => P::Gemini,
        };
        for downstream in P::ALL {
            let result = crate::transform::response::transform_result_for_channel_api_bytes(
                &crate::test_transform_context(),
                br#"{"error":{"code":429,"message":"synthetic failure"}}"#,
                &identity,
                downstream,
                None,
            );
            if downstream == native {
                let output = result.unwrap();
                assert_eq!(
                    output.value.application_outcome,
                    crate::ResponseApplicationOutcome::Failed
                );
                assert_eq!(output.value.value["error"]["code"], 429);
            } else {
                assert_eq!(
                    result.unwrap_err().reason_code,
                    cyder_domain::request_evidence::TransformReasonCode::UpstreamApplicationFailed
                );
            }
        }
    }
}
