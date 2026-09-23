//! New API public conversation contract. Its internal relay/provider choice is
//! not a request policy input to Cyder; only these public wire controls matter.

use cyder_domain::channel::ChannelType;
use serde_json::Value;

use super::*;

const REFUSED_ROOT_CONTROLS: [&str; 12] = [
    "async",
    "background",
    "deferred",
    "previous_response_id",
    "conversation",
    "web_search_options",
    "search_parameters",
    "collections",
    "file_ids",
    "task_id",
    "task_type",
    "max_turns",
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
            !object.is_empty() && object.keys().all(|key| key == "functionDeclarations")
        }),
        UpstreamProtocol::Anthropic => tool
            .get("type")
            .is_some_and(|kind| kind.as_str() != Some("function")),
        UpstreamProtocol::Openai => tool.get("type").and_then(Value::as_str) != Some("function"),
        UpstreamProtocol::Responses => !matches!(
            tool.get("type").and_then(Value::as_str),
            Some("function" | "image_generation")
        ),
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
            .flat_map(|message| {
                message
                    .get("content")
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

pub(super) fn validate_source(
    data: &Value,
    source: DownstreamProtocol,
) -> Result<(), TransformFailure> {
    let wire = match source {
        DownstreamProtocol::Openai => UpstreamProtocol::Openai,
        DownstreamProtocol::Responses => UpstreamProtocol::Responses,
        DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
    };
    if controls_refused(data, wire) {
        Err(refused())
    } else {
        Ok(())
    }
}

pub(super) fn validate_target(
    data: &Value,
    wire: UpstreamProtocol,
) -> Result<(), FinalRequestValidationError> {
    if controls_refused(data, wire) {
        return Err(FinalRequestValidationError {
            path: "$",
            reason: "New API request contains an unsupported hosted or remote-state control",
        });
    }
    Ok(())
}

pub(super) const fn owns_rules(channel: ChannelType) -> bool {
    matches!(channel, ChannelType::NewApi)
}
