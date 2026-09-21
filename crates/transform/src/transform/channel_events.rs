//! Channel-local platform frame classification.
//!
//! OpenRouter and OpenCode Zen interleave their own metadata frames with the
//! model stream. A cost frame or heartbeat is neither model output, nor a
//! completion, nor a failure, nor a token observation: it only repeats a
//! platform amount that Cyder never turns into an internal price. Classifying
//! it here keeps it out of the output-image reducer, the usage reducer, the
//! unified stream events and the Artifact-visible content projection.
//!
//! This module never reads an amount, never logs a body and never extends a
//! stream to wait for one.

use cyder_domain::channel::ChannelType;
use cyder_domain::enums::UpstreamProtocol;
use serde_json::Value;

/// Channel types that interleave platform metadata frames with model output.
pub(in crate::transform) const fn owns_platform_frames(channel_type: ChannelType) -> bool {
    matches!(
        channel_type,
        ChannelType::Openrouter | ChannelType::OpencodeZen
    )
}

/// True when this SSE frame is a platform metadata frame for `channel_type`.
///
/// A frame that carries model output, a terminal finish reason or any usage
/// object is never metadata, so a real chunk cannot be swallowed. `[DONE]`
/// stays with the protocol's own termination handling.
pub(in crate::transform) fn is_platform_metadata_frame(
    channel_type: ChannelType,
    upstream_protocol: UpstreamProtocol,
    event_name: Option<&str>,
    data: &str,
) -> bool {
    if !owns_platform_frames(channel_type) || data.is_empty() || data == "[DONE]" {
        return false;
    }
    let Ok(body) = serde_json::from_str::<Value>(data) else {
        return false;
    };
    let Some(object) = body.as_object() else {
        return false;
    };
    // A usage object is a real observation, never metadata.
    if object.get("usage").is_some_and(|usage| !usage.is_null()) {
        return false;
    }
    match upstream_protocol {
        // A heartbeat/ping event carries no model payload on these wires.
        UpstreamProtocol::Anthropic | UpstreamProtocol::Responses | UpstreamProtocol::Gemini => {
            let payload_type = object.get("type").and_then(Value::as_str);
            let heartbeat = payload_type == Some("ping") || event_name == Some("ping");
            heartbeat && !carries_model_output(object) && !carries_terminal(object)
        }
        // The OpenAI-compatible cost frame is an empty choice list plus the
        // platform amount.
        UpstreamProtocol::Openai => {
            let empty_choices = object
                .get("choices")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty);
            let has_cost = object.get("cost").is_some_and(|cost| !cost.is_null());
            empty_choices && has_cost && !carries_model_output(object) && !carries_terminal(object)
        }
    }
}

fn carries_model_output(object: &serde_json::Map<String, Value>) -> bool {
    [
        "candidates",
        "output",
        "content",
        "delta",
        "message",
        "images",
    ]
    .into_iter()
    .any(|field| {
        object
            .get(field)
            .is_some_and(|value| !value.is_null() && value != &Value::Array(Vec::new()))
    })
}

fn carries_terminal(object: &serde_json::Map<String, Value>) -> bool {
    object
        .get("finish_reason")
        .is_some_and(|reason| !reason.is_null())
        || object
            .get("stop_reason")
            .is_some_and(|reason| !reason.is_null())
        || object
            .get("finishReason")
            .is_some_and(|reason| !reason.is_null())
}
