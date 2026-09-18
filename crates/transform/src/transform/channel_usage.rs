//! Original-response usage selected by frozen channel/API identity.
//! Historical wire observers retain their original producer semantics.
use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::usage::{
    UsageDetail as D, UsageEvidenceSource as S, UsageField as F, UsageIssueReason as R,
    UsageMeter as M, UsageObservation,
};
use cyder_domain::usage::{
    UsageDomainError, UsageOperation, UsageProducerProfile, UsageProfileError,
};
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ChannelUsageError {
    #[error(transparent)]
    Profile(#[from] UsageProfileError),
    #[error(transparent)]
    Domain(#[from] UsageDomainError),
    #[error("input image count overflow")]
    ImageCountOverflow,
    #[error("invalid ClinePass non-stream response envelope")]
    ClinepassNonStreamEnvelope,
}

pub fn observe_channel_generation_usage_bytes(
    body: &[u8],
    channel_api: &ChannelApiIdentity,
    required: bool,
) -> Result<Option<UsageObservation>, ChannelUsageError> {
    let profile = UsageProducerProfile::for_channel_api(channel_api)?;
    if profile.operation() != UsageOperation::Generation {
        return Err(UsageProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into());
    }
    match profile {
        UsageProducerProfile::DeepseekChatGeneration
        | UsageProducerProfile::DeepseekResponsesGeneration
        | UsageProducerProfile::DeepseekMessagesGeneration
        | UsageProducerProfile::ClinepassChatGeneration => {
            Ok(observe_declared_usage_bytes(profile, body, required)?)
        }
        UsageProducerProfile::OpenAiGeneration => {
            Ok(super::providers::openai::observe_openai_response_usage_bytes(body, required)?)
        }
        UsageProducerProfile::ResponsesGeneration => Ok(
            super::providers::responses::observe_responses_usage_bytes(body, required)?,
        ),
        UsageProducerProfile::AnthropicGeneration => Ok(
            super::providers::anthropic::observe_anthropic_response_usage_bytes(body, required)?,
        ),
        UsageProducerProfile::GeminiGeneration => Ok(
            super::providers::gemini::observe_gemini_usage_bytes(body, required)?,
        ),
        _ => Err(UsageProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into()),
    }
}

/// Original non-stream bytes, including a ClinePass success/data envelope.
/// Streaming chunks use `observe_channel_generation_usage_bytes` directly.
pub fn observe_channel_non_stream_generation_usage_bytes(
    body: &[u8],
    channel_api: &ChannelApiIdentity,
    required: bool,
) -> Result<Option<UsageObservation>, ChannelUsageError> {
    let content = if channel_api.channel_type == cyder_domain::channel::ChannelType::Clinepass {
        super::clinepass_response::usage_body_bytes(body)
            .map_err(|_| ChannelUsageError::ClinepassNonStreamEnvelope)?
    } else {
        body
    };
    observe_channel_generation_usage_bytes(content, channel_api, required)
}

// Read only code-owned usage paths. Unknown content, tool arguments and provider
// metadata stay opaque, including objects with business-level duplicate keys.
pub(super) struct ObjectPairs<'a>(pub(super) Vec<(String, &'a serde_json::value::RawValue)>);
impl<'de> serde::Deserialize<'de> for ObjectPairs<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PairsVisitor;
        impl<'de> serde::de::Visitor<'de> for PairsVisitor {
            type Value = ObjectPairs<'de>;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut pairs = Vec::new();
                while let Some(pair) =
                    map.next_entry::<String, &'de serde_json::value::RawValue>()?
                {
                    pairs.push(pair);
                }
                Ok(ObjectPairs(pairs))
            }
        }
        deserializer.deserialize_map(PairsVisitor)
    }
}
pub(in crate::transform) fn duplicate_fields(profile: UsageProducerProfile, raw: &[u8]) -> Vec<F> {
    fn pairs(raw: &[u8]) -> Option<ObjectPairs<'_>> {
        serde_json::from_slice(raw).ok()
    }
    fn values<'a>(pairs: &'a ObjectPairs<'a>, key: &str) -> Vec<&'a serde_json::value::RawValue> {
        pairs
            .0
            .iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| *value)
            .collect()
    }
    let Some(root) = pairs(raw) else {
        return Vec::new();
    };
    let mut usages = values(&root, "usage");
    let responses = values(&root, "response");
    let mut fields = Vec::new();
    if profile == UsageProducerProfile::DeepseekResponsesGeneration && responses.len() > 1 {
        return tokens(profile);
    }
    let nested = responses
        .first()
        .and_then(|response| pairs(response.get().as_bytes()));
    if profile == UsageProducerProfile::DeepseekResponsesGeneration {
        if let Some(response) = nested.as_ref() {
            usages.extend(values(response, "usage"));
        }
    }
    let messages = values(&root, "message");
    let deltas = values(&root, "delta");
    let message = messages
        .first()
        .and_then(|message| pairs(message.get().as_bytes()));
    let delta = deltas
        .first()
        .and_then(|delta| pairs(delta.get().as_bytes()));
    if profile == UsageProducerProfile::DeepseekMessagesGeneration {
        if messages.len() > 1 || deltas.len() > 1 {
            return tokens(profile);
        }
        for container in [message.as_ref(), delta.as_ref()].into_iter().flatten() {
            usages.extend(values(container, "usage"));
        }
    }
    if usages.len() > 1 {
        return tokens(profile);
    }
    let Some(usage) = usages
        .first()
        .and_then(|usage| pairs(usage.get().as_bytes()))
    else {
        return fields;
    };
    let input = [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)];
    let output = [
        F::Meter(M::TokenOutput),
        F::Detail(D::ReasoningOutputTokens),
    ];
    for (key, affected) in [
        ("prompt_tokens", input.as_slice()),
        (
            "prompt_cache_hit_tokens",
            &[F::Meter(M::TokenCacheRead)][..],
        ),
        (
            "prompt_cache_miss_tokens",
            &[F::Meter(M::TokenUncachedInput)][..],
        ),
        (
            "input_tokens",
            if profile == UsageProducerProfile::DeepseekMessagesGeneration {
                &input[..1]
            } else {
                &input[..]
            },
        ),
        ("cache_read_input_tokens", &input[1..]),
        ("completion_tokens", output.as_slice()),
        ("output_tokens", output.as_slice()),
    ] {
        let declared = match profile {
            UsageProducerProfile::ClinepassChatGeneration => {
                matches!(key, "prompt_tokens" | "completion_tokens")
            }
            UsageProducerProfile::DeepseekChatGeneration => {
                key.starts_with("prompt_") || key == "completion_tokens"
            }
            UsageProducerProfile::DeepseekResponsesGeneration => {
                matches!(key, "input_tokens" | "output_tokens")
            }
            UsageProducerProfile::DeepseekMessagesGeneration => matches!(
                key,
                "input_tokens" | "output_tokens" | "cache_read_input_tokens"
            ),
            _ => false,
        };
        if declared && values(&usage, key).len() > 1 {
            fields.extend_from_slice(affected);
        }
    }
    if values(&usage, "total_tokens").len() > 1 {
        fields.extend(tokens(profile));
    }
    for (container, field, affected) in [
        ("prompt_tokens_details", "cached_tokens", input.as_slice()),
        ("input_tokens_details", "cached_tokens", input.as_slice()),
        (
            "completion_tokens_details",
            "reasoning_tokens",
            &output[1..],
        ),
        ("output_tokens_details", "reasoning_tokens", &output[1..]),
    ] {
        let declared = match profile {
            UsageProducerProfile::DeepseekChatGeneration
            | UsageProducerProfile::ClinepassChatGeneration => matches!(
                container,
                "prompt_tokens_details" | "completion_tokens_details"
            ),
            UsageProducerProfile::DeepseekResponsesGeneration => {
                matches!(container, "input_tokens_details" | "output_tokens_details")
            }
            _ => false,
        };
        if !declared {
            continue;
        }
        let containers = values(&usage, container);
        if containers.len() > 1
            || containers
                .first()
                .and_then(|value| pairs(value.get().as_bytes()))
                .is_some_and(|object| values(&object, field).len() > 1)
        {
            fields.extend_from_slice(affected);
        }
    }
    F::ALL
        .into_iter()
        .filter(|field| {
            fields.contains(field)
                && match field {
                    F::Meter(meter) => profile.is_meter_applicable(*meter),
                    F::Detail(detail) => profile.is_detail_applicable(*detail),
                }
        })
        .collect()
}

pub(in crate::transform) fn observe_declared_usage_bytes(
    profile: UsageProducerProfile,
    body: &[u8],
    required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    let value = match serde_json::from_slice::<Value>(body) {
        Ok(value) => value,
        Err(_) if !required => return Ok(None),
        Err(_) => return Ok(Some(degraded(profile, R::MalformedValue)?)),
    };
    let conflicts = duplicate_fields(profile, body);
    let mut observation =
        observe_declared_usage_with_conflicts(profile, &value, required, &conflicts)?;
    if !conflicts.is_empty() {
        let observed = observation.get_or_insert_with(|| UsageObservation::dispatched(profile));
        degrade(observed, conflicts, R::ComponentConflict)?;
    }
    Ok(observation)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Q {
    Known(i64),
    Missing,
    Invalid(R),
}
impl Q {
    fn read(value: Option<&Value>) -> Self {
        match value {
            None | Some(Value::Null) => Self::Missing,
            Some(Value::Number(number)) => match number.as_i64() {
                Some(value) if value >= 0 => Self::Known(value),
                Some(_) => Self::Invalid(R::MalformedValue),
                None if number.as_u64().is_some() => Self::Invalid(R::ArithmeticOverflow),
                None => Self::Invalid(R::MalformedValue),
            },
            Some(_) => Self::Invalid(R::MalformedValue),
        }
    }
    fn reason(self) -> R {
        match self {
            Self::Missing => R::ExpectedFieldMissing,
            Self::Invalid(reason) => reason,
            Self::Known(_) => unreachable!("known quantities have no missing-field reason"),
        }
    }
}

fn nested(usage: &Value, container: &str, field: &str) -> Q {
    match usage.get(container) {
        None | Some(Value::Null) => Q::Missing,
        Some(Value::Object(object)) => Q::read(object.get(field)),
        Some(_) => Q::Invalid(R::MalformedValue),
    }
}

fn tokens(profile: UsageProducerProfile) -> Vec<F> {
    let mut fields = vec![
        F::Meter(M::TokenUncachedInput),
        F::Meter(M::TokenCacheRead),
        F::Meter(M::TokenOutput),
    ];
    if profile.is_detail_applicable(D::ReasoningOutputTokens) {
        fields.push(F::Detail(D::ReasoningOutputTokens));
    }
    fields
}
fn degrade(
    observation: &mut UsageObservation,
    fields: impl IntoIterator<Item = F>,
    reason: R,
) -> Result<(), UsageDomainError> {
    for field in fields {
        observation.degrade(field, reason)?;
    }
    Ok(())
}
fn degraded(
    profile: UsageProducerProfile,
    reason: R,
) -> Result<UsageObservation, UsageDomainError> {
    let mut observation = UsageObservation::dispatched(profile);
    degrade(&mut observation, tokens(profile), reason)?;
    Ok(observation)
}
fn meter(
    observation: &mut UsageObservation,
    field: M,
    quantity: Q,
    source: S,
) -> Result<(), UsageDomainError> {
    match quantity {
        Q::Known(value) => observation.observe_meter(field, value, source),
        other => observation.degrade(F::Meter(field), other.reason()),
    }
}
fn aliases(first: Q, second: Q) -> Q {
    match (first, second) {
        (Q::Missing, value) | (value, Q::Missing) => value,
        (Q::Known(a), Q::Known(b)) if a == b => Q::Known(a),
        (Q::Known(_), Q::Known(_)) => Q::Invalid(R::ComponentConflict),
        (Q::Invalid(reason), _) | (_, Q::Invalid(reason)) => Q::Invalid(reason),
    }
}
fn split(total: Q, cached: Q) -> Q {
    match (total, cached) {
        (Q::Known(total), Q::Known(cached)) if cached <= total => Q::Known(total - cached),
        (Q::Known(_), Q::Known(_)) => Q::Invalid(R::ComponentConflict),
        (Q::Invalid(reason), _) | (_, Q::Invalid(reason)) => Q::Invalid(reason),
        _ => Q::Missing,
    }
}

pub(in crate::transform) fn observe_declared_usage(
    profile: UsageProducerProfile,
    body: &Value,
    required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    observe_declared_usage_with_conflicts(profile, body, required, &[])
}

fn observe_declared_usage_with_conflicts(
    profile: UsageProducerProfile,
    body: &Value,
    required: bool,
    conflicts: &[F],
) -> Result<Option<UsageObservation>, UsageDomainError> {
    if !matches!(
        profile,
        UsageProducerProfile::DeepseekChatGeneration
            | UsageProducerProfile::DeepseekResponsesGeneration
            | UsageProducerProfile::DeepseekMessagesGeneration
            | UsageProducerProfile::ClinepassChatGeneration
    ) {
        return Err(UsageDomainError::ProducerProfileMismatch {
            expected: UsageProducerProfile::DeepseekChatGeneration,
            observed: profile,
        });
    }
    if profile == UsageProducerProfile::DeepseekResponsesGeneration
        && body.get("usage").is_some_and(|usage| !usage.is_null())
        && body
            .get("response")
            .and_then(|response| response.get("usage"))
            .is_some_and(|usage| !usage.is_null())
    {
        return Ok(Some(degraded(profile, R::ComponentConflict)?));
    }
    let usage = body
        .get("usage")
        .filter(|value| !value.is_null())
        .or_else(|| {
            if profile == UsageProducerProfile::DeepseekResponsesGeneration {
                body.get("response")
                    .and_then(|response| response.get("usage"))
                    .filter(|value| !value.is_null())
            } else {
                None
            }
        });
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
    let mut observation = UsageObservation::dispatched(profile);
    let trusted = |field, value: Q| {
        if conflicts.contains(&field) {
            Q::Invalid(R::ComponentConflict)
        } else {
            value
        }
    };
    let (input, output, cached, reasoning) = match profile {
        UsageProducerProfile::DeepseekChatGeneration => {
            let input = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("prompt_tokens")),
            );
            let hit = trusted(
                F::Meter(M::TokenCacheRead),
                aliases(
                    Q::read(usage.get("prompt_cache_hit_tokens")),
                    nested(usage, "prompt_tokens_details", "cached_tokens"),
                ),
            );
            let miss = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("prompt_cache_miss_tokens")),
            );
            meter(
                &mut observation,
                M::TokenCacheRead,
                hit,
                S::ProviderReported,
            )?;
            let uncached = if miss == Q::Missing {
                split(input, hit)
            } else {
                miss
            };
            meter(
                &mut observation,
                M::TokenUncachedInput,
                uncached,
                if miss == Q::Missing {
                    S::DerivedExact
                } else {
                    S::ProviderReported
                },
            )?;
            if let (Q::Known(hit), Q::Known(miss)) = (hit, miss) {
                match hit.checked_add(miss) {
                    None => degrade(
                        &mut observation,
                        [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                        R::ArithmeticOverflow,
                    )?,
                    Some(sum) if matches!(input, Q::Known(total) if sum != total) => degrade(
                        &mut observation,
                        [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                        R::ComponentConflict,
                    )?,
                    _ => {}
                }
            } else if matches!((input, hit), (Q::Known(total), Q::Known(hit)) if hit > total) {
                degrade(
                    &mut observation,
                    [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                    R::ComponentConflict,
                )?;
            }
            (
                input,
                Q::read(usage.get("completion_tokens")),
                hit,
                nested(usage, "completion_tokens_details", "reasoning_tokens"),
            )
        }
        UsageProducerProfile::ClinepassChatGeneration => {
            let input = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("prompt_tokens")),
            );
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                nested(usage, "prompt_tokens_details", "cached_tokens"),
            );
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
            if matches!((input,cached),(Q::Known(input),Q::Known(cached)) if cached > input) {
                degrade(
                    &mut observation,
                    [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                    R::ComponentConflict,
                )?;
            }
            (
                input,
                Q::read(usage.get("completion_tokens")),
                cached,
                nested(usage, "completion_tokens_details", "reasoning_tokens"),
            )
        }
        UsageProducerProfile::DeepseekResponsesGeneration => {
            let input = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("input_tokens")),
            );
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                nested(usage, "input_tokens_details", "cached_tokens"),
            );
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
            (
                input,
                Q::read(usage.get("output_tokens")),
                cached,
                nested(usage, "output_tokens_details", "reasoning_tokens"),
            )
        }
        UsageProducerProfile::DeepseekMessagesGeneration => {
            // DeepSeek imports the Anthropic Message format. Native input_tokens
            // and cache_read_input_tokens are disjoint; cache creation is not a
            // declared billable meter for this producer.
            let input = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("input_tokens")),
            );
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                Q::read(usage.get("cache_read_input_tokens")),
            );
            meter(
                &mut observation,
                M::TokenUncachedInput,
                input,
                S::ProviderReported,
            )?;
            meter(
                &mut observation,
                M::TokenCacheRead,
                cached,
                S::ProviderReported,
            )?;
            let total_input = match (input, cached) {
                (Q::Known(input), Q::Known(cached)) => input
                    .checked_add(cached)
                    .map(Q::Known)
                    .unwrap_or(Q::Invalid(R::ArithmeticOverflow)),
                _ => Q::Missing,
            };
            if total_input == Q::Invalid(R::ArithmeticOverflow) {
                degrade(
                    &mut observation,
                    [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                    R::ArithmeticOverflow,
                )?;
            }
            (
                total_input,
                Q::read(usage.get("output_tokens")),
                cached,
                Q::Missing,
            )
        }
        other => {
            return Err(UsageDomainError::ProducerProfileMismatch {
                expected: UsageProducerProfile::DeepseekChatGeneration,
                observed: other,
            });
        }
    };
    let _ = cached;
    let output = trusted(F::Meter(M::TokenOutput), output);
    let reasoning = trusted(F::Detail(D::ReasoningOutputTokens), reasoning);
    meter(
        &mut observation,
        M::TokenOutput,
        output,
        S::ProviderReported,
    )?;
    if profile.is_detail_applicable(D::ReasoningOutputTokens) {
        match reasoning {
            Q::Known(value) => {
                observation.observe_detail(D::ReasoningOutputTokens, value, S::ProviderReported)?
            }
            Q::Invalid(reason) => {
                observation.degrade(F::Detail(D::ReasoningOutputTokens), reason)?
            }
            Q::Missing => {} // Optional detail stays unavailable, never fabricated as zero.
        }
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
    }
    if let (Q::Known(input), Q::Known(output)) = (input, output) {
        match input.checked_add(output) {
            Some(sum) if matches!(Q::read(usage.get("total_tokens")), Q::Known(total) if sum != total) => {
                degrade(&mut observation, tokens(profile), R::ComponentConflict)?
            }
            None => degrade(&mut observation, tokens(profile), R::ArithmeticOverflow)?,
            _ => {}
        }
    }
    Ok(Some(observation))
}

#[cfg(test)]
mod tests;
