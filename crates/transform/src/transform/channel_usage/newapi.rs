//! New API public-wire usage. The selected endpoint determines the field
//! table; its internal relay implementation is not an input to the observer.

use super::*;

pub(in crate::transform) fn observe_bytes(
    profile: WireUsageProfile,
    body: &[u8],
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    super::observe_declared_usage_bytes(profile, body, required)
}

pub(in crate::transform) fn observe_value(
    profile: WireUsageProfile,
    body: &Value,
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    super::observe_declared_usage(profile, body, required)
}

pub(in crate::transform) fn observe_utility_bytes(
    profile: WireUsageProfile,
    body: &[u8],
) -> Result<WireUsageObservation, WireUsageError> {
    let mut observation = WireUsageObservation::dispatched(profile);
    let Some(value) = serde_json::from_slice::<Value>(body).ok() else {
        observation.degrade(F::Meter(M::TokenUncachedInput), R::MalformedValue)?;
        return Ok(observation);
    };
    let usage = value.get("usage").and_then(Value::as_object);
    let Some(usage) = usage else {
        observation.degrade(F::Meter(M::TokenUncachedInput), R::ExpectedFieldMissing)?;
        return Ok(observation);
    };
    let raw: Option<ObjectPairs<'_>> = serde_json::from_slice(body).ok();
    let raw_usages = raw
        .as_ref()
        .map(|root| {
            root.0
                .iter()
                .filter(|(key, _)| key == "usage")
                .map(|(_, value)| *value)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let raw_usage: Option<ObjectPairs<'_>> = raw_usages
        .first()
        .and_then(|value| serde_json::from_str(value.get()).ok());
    let duplicated = raw_usages.len() > 1
        || raw_usage.as_ref().is_some_and(|raw| {
            ["prompt_tokens", "input_tokens", "total_tokens"]
                .into_iter()
                .any(|field| raw.0.iter().filter(|(name, _)| name == field).count() > 1)
        });
    let mut input = aliases(
        Q::read(usage.get("prompt_tokens")),
        Q::read(usage.get("input_tokens")),
    );
    if profile == WireUsageProfile::NewApiEmbedding && input == Q::Missing {
        input = Q::read(usage.get("total_tokens"));
    }
    if duplicated {
        input = Q::Invalid(R::ComponentConflict);
    }
    if profile == WireUsageProfile::NewApiEmbedding
        && matches!((input, Q::read(usage.get("total_tokens"))), (Q::Known(input), Q::Known(total)) if input != total)
    {
        input = Q::Invalid(R::ComponentConflict);
    }
    meter(
        &mut observation,
        M::TokenUncachedInput,
        input,
        S::ProviderReported,
    )?;
    Ok(observation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SseEvent;
    use crate::transform::stream::usage::WireUsageStreamReducer;
    use crate::wire_usage::WireValue;
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

    fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
        match observation.meters().get(meter) {
            WireValue::Known { quantity, .. } => Some(quantity.get()),
            _ => None,
        }
    }

    #[test]
    fn r105_r109_newapi_four_profiles_observe_only_selected_public_wire() {
        let value: Value = serde_json::from_slice(include_bytes!(
            "../testdata/r105_r109/newapi-conversation-responses.json"
        ))
        .unwrap();
        for (api_id, key, profile, input, output) in [
            (
                ChannelApiId::ChatCompletions,
                "chat",
                WireUsageProfile::NewApiChatConversation,
                None,
                2,
            ),
            (
                ChannelApiId::Responses,
                "responses",
                WireUsageProfile::NewApiResponsesConversation,
                None,
                2,
            ),
            (
                ChannelApiId::Messages,
                "messages",
                WireUsageProfile::NewApiMessagesConversation,
                Some(5),
                2,
            ),
            (
                ChannelApiId::GenerateContent,
                "gemini",
                WireUsageProfile::NewApiGeminiConversation,
                Some(5),
                2,
            ),
        ] {
            let raw = serde_json::to_vec(&value[key]).unwrap();
            let observation = observe_channel_generation_usage_bytes(
                &raw,
                &ChannelApiIdentity {
                    channel_type: ChannelType::NewApi,
                    api_id,
                },
                true,
            )
            .unwrap()
            .unwrap();
            assert_eq!(observation.profile(), profile);
            assert_eq!(known(&observation, M::TokenUncachedInput), input);
            assert_eq!(known(&observation, M::TokenOutput), Some(output));
        }
    }

    #[test]
    fn r105_r109_newapi_missing_and_conflicting_usage_stays_unknown() {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::NewApi,
            api_id: ChannelApiId::Responses,
        };
        let missing = observe_channel_generation_usage_bytes(br#"{"output":[]}"#, &identity, true)
            .unwrap()
            .unwrap();
        assert_eq!(known(&missing, M::TokenOutput), None);
        let conflict = observe_channel_generation_usage_bytes(
            br#"{"usage":{"input_tokens":4,"output_tokens":8,"total_tokens":7}}"#,
            &identity,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(known(&conflict, M::TokenOutput), None);
        let duplicate = observe_channel_generation_usage_bytes(
            br#"{"usage":{"input_tokens":4,"input_tokens":5,"output_tokens":2}}"#,
            &identity,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(known(&duplicate, M::TokenUncachedInput), None);
    }

    #[test]
    fn r105_r109_newapi_four_stream_usage_profiles_keep_the_selected_wire() {
        for (api_id, profile, frames) in [
            (
                ChannelApiId::ChatCompletions,
                WireUsageProfile::NewApiChatConversation,
                vec![
                    r#"{"id":"chat_1","object":"chat.completion.chunk","created":1,"model":"m","choices":[],"usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}"#,
                ],
            ),
            (
                ChannelApiId::Responses,
                WireUsageProfile::NewApiResponsesConversation,
                vec![
                    r#"{"type":"response.completed","response":{"usage":{"input_tokens":5,"output_tokens":2,"total_tokens":7}}}"#,
                ],
            ),
            (
                ChannelApiId::Messages,
                WireUsageProfile::NewApiMessagesConversation,
                vec![
                    r#"{"type":"message_start","message":{"usage":{"input_tokens":5,"output_tokens":0}}}"#,
                    r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
                ],
            ),
            (
                ChannelApiId::GenerateContent,
                WireUsageProfile::NewApiGeminiConversation,
                vec![
                    r#"{"candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":2,"totalTokenCount":7}}"#,
                ],
            ),
        ] {
            let mut reducer = WireUsageStreamReducer::new_for_channel_api(&ChannelApiIdentity {
                channel_type: ChannelType::NewApi,
                api_id,
            })
            .unwrap();
            for data in frames {
                reducer.observe_event(&SseEvent {
                    data: data.into(),
                    ..Default::default()
                });
            }
            let observation = reducer.take_observation(true).unwrap().unwrap();
            assert_eq!(observation.profile(), profile);
            assert_eq!(known(&observation, M::TokenOutput), Some(2));
        }
    }

    #[test]
    fn r105_r109_newapi_text_utility_usage_never_treats_search_units_as_tokens() {
        let fixture: Value =
            serde_json::from_slice(include_bytes!("../testdata/r105_r109/newapi-utility.json"))
                .unwrap();
        let embedding = observe_utility_bytes(
            WireUsageProfile::NewApiEmbedding,
            &serde_json::to_vec(&fixture["embedding_response"]).unwrap(),
        )
        .unwrap();
        assert_eq!(known(&embedding, M::TokenUncachedInput), Some(4));
        let rerank = observe_utility_bytes(
            WireUsageProfile::NewApiRerank,
            &serde_json::to_vec(&fixture["rerank_response"]).unwrap(),
        )
        .unwrap();
        assert_eq!(known(&rerank, M::TokenUncachedInput), None);
        let units = observe_utility_bytes(
            WireUsageProfile::NewApiRerank,
            br#"{"usage":{"search_units":100,"query_count":1}}"#,
        )
        .unwrap();
        assert_eq!(known(&units, M::TokenUncachedInput), None);
        let duplicate = observe_utility_bytes(
            WireUsageProfile::NewApiEmbedding,
            br#"{"usage":{"prompt_tokens":4,"prompt_tokens":5}}"#,
        )
        .unwrap();
        assert_eq!(known(&duplicate, M::TokenUncachedInput), None);
    }

    #[test]
    fn newapi_gemini_adds_native_thoughts_and_reconciles_total() {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::NewApi,
            api_id: ChannelApiId::GenerateContent,
        };
        let correct = observe_channel_generation_usage_bytes(
            br#"{"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"thoughtsTokenCount":3,"totalTokenCount":18}}"#,
            &identity,
            true,
        ).unwrap().unwrap();
        assert_eq!(known(&correct, M::TokenUncachedInput), Some(10));
        assert_eq!(known(&correct, M::TokenOutput), Some(8));
        let conflicting = observe_channel_generation_usage_bytes(
            br#"{"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"thoughtsTokenCount":3,"totalTokenCount":15}}"#,
            &identity,
            true,
        ).unwrap().unwrap();
        assert_eq!(known(&conflicting, M::TokenOutput), None);
    }
}
