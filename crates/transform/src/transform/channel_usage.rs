//! Original-response usage selected by frozen channel/API identity.
//! Historical wire observers retain their original producer semantics.
use crate::wire_usage::{
    WireDetail as D, WireEvidenceSource as S, WireField as F, WireIssueReason as R, WireMeter as M,
    WireUsageObservation,
};
use crate::wire_usage::{WireProfileError, WireUsageError, WireUsageOperation, WireUsageProfile};
use cyder_domain::channel::ChannelApiIdentity;
use serde_json::Value;
use thiserror::Error;

pub(in crate::transform) mod cliproxyapi;
#[cfg(test)]
mod go_command_tests;
pub(in crate::transform) mod newapi;
pub(in crate::transform) mod opencode_zen;
pub(in crate::transform) mod openrouter;
pub(in crate::transform) mod siliconflow;
pub(in crate::transform) mod xai;
#[cfg(test)]
mod zen_sources;

#[derive(Debug, Error)]
pub enum ChannelUsageError {
    #[error(transparent)]
    Profile(#[from] WireProfileError),
    #[error(transparent)]
    Domain(#[from] WireUsageError),
    #[error("input image count overflow")]
    ImageCountOverflow,
    #[error("invalid ClinePass non-stream response envelope")]
    ClinepassNonStreamEnvelope,
}

pub fn observe_channel_generation_usage_bytes(
    body: &[u8],
    channel_api: &ChannelApiIdentity,
    required: bool,
) -> Result<Option<WireUsageObservation>, ChannelUsageError> {
    let profile = WireUsageProfile::for_channel_api(channel_api)?;
    if profile.operation() != WireUsageOperation::Conversation {
        return Err(WireProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into());
    }
    match profile {
        WireUsageProfile::DeepseekChatConversation
        | WireUsageProfile::DeepseekResponsesConversation
        | WireUsageProfile::DeepseekMessagesConversation
        | WireUsageProfile::ClinepassChatConversation
        | WireUsageProfile::OpencodeGoChatConversation
        | WireUsageProfile::OpencodeGoResponsesConversation
        | WireUsageProfile::OpencodeGoMessagesConversation
        | WireUsageProfile::OpencodeGoGeminiConversation
        | WireUsageProfile::CommandCodeChatConversation
        | WireUsageProfile::CommandCodeResponsesConversation
        | WireUsageProfile::CommandCodeMessagesConversation => {
            Ok(observe_declared_usage_bytes(profile, body, required)?)
        }
        WireUsageProfile::CliproxyapiChatConversation
        | WireUsageProfile::CliproxyapiResponsesConversation
        | WireUsageProfile::CliproxyapiMessagesConversation
        | WireUsageProfile::CliproxyapiGeminiConversation => {
            Ok(cliproxyapi::observe_bytes(profile, body, required)?)
        }
        WireUsageProfile::SiliconflowChatConversation
        | WireUsageProfile::SiliconflowMessagesConversation => Ok(
            siliconflow::observe_generation_bytes(profile, body, required)?,
        ),
        WireUsageProfile::OpenrouterChatConversation
        | WireUsageProfile::OpenrouterResponsesConversation
        | WireUsageProfile::OpenrouterMessagesConversation => {
            Ok(openrouter::observe_bytes(profile, body, required)?)
        }
        WireUsageProfile::OpencodeZenChatConversation
        | WireUsageProfile::OpencodeZenResponsesConversation
        | WireUsageProfile::OpencodeZenMessagesConversation
        | WireUsageProfile::OpencodeZenGeminiConversation => {
            Ok(opencode_zen::observe_bytes(profile, body, required)?)
        }
        WireUsageProfile::XaiChatConversation | WireUsageProfile::XaiResponsesConversation => {
            Ok(xai::observe_bytes(profile, body, required)?)
        }
        WireUsageProfile::NewApiChatConversation
        | WireUsageProfile::NewApiResponsesConversation
        | WireUsageProfile::NewApiMessagesConversation
        | WireUsageProfile::NewApiGeminiConversation => {
            Ok(newapi::observe_bytes(profile, body, required)?)
        }
        WireUsageProfile::OpenAiConversation => {
            Ok(super::providers::openai::observe_openai_response_usage_bytes(body, required)?)
        }
        WireUsageProfile::ResponsesConversation => Ok(
            super::providers::responses::observe_responses_usage_bytes(body, required)?,
        ),
        WireUsageProfile::AnthropicConversation => Ok(
            super::providers::anthropic::observe_anthropic_response_usage_bytes(body, required)?,
        ),
        WireUsageProfile::GeminiConversation => Ok(
            super::providers::gemini::observe_gemini_usage_bytes(body, required)?,
        ),
        _ => Err(WireProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into()),
    }
}

pub fn observe_channel_utility_usage_bytes(
    body: &[u8],
    channel_api: &ChannelApiIdentity,
) -> Result<WireUsageObservation, ChannelUsageError> {
    let profile = WireUsageProfile::for_channel_api(channel_api)?;
    if !matches!(
        profile.operation(),
        WireUsageOperation::Embedding | WireUsageOperation::Rerank
    ) {
        return Err(WireProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into());
    }
    match profile {
        WireUsageProfile::SiliconflowEmbedding | WireUsageProfile::SiliconflowRerank => {
            Ok(siliconflow::observe_utility_bytes(profile, body)?)
        }
        WireUsageProfile::OpenAiEmbedding | WireUsageProfile::OpenAiRerank
            if channel_api.channel_type == cyder_domain::channel::ChannelType::Openrouter =>
        {
            Ok(openrouter::observe_utility_bytes(profile, body)?)
        }
        WireUsageProfile::NewApiEmbedding | WireUsageProfile::NewApiRerank => {
            Ok(newapi::observe_utility_bytes(profile, body)?)
        }
        _ => Err(WireProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into()),
    }
}

pub fn observe_channel_images_usage_bytes(
    body: &[u8],
    channel_api: &ChannelApiIdentity,
) -> Result<WireUsageObservation, ChannelUsageError> {
    let profile = WireUsageProfile::for_channel_api(channel_api)?;
    if profile != WireUsageProfile::SiliconflowImages {
        return Err(WireProfileError::UnsupportedChannelApi {
            channel_api: *channel_api,
        }
        .into());
    }
    Ok(siliconflow::observe_images_bytes(body)?)
}

/// Original non-stream bytes, including a ClinePass success/data envelope.
/// Streaming chunks use `observe_channel_generation_usage_bytes` directly.
pub fn observe_channel_non_stream_generation_usage_bytes(
    body: &[u8],
    channel_api: &ChannelApiIdentity,
    required: bool,
) -> Result<Option<WireUsageObservation>, ChannelUsageError> {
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
pub(in crate::transform) fn duplicate_fields(profile: WireUsageProfile, raw: &[u8]) -> Vec<F> {
    if matches!(
        profile,
        WireUsageProfile::SiliconflowChatConversation
            | WireUsageProfile::SiliconflowMessagesConversation
            | WireUsageProfile::SiliconflowEmbedding
            | WireUsageProfile::SiliconflowRerank
            | WireUsageProfile::SiliconflowImages
    ) {
        return siliconflow::duplicate_fields(profile, raw);
    }
    if matches!(
        profile,
        WireUsageProfile::CliproxyapiGeminiConversation
            | WireUsageProfile::OpencodeZenGeminiConversation
            | WireUsageProfile::NewApiGeminiConversation
            | WireUsageProfile::OpencodeGoGeminiConversation
    ) {
        return cliproxyapi::gemini_duplicate_fields(profile, raw);
    }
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
    if matches!(
        profile,
        WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::XaiResponsesConversation
            | WireUsageProfile::NewApiResponsesConversation
            | WireUsageProfile::OpencodeGoResponsesConversation
            | WireUsageProfile::CommandCodeResponsesConversation
    ) && responses.len() > 1
    {
        return tokens(profile);
    }
    let nested = responses
        .first()
        .and_then(|response| pairs(response.get().as_bytes()));
    if matches!(
        profile,
        WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::XaiResponsesConversation
            | WireUsageProfile::NewApiResponsesConversation
            | WireUsageProfile::OpencodeGoResponsesConversation
            | WireUsageProfile::CommandCodeResponsesConversation
    ) {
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
    if matches!(
        profile,
        WireUsageProfile::DeepseekMessagesConversation
            | WireUsageProfile::CliproxyapiMessagesConversation
            | WireUsageProfile::OpenrouterMessagesConversation
            | WireUsageProfile::OpencodeZenMessagesConversation
            | WireUsageProfile::NewApiMessagesConversation
            | WireUsageProfile::OpencodeGoMessagesConversation
            | WireUsageProfile::CommandCodeMessagesConversation
    ) {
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
            if matches!(
                profile,
                WireUsageProfile::DeepseekMessagesConversation
                    | WireUsageProfile::CliproxyapiMessagesConversation
                    | WireUsageProfile::OpenrouterMessagesConversation
                    | WireUsageProfile::OpencodeZenMessagesConversation
                    | WireUsageProfile::NewApiMessagesConversation
                    | WireUsageProfile::OpencodeGoMessagesConversation
                    | WireUsageProfile::CommandCodeMessagesConversation
            ) {
                &input[..1]
            } else {
                &input[..]
            },
        ),
        ("cache_read_input_tokens", &input[1..]),
        (
            "cache_creation_input_tokens",
            &[F::Meter(M::TokenCacheWrite)][..],
        ),
        ("completion_tokens", output.as_slice()),
        ("output_tokens", output.as_slice()),
    ] {
        let declared = match profile {
            WireUsageProfile::ClinepassChatConversation => {
                matches!(key, "prompt_tokens" | "completion_tokens")
            }
            WireUsageProfile::CliproxyapiChatConversation => {
                matches!(key, "prompt_tokens" | "completion_tokens")
            }
            WireUsageProfile::OpenrouterChatConversation
            | WireUsageProfile::OpencodeZenChatConversation
            | WireUsageProfile::XaiChatConversation
            | WireUsageProfile::NewApiChatConversation
            | WireUsageProfile::OpencodeGoChatConversation
            | WireUsageProfile::CommandCodeChatConversation => {
                matches!(key, "prompt_tokens" | "completion_tokens")
            }
            WireUsageProfile::DeepseekChatConversation => {
                key.starts_with("prompt_") || key == "completion_tokens"
            }
            WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::XaiResponsesConversation
            | WireUsageProfile::NewApiResponsesConversation
            | WireUsageProfile::OpencodeGoResponsesConversation
            | WireUsageProfile::CommandCodeResponsesConversation => {
                matches!(key, "input_tokens" | "output_tokens")
            }
            WireUsageProfile::DeepseekMessagesConversation
            | WireUsageProfile::CliproxyapiMessagesConversation
            | WireUsageProfile::OpenrouterMessagesConversation
            | WireUsageProfile::OpencodeZenMessagesConversation
            | WireUsageProfile::NewApiMessagesConversation
            | WireUsageProfile::OpencodeGoMessagesConversation
            | WireUsageProfile::CommandCodeMessagesConversation => matches!(
                key,
                "input_tokens"
                    | "output_tokens"
                    | "cache_read_input_tokens"
                    | "cache_creation_input_tokens"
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
            WireUsageProfile::DeepseekChatConversation
            | WireUsageProfile::ClinepassChatConversation
            | WireUsageProfile::CliproxyapiChatConversation
            | WireUsageProfile::OpenrouterChatConversation
            | WireUsageProfile::OpencodeZenChatConversation
            | WireUsageProfile::XaiChatConversation
            | WireUsageProfile::NewApiChatConversation
            | WireUsageProfile::OpencodeGoChatConversation
            | WireUsageProfile::CommandCodeChatConversation => matches!(
                container,
                "prompt_tokens_details" | "completion_tokens_details"
            ),
            WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::XaiResponsesConversation
            | WireUsageProfile::NewApiResponsesConversation
            | WireUsageProfile::OpencodeGoResponsesConversation
            | WireUsageProfile::CommandCodeResponsesConversation => {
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
    let mut observation =
        observe_declared_usage_with_conflicts(profile, &value, required, &conflicts)?;
    if !conflicts.is_empty() {
        let observed = observation.get_or_insert_with(|| WireUsageObservation::dispatched(profile));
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

fn tokens(profile: WireUsageProfile) -> Vec<F> {
    let mut fields = vec![F::Meter(M::TokenUncachedInput)];
    if profile.is_meter_applicable(M::TokenCacheWrite) {
        fields.push(F::Meter(M::TokenCacheWrite));
    }
    fields.extend([F::Meter(M::TokenCacheRead), F::Meter(M::TokenOutput)]);
    if profile.is_detail_applicable(D::ReasoningOutputTokens) {
        fields.push(F::Detail(D::ReasoningOutputTokens));
    }
    fields
}
fn degrade(
    observation: &mut WireUsageObservation,
    fields: impl IntoIterator<Item = F>,
    reason: R,
) -> Result<(), WireUsageError> {
    for field in fields {
        observation.degrade(field, reason)?;
    }
    Ok(())
}
fn degraded(profile: WireUsageProfile, reason: R) -> Result<WireUsageObservation, WireUsageError> {
    let mut observation = WireUsageObservation::dispatched(profile);
    degrade(&mut observation, tokens(profile), reason)?;
    Ok(observation)
}
fn meter(
    observation: &mut WireUsageObservation,
    field: M,
    quantity: Q,
    source: S,
) -> Result<(), WireUsageError> {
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
fn sum(first: Q, second: Q) -> Q {
    match (first, second) {
        (Q::Known(first), Q::Known(second)) => first
            .checked_add(second)
            .map(Q::Known)
            .unwrap_or(Q::Invalid(R::ArithmeticOverflow)),
        (Q::Invalid(reason), _) | (_, Q::Invalid(reason)) => Q::Invalid(reason),
        _ => Q::Missing,
    }
}

pub(in crate::transform) fn observe_declared_usage(
    profile: WireUsageProfile,
    body: &Value,
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    observe_declared_usage_with_conflicts(profile, body, required, &[])
}

fn observe_declared_usage_with_conflicts(
    profile: WireUsageProfile,
    body: &Value,
    required: bool,
    conflicts: &[F],
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    if !matches!(
        profile,
        WireUsageProfile::DeepseekChatConversation
            | WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::DeepseekMessagesConversation
            | WireUsageProfile::ClinepassChatConversation
            | WireUsageProfile::CliproxyapiChatConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::CliproxyapiMessagesConversation
            | WireUsageProfile::CliproxyapiGeminiConversation
            | WireUsageProfile::OpenrouterChatConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpenrouterMessagesConversation
            | WireUsageProfile::OpencodeZenChatConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::OpencodeZenMessagesConversation
            | WireUsageProfile::OpencodeZenGeminiConversation
            | WireUsageProfile::NewApiChatConversation
            | WireUsageProfile::OpencodeGoChatConversation
            | WireUsageProfile::CommandCodeChatConversation
            | WireUsageProfile::NewApiResponsesConversation
            | WireUsageProfile::OpencodeGoResponsesConversation
            | WireUsageProfile::CommandCodeResponsesConversation
            | WireUsageProfile::NewApiMessagesConversation
            | WireUsageProfile::OpencodeGoMessagesConversation
            | WireUsageProfile::CommandCodeMessagesConversation
            | WireUsageProfile::NewApiGeminiConversation
            | WireUsageProfile::OpencodeGoGeminiConversation
    ) {
        return Err(WireUsageError::ProducerProfileMismatch {
            expected: WireUsageProfile::DeepseekChatConversation,
            observed: profile,
        });
    }
    if matches!(
        profile,
        WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
    ) && body.get("usage").is_some_and(|usage| !usage.is_null())
        && body
            .get("response")
            .and_then(|response| response.get("usage"))
            .is_some_and(|usage| !usage.is_null())
    {
        return Ok(Some(degraded(profile, R::ComponentConflict)?));
    }
    let usage = body
        .get(
            if matches!(
                profile,
                WireUsageProfile::CliproxyapiGeminiConversation
                    | WireUsageProfile::OpencodeZenGeminiConversation
                    | WireUsageProfile::NewApiGeminiConversation
                    | WireUsageProfile::OpencodeGoGeminiConversation
            ) {
                "usageMetadata"
            } else {
                "usage"
            },
        )
        .filter(|value| !value.is_null())
        .or_else(|| {
            if matches!(
                profile,
                WireUsageProfile::DeepseekResponsesConversation
                    | WireUsageProfile::CliproxyapiResponsesConversation
                    | WireUsageProfile::OpenrouterResponsesConversation
                    | WireUsageProfile::OpencodeZenResponsesConversation
                    | WireUsageProfile::NewApiResponsesConversation
                    | WireUsageProfile::OpencodeGoResponsesConversation
                    | WireUsageProfile::CommandCodeResponsesConversation
            ) {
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
    let mut observation = WireUsageObservation::dispatched(profile);
    let trusted = |field, value: Q| {
        if conflicts.contains(&field) {
            Q::Invalid(R::ComponentConflict)
        } else {
            value
        }
    };
    let (input, output, cached, reasoning) = match profile {
        WireUsageProfile::DeepseekChatConversation => {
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
        WireUsageProfile::OpenrouterChatConversation => {
            // OpenRouter's Chat entry adds an explicit cache-write partition to
            // the OpenAI-compatible shape. Both cache partitions are chargeable,
            // while their parent prompt total is not charged again.
            let input = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("prompt_tokens")),
            );
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                nested(usage, "prompt_tokens_details", "cached_tokens"),
            );
            let write = trusted(
                F::Meter(M::TokenCacheWrite),
                nested(usage, "prompt_tokens_details", "cache_write_tokens"),
            );
            meter(
                &mut observation,
                M::TokenCacheRead,
                cached,
                S::ProviderReported,
            )?;
            meter(
                &mut observation,
                M::TokenCacheWrite,
                write,
                S::ProviderReported,
            )?;
            meter(
                &mut observation,
                M::TokenUncachedInput,
                split(input, sum(cached, write)),
                S::DerivedExact,
            )?;
            let cache_total = sum(cached, write);
            if matches!(cache_total, Q::Invalid(R::ArithmeticOverflow)) {
                degrade(
                    &mut observation,
                    [
                        F::Meter(M::TokenUncachedInput),
                        F::Meter(M::TokenCacheRead),
                        F::Meter(M::TokenCacheWrite),
                    ],
                    R::ArithmeticOverflow,
                )?;
            } else if matches!((input, cache_total), (Q::Known(input), Q::Known(cached)) if cached > input)
            {
                degrade(
                    &mut observation,
                    [
                        F::Meter(M::TokenUncachedInput),
                        F::Meter(M::TokenCacheRead),
                        F::Meter(M::TokenCacheWrite),
                    ],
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
        WireUsageProfile::OpencodeZenChatConversation
        | WireUsageProfile::NewApiChatConversation
        | WireUsageProfile::OpencodeGoChatConversation
        | WireUsageProfile::CommandCodeChatConversation
        | WireUsageProfile::ClinepassChatConversation
        | WireUsageProfile::CliproxyapiChatConversation => {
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
        WireUsageProfile::OpenrouterResponsesConversation
        | WireUsageProfile::OpencodeZenResponsesConversation
        | WireUsageProfile::NewApiResponsesConversation
        | WireUsageProfile::OpencodeGoResponsesConversation
        | WireUsageProfile::CommandCodeResponsesConversation
        | WireUsageProfile::DeepseekResponsesConversation
        | WireUsageProfile::CliproxyapiResponsesConversation => {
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
        WireUsageProfile::DeepseekMessagesConversation => {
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
        WireUsageProfile::OpenrouterMessagesConversation
        | WireUsageProfile::OpencodeZenMessagesConversation
        | WireUsageProfile::NewApiMessagesConversation
        | WireUsageProfile::OpencodeGoMessagesConversation
        | WireUsageProfile::CommandCodeMessagesConversation
        | WireUsageProfile::CliproxyapiMessagesConversation => {
            let input = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("input_tokens")),
            );
            let write = trusted(
                F::Meter(M::TokenCacheWrite),
                Q::read(usage.get("cache_creation_input_tokens")),
            );
            let read = trusted(
                F::Meter(M::TokenCacheRead),
                Q::read(usage.get("cache_read_input_tokens")),
            );
            // The per-TTL cache-creation split partitions the aggregate. A
            // single TTL above its parent, or a split whose parts sum above it,
            // is a conflict rather than a second charge.
            let mut ttl_total = Q::Known(0);
            for ttl in ["ephemeral_5m_input_tokens", "ephemeral_1h_input_tokens"] {
                let value = nested(usage, "cache_creation", ttl);
                if let (Q::Known(total), Q::Known(value)) = (write, value)
                    && value > total
                {
                    degrade(
                        &mut observation,
                        [
                            F::Meter(M::TokenUncachedInput),
                            F::Meter(M::TokenCacheWrite),
                            F::Meter(M::TokenCacheRead),
                        ],
                        R::ComponentConflict,
                    )?;
                }
                if value != Q::Missing {
                    ttl_total = sum(ttl_total, value);
                }
            }
            if let (Q::Known(total), Q::Known(parts)) = (write, ttl_total)
                && parts > total
            {
                degrade(
                    &mut observation,
                    [
                        F::Meter(M::TokenUncachedInput),
                        F::Meter(M::TokenCacheWrite),
                        F::Meter(M::TokenCacheRead),
                    ],
                    R::ComponentConflict,
                )?;
            }
            meter(
                &mut observation,
                M::TokenUncachedInput,
                input,
                S::ProviderReported,
            )?;
            meter(
                &mut observation,
                M::TokenCacheWrite,
                write,
                S::ProviderReported,
            )?;
            meter(
                &mut observation,
                M::TokenCacheRead,
                read,
                S::ProviderReported,
            )?;
            let total_input = sum(sum(input, write), read);
            if let Q::Invalid(reason) = total_input {
                degrade(
                    &mut observation,
                    [
                        F::Meter(M::TokenUncachedInput),
                        F::Meter(M::TokenCacheWrite),
                        F::Meter(M::TokenCacheRead),
                    ],
                    reason,
                )?;
            }
            (
                total_input,
                Q::read(usage.get("output_tokens")),
                read,
                Q::Missing,
            )
        }
        WireUsageProfile::OpencodeZenGeminiConversation => {
            // Zen declares no tool-use prompt count, and the platform reports
            // `thoughtsTokenCount` as a detail contained in
            // `candidatesTokenCount`. A missing optional component therefore
            // never destroys a known total, and the reasoning detail is never
            // added to the output again.
            let prompt = Q::read(usage.get("promptTokenCount"));
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                Q::read(usage.get("cachedContentTokenCount")),
            );
            let candidates = trusted(
                F::Meter(M::TokenOutput),
                Q::read(usage.get("candidatesTokenCount")),
            );
            let reasoning = trusted(
                F::Detail(D::ReasoningOutputTokens),
                Q::read(usage.get("thoughtsTokenCount")),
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
                split(prompt, cached),
                S::DerivedExact,
            )?;
            (prompt, candidates, cached, reasoning)
        }
        WireUsageProfile::CliproxyapiGeminiConversation => {
            let prompt = Q::read(usage.get("promptTokenCount"));
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                Q::read(usage.get("cachedContentTokenCount")),
            );
            let tool = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("toolUsePromptTokenCount")),
            );
            let candidates = trusted(
                F::Meter(M::TokenOutput),
                Q::read(usage.get("candidatesTokenCount")),
            );
            let reasoning = trusted(
                F::Detail(D::ReasoningOutputTokens),
                Q::read(usage.get("thoughtsTokenCount")),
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
                sum(split(prompt, cached), tool),
                S::DerivedExact,
            )?;
            (
                sum(prompt, tool),
                sum(candidates, reasoning),
                cached,
                reasoning,
            )
        }
        WireUsageProfile::NewApiGeminiConversation
        | WireUsageProfile::OpencodeGoGeminiConversation => {
            // These APIs relay Gemini's ordinary native usageMetadata.
            // Thoughts and tool-use prompt tokens are additional to candidates
            // and prompt tokens respectively. Absent optional details do not
            // erase known parent quantities.
            let prompt = Q::read(usage.get("promptTokenCount"));
            let cached = trusted(
                F::Meter(M::TokenCacheRead),
                Q::read(usage.get("cachedContentTokenCount")),
            );
            let tool = trusted(
                F::Meter(M::TokenUncachedInput),
                Q::read(usage.get("toolUsePromptTokenCount")),
            );
            let candidates = trusted(
                F::Meter(M::TokenOutput),
                Q::read(usage.get("candidatesTokenCount")),
            );
            let reasoning = trusted(
                F::Detail(D::ReasoningOutputTokens),
                Q::read(usage.get("thoughtsTokenCount")),
            );
            meter(
                &mut observation,
                M::TokenCacheRead,
                cached,
                S::ProviderReported,
            )?;
            let uncached = match cached {
                Q::Missing => prompt,
                _ => split(prompt, cached),
            };
            let tool_or_zero = if tool == Q::Missing {
                Q::Known(0)
            } else {
                tool
            };
            meter(
                &mut observation,
                M::TokenUncachedInput,
                sum(uncached, tool_or_zero),
                S::DerivedExact,
            )?;
            let reasoning_or_zero = if reasoning == Q::Missing {
                Q::Known(0)
            } else {
                reasoning
            };
            (
                sum(prompt, tool_or_zero),
                sum(candidates, reasoning_or_zero),
                cached,
                reasoning,
            )
        }
        other => {
            return Err(WireUsageError::ProducerProfileMismatch {
                expected: WireUsageProfile::DeepseekChatConversation,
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
            Some(sum)
                if matches!(Q::read(usage.get(if matches!(profile, WireUsageProfile::CliproxyapiGeminiConversation | WireUsageProfile::NewApiGeminiConversation
| WireUsageProfile::OpencodeGoGeminiConversation | WireUsageProfile::OpencodeZenGeminiConversation) { "totalTokenCount" } else { "total_tokens" })), Q::Known(total) if sum != total) =>
            {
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
