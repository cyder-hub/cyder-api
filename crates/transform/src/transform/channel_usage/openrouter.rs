//! OpenRouter conversation usage: the platform's own field ownership.
//!
//! The three entries share the shared codecs but not a single usage shape. The
//! Chat entry adds a cache-write detail the OpenAI wire does not declare, the
//! Responses entry names the prompt/completion pair `input_tokens`/
//! `output_tokens`, and the Messages entry carries Anthropic cache read/write
//! with per-TTL sub-details. Platform `cost` and `cost_details` are never read
//! here: they cannot change a token fact or an internal amount.
use super::*;
use crate::wire_usage::{WireEvidenceSource, WireField, WireIssueReason, WireMeter};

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

/// OpenRouter utility usage: the platform's own field ownership.
///
/// Embeddings expose `prompt_tokens`/`total_tokens`; rerank exposes
/// `total_tokens` next to the platform-only `search_units` billing metadata.
/// `search_units` is never a token meter, and a missing token count stays
/// unknown instead of becoming zero.
pub(in crate::transform) fn observe_utility_bytes(
    profile: WireUsageProfile,
    body: &[u8],
) -> Result<WireUsageObservation, WireUsageError> {
    match profile {
        WireUsageProfile::OpenAiEmbedding => {
            crate::transform::providers::openai::observe_openai_embedding_usage_bytes(body)
        }
        WireUsageProfile::OpenAiRerank => observe_rerank_bytes(body),
        _ => Err(WireUsageError::ProducerProfileMismatch {
            expected: WireUsageProfile::OpenAiEmbedding,
            observed: profile,
        }),
    }
}

fn observe_rerank_bytes(body: &[u8]) -> Result<WireUsageObservation, WireUsageError> {
    let profile = WireUsageProfile::OpenAiRerank;
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return degraded_rerank_observation(profile, WireIssueReason::MalformedValue);
    };
    let Some(usage) = body
        .as_object()
        .and_then(|body| body.get("usage"))
        .and_then(Value::as_object)
    else {
        let reason = if body
            .as_object()
            .and_then(|body| body.get("usage"))
            .is_some()
        {
            WireIssueReason::MalformedValue
        } else {
            WireIssueReason::ExpectedFieldMissing
        };
        return degraded_rerank_observation(profile, reason);
    };
    // `search_units` is deliberately not read: it is the platform's own billing
    // unit and has no token meaning.
    match super::Q::read(usage.get("total_tokens")) {
        Q::Known(quantity) => {
            let mut observation = WireUsageObservation::dispatched(profile);
            observation.observe_meter(
                WireMeter::TokenUncachedInput,
                quantity,
                WireEvidenceSource::ProviderReported,
            )?;
            Ok(observation)
        }
        other => degraded_rerank_observation(profile, other.reason()),
    }
}

fn degraded_rerank_observation(
    profile: WireUsageProfile,
    reason: WireIssueReason,
) -> Result<WireUsageObservation, WireUsageError> {
    let mut observation = WireUsageObservation::dispatched(profile);
    observation.degrade(WireField::Meter(WireMeter::TokenUncachedInput), reason)?;
    Ok(observation)
}
