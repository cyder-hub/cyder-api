//! xAI conversation controls outside the shared OpenAI and Responses codecs.
//! Only protocol-owned positions are inspected. Function arguments, schema
//! properties and user JSON stay opaque.

use cyder_domain::channel::{ApiRequestContractId, ChannelType};
use serde_json::Value;

use super::*;

const REFUSED_ROOT_CONTROLS: [&str; 12] = [
    "deferred",
    "background",
    "previous_response_id",
    "conversation",
    "web_search_options",
    "search_parameters",
    "collections",
    "file_ids",
    "logprobs",
    "top_logprobs",
    "max_turns",
    "async",
];

fn refused() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}

fn root_refused(data: &Value) -> bool {
    data.get("store") == Some(&Value::Bool(true))
        || data.get("truncation") == Some(&Value::String("auto".into()))
        || REFUSED_ROOT_CONTROLS
            .iter()
            .any(|name| data.get(*name).is_some_and(|value| !value.is_null()))
}

fn tools_refused(data: &Value, wire: UpstreamProtocol) -> bool {
    let Some(tools) = data.get("tools").and_then(Value::as_array) else {
        return false;
    };
    tools.iter().any(|tool| match wire {
        UpstreamProtocol::Gemini => !tool.as_object().is_some_and(|object| {
            !object.is_empty()
                && object
                    .keys()
                    .all(|name| name.as_str() == "functionDeclarations")
        }),
        UpstreamProtocol::Anthropic => tool
            .get("type")
            .is_some_and(|kind| kind.as_str() != Some("function")),
        UpstreamProtocol::Openai | UpstreamProtocol::Responses => {
            match tool.get("type").and_then(Value::as_str) {
                Some("function") => false,
                Some("image_generation") if wire == UpstreamProtocol::Responses => {
                    !tool.as_object().is_some_and(|object| {
                        object.keys().all(|name| name == "type" || name == "action")
                            && object.get("action").is_none_or(|action| {
                                matches!(action.as_str(), Some("auto" | "generate" | "edit"))
                            })
                    })
                }
                _ => true,
            }
        }
    })
}

fn remote_file_refused(data: &Value, wire: UpstreamProtocol) -> bool {
    match wire {
        UpstreamProtocol::Responses => data
            .get("input")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .flat_map(|item| {
                item.get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            })
            .any(|part| {
                part.get("type").and_then(Value::as_str) == Some("input_file")
                    && part.get("file_id").is_some_and(|id| !id.is_null())
            }),
        UpstreamProtocol::Openai => data
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .flat_map(|item| {
                item.get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            })
            .any(|part| {
                part.get("type").and_then(Value::as_str) == Some("file")
                    && part
                        .pointer("/file/file_id")
                        .is_some_and(|id| !id.is_null())
            }),
        _ => false,
    }
}

fn controls_refused(data: &Value, wire: UpstreamProtocol) -> bool {
    root_refused(data) || tools_refused(data, wire) || remote_file_refused(data, wire)
}

fn budget_refused(data: &Value, source: DownstreamProtocol, target: ApiRequestContractId) -> bool {
    // xAI Chat limits visible output, while Responses limits total output
    // including reasoning. The shared cross-wire codec cannot equate them.
    match (source, target) {
        (DownstreamProtocol::Openai, ApiRequestContractId::ChatCompletions) => data
            .get("max_completion_tokens")
            .is_some_and(|value| !value.is_null()),
        (DownstreamProtocol::Responses, ApiRequestContractId::Responses) => false,
        (DownstreamProtocol::Openai, ApiRequestContractId::Responses) => {
            ["max_tokens", "max_completion_tokens"]
                .into_iter()
                .any(|name| data.get(name).is_some_and(|value| !value.is_null()))
        }
        (DownstreamProtocol::Responses, ApiRequestContractId::ChatCompletions) => data
            .get("max_output_tokens")
            .is_some_and(|value| !value.is_null()),
        (DownstreamProtocol::Anthropic, ApiRequestContractId::ChatCompletions) => {
            data.get("max_tokens").is_some_and(|value| !value.is_null())
        }
        (DownstreamProtocol::Gemini, ApiRequestContractId::ChatCompletions) => data
            .pointer("/generationConfig/maxOutputTokens")
            .is_some_and(|value| !value.is_null()),
        _ => false,
    }
}

pub(super) fn validate_source(
    data: &Value,
    source: DownstreamProtocol,
    target: ApiRequestContractId,
) -> Result<(), TransformFailure> {
    let wire = match source {
        DownstreamProtocol::Openai => UpstreamProtocol::Openai,
        DownstreamProtocol::Responses => UpstreamProtocol::Responses,
        DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
    };
    let image_tool_to_chat = target == ApiRequestContractId::ChatCompletions
        && data
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| {
                tools.iter().any(|tool| {
                    tool.get("type").and_then(Value::as_str) == Some("image_generation")
                })
            });
    if controls_refused(data, wire) || budget_refused(data, source, target) || image_tool_to_chat {
        return Err(refused());
    }
    Ok(())
}

pub(super) fn validate_target(
    data: &Value,
    wire: UpstreamProtocol,
) -> Result<(), FinalRequestValidationError> {
    if controls_refused(data, wire) {
        return Err(FinalRequestValidationError {
            path: "$",
            reason: "xAI request contains an unsupported hosted or remote-state control",
        });
    }
    Ok(())
}

pub(super) const fn owns_rules(channel: ChannelType) -> bool {
    matches!(channel, ChannelType::Xai)
}
