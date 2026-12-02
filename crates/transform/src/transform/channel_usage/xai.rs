//! xAI raw usage. Chat `completion_tokens` is visible output in the published
//! example and cannot be treated as a reasoning-inclusive output meter.

use super::*;

pub(in crate::transform) fn observe_bytes(
    profile: WireUsageProfile,
    body: &[u8],
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    let value = match serde_json::from_slice::<Value>(body) {
        Ok(value) => value,
        Err(_) if !required => return Ok(None),
        Err(_) => return Ok(Some(degraded(profile, R::MalformedValue)?)),
    };
    let conflicts = duplicate_fields(profile, body);
    let usage = match (value.get("usage"), value.pointer("/response/usage")) {
        (Some(usage), Some(nested)) if !usage.is_null() && !nested.is_null() => {
            return Ok(Some(degraded(profile, R::ComponentConflict)?));
        }
        (Some(usage), _) if !usage.is_null() => Some(usage),
        (_, Some(usage))
            if !usage.is_null() && profile == WireUsageProfile::XaiResponsesConversation =>
        {
            Some(usage)
        }
        _ => None,
    };
    let Some(usage) = usage else {
        return if required {
            Ok(Some(degraded(profile, R::ExpectedFieldMissing)?))
        } else {
            Ok(None)
        };
    };
    if !usage.is_object() {
        return Ok(Some(degraded(profile, R::MalformedValue)?));
    }
    let mut observation = WireUsageObservation::dispatched(profile);
    let trusted = |field: F, quantity: Q| {
        if conflicts.contains(&field) {
            Q::Invalid(R::ComponentConflict)
        } else {
            quantity
        }
    };
    let (input, cached, visible_or_output, reasoning) = match profile {
        WireUsageProfile::XaiChatConversation => (
            aliases(
                Q::read(usage.get("prompt_tokens")),
                Q::read(usage.get("input_tokens")),
            ),
            nested(usage, "prompt_tokens_details", "cached_tokens"),
            aliases(
                Q::read(usage.get("completion_tokens")),
                Q::read(usage.get("output_tokens")),
            ),
            nested(usage, "completion_tokens_details", "reasoning_tokens"),
        ),
        WireUsageProfile::XaiResponsesConversation => (
            aliases(
                Q::read(usage.get("input_tokens")),
                Q::read(usage.get("prompt_tokens")),
            ),
            nested(usage, "input_tokens_details", "cached_tokens"),
            aliases(
                Q::read(usage.get("output_tokens")),
                Q::read(usage.get("completion_tokens")),
            ),
            nested(usage, "output_tokens_details", "reasoning_tokens"),
        ),
        _ => {
            return Err(WireUsageError::ProducerProfileMismatch {
                expected: WireUsageProfile::XaiChatConversation,
                observed: profile,
            });
        }
    };
    let input = trusted(F::Meter(M::TokenUncachedInput), input);
    let cached = trusted(F::Meter(M::TokenCacheRead), cached);
    let reasoning = trusted(F::Detail(D::ReasoningOutputTokens), reasoning);
    meter(
        &mut observation,
        M::TokenCacheRead,
        cached,
        S::ProviderReported,
    )?;
    meter(
        &mut observation,
        M::TokenUncachedInput,
        split(input, cached),
        S::DerivedExact,
    )?;
    if matches!((input, cached), (Q::Known(input), Q::Known(cached)) if cached > input) {
        degrade(
            &mut observation,
            [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
            R::ComponentConflict,
        )?;
    }
    match reasoning {
        Q::Known(value) => {
            observation.observe_detail(D::ReasoningOutputTokens, value, S::ProviderReported)?
        }
        Q::Invalid(reason) => observation.degrade(F::Detail(D::ReasoningOutputTokens), reason)?,
        Q::Missing => {}
    }
    let total = Q::read(usage.get("total_tokens"));
    let output = if profile == WireUsageProfile::XaiChatConversation {
        // A visible completion and a reasoning detail do not prove whether
        // the latter is inside or outside the billable output meter.
        match (input, visible_or_output, total, reasoning) {
            (Q::Known(input), Q::Known(visible), Q::Known(total), Q::Known(0))
                if input.checked_add(visible) == Some(total) =>
            {
                Q::Known(visible)
            }
            (Q::Known(input), Q::Known(visible), Q::Known(total), Q::Missing)
                if input.checked_add(visible) == Some(total) =>
            {
                Q::Known(visible)
            }
            (Q::Invalid(reason), _, _, _) | (_, Q::Invalid(reason), _, _) => Q::Invalid(reason),
            _ => Q::Missing,
        }
    } else {
        visible_or_output
    };
    let output = trusted(F::Meter(M::TokenOutput), output);
    meter(
        &mut observation,
        M::TokenOutput,
        output,
        S::ProviderReported,
    )?;
    if profile == WireUsageProfile::XaiResponsesConversation {
        if matches!((output, reasoning), (Q::Known(output), Q::Known(reasoning)) if reasoning > output)
        {
            degrade(
                &mut observation,
                [
                    F::Meter(M::TokenOutput),
                    F::Detail(D::ReasoningOutputTokens),
                ],
                R::ComponentConflict,
            )?;
        }
        if let (Q::Known(input), Q::Known(output), Q::Known(total)) = (input, output, total) {
            if input.checked_add(output) != Some(total) {
                degrade(
                    &mut observation,
                    [F::Meter(M::TokenOutput)],
                    R::ComponentConflict,
                )?;
            }
        }
    }
    if !conflicts.is_empty() {
        degrade(&mut observation, conflicts, R::ComponentConflict)?;
    }
    Ok(Some(observation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SseEvent;
    use crate::transform::stream::usage::WireUsageStreamReducer;
    use crate::wire_usage::WireValue;
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

    fn observe(api_id: ChannelApiId, raw: &[u8], required: bool) -> Option<WireUsageObservation> {
        observe_channel_generation_usage_bytes(
            raw,
            &ChannelApiIdentity {
                channel_type: ChannelType::Xai,
                api_id,
            },
            required,
        )
        .unwrap()
    }

    fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
        match observation.meters().get(meter) {
            WireValue::Known { quantity, .. } => Some(quantity.get()),
            _ => None,
        }
    }

    #[test]
    fn xai_raw_usage_keeps_chat_visible_and_reasoning_separate() {
        let chat = include_bytes!("../testdata/xai_newapi_sources/xai-chat-response.json");
        let observation = observe(ChannelApiId::ChatCompletions, chat, true).unwrap();
        assert_eq!(observation.profile(), WireUsageProfile::XaiChatConversation);
        assert_eq!(known(&observation, M::TokenUncachedInput), Some(26));
        assert_eq!(known(&observation, M::TokenCacheRead), Some(6));
        assert_eq!(known(&observation, M::TokenOutput), None);
        assert!(
            matches!(observation.details().get(D::ReasoningOutputTokens), WireValue::Known { quantity, .. } if quantity.get() == 94)
        );

        let responses =
            include_bytes!("../testdata/xai_newapi_sources/xai-responses-response.json");
        let observation = observe(ChannelApiId::Responses, responses, true).unwrap();
        assert_eq!(
            observation.profile(),
            WireUsageProfile::XaiResponsesConversation
        );
        assert_eq!(known(&observation, M::TokenUncachedInput), Some(16));
        assert_eq!(known(&observation, M::TokenCacheRead), Some(4));
        assert_eq!(known(&observation, M::TokenOutput), Some(30));
        assert!(
            matches!(observation.details().get(D::ReasoningOutputTokens), WireValue::Known { quantity, .. } if quantity.get() == 12)
        );
    }

    #[test]
    fn xai_usage_conflicts_and_missing_values_never_become_zero() {
        let duplicate = br#"{"usage":{"prompt_tokens":4,"prompt_tokens":5,"completion_tokens":2}}"#;
        let observation = observe(ChannelApiId::ChatCompletions, duplicate, true).unwrap();
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert!(
            observation
                .issues()
                .iter()
                .any(|issue| issue.reason == R::ComponentConflict)
        );

        let aliases = br#"{"usage":{"prompt_tokens":12,"input_tokens":13,"prompt_tokens_details":{"cached_tokens":2}}}"#;
        let observation = observe(ChannelApiId::ChatCompletions, aliases, true).unwrap();
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert_eq!(known(&observation, M::TokenCacheRead), Some(2));

        let negative = br#"{"usage":{"input_tokens":-1,"output_tokens":2}}"#;
        let observation = observe(ChannelApiId::Responses, negative, true).unwrap();
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert_eq!(known(&observation, M::TokenOutput), Some(2));

        assert!(observe(ChannelApiId::Responses, br#"{"output":[]}"#, false).is_none());
        let missing = observe(ChannelApiId::Responses, br#"{"output":[]}"#, true).unwrap();
        assert_eq!(known(&missing, M::TokenOutput), None);
    }

    #[test]
    fn xai_stream_terminal_usage_is_observed_once() {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Xai,
            api_id: ChannelApiId::ChatCompletions,
        };
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
        let raw = include_str!("../testdata/xai_newapi_sources/xai-chat-stream.sse");
        let mut observed_frames = 0;
        for frame in raw
            .split("\n\n")
            .filter(|frame| frame.starts_with("data: "))
        {
            let data = frame.strip_prefix("data: ").unwrap().trim();
            if reducer
                .observe_event(&SseEvent {
                    data: data.into(),
                    ..Default::default()
                })
                .usage_observed
            {
                observed_frames += 1;
            }
        }
        assert_eq!(observed_frames, 1);
        let observation = reducer.take_observation(true).unwrap().unwrap();
        assert_eq!(known(&observation, M::TokenUncachedInput), None);
        assert_eq!(known(&observation, M::TokenOutput), None);
        assert!(
            matches!(observation.details().get(D::ReasoningOutputTokens), WireValue::Known { quantity, .. } if quantity.get() == 4)
        );
        assert!(reducer.take_observation(true).unwrap().is_none());
    }
}
