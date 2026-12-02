//! OpenCode Zen conversation request rules.
//!
//! Zen reuses the gateway's four codecs unchanged; only the platform's own
//! identity is channel-owned: it has no routing/provider control, no hosted
//! tool surface, no remote conversation state and no image/utility entries.
//! Go, SystemOne, subscription and account products are not API entries and
//! never appear here.
//!
//! Only root-level protocol control positions are inspected. Business JSON —
//! tool `function.parameters`, tool-call `arguments`, structured-output schemas
//! and user content — is never recursively treated as a control. Diagnostics
//! carry only a bounded semantic unit and reason code.

use cyder_domain::channel::{ChannelRequestPolicy, ChannelType};
use serde_json::Value;

use super::*;

/// Root-level controls that either re-target the call, belong to a different
/// platform's routing surface, or require remote conversation state. Zen
/// declares none of them.
const EXCLUDED_ROOT_CONTROLS: [&str; 11] = [
    "models",
    "fallbacks",
    "route",
    "preset",
    "presets",
    "plugins",
    "web_search_options",
    "provider",
    "previous_response_id",
    "conversation",
    "background",
];

fn refused(unit: TransformSemanticUnit, reason: TransformReasonCode) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::RequestEncode,
        unit,
        reason,
        None,
    )
}

fn target_control_refusal() -> TransformFailure {
    refused(
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::InvalidProtocolShape,
    )
}

fn excluded_control(data: &Value) -> bool {
    // `store:false` is legal stateless intent; only an actual request to keep
    // server-side state is refused.
    data.get("store") == Some(&Value::Bool(true))
        || EXCLUDED_ROOT_CONTROLS
            .into_iter()
            .any(|name| data.get(name).is_some_and(|value| !value.is_null()))
}

/// Zen exposes ordinary client functions only. Hosted-tool carriers differ by
/// wire: OpenAI/Responses use a non-function `type`, while Gemini declares
/// `googleSearch` and `codeExecution` beside ordinary `functionDeclarations`.
fn hosted_tool(data: &Value, protocol: UpstreamProtocol) -> bool {
    let tools = data
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    match protocol {
        UpstreamProtocol::Gemini => tools.into_iter().any(|tool| {
            // Gemini ordinary client functions have exactly one carrier. Any
            // other key is hosted or future provider-owned behavior and must
            // be opted into deliberately before Zen can forward it.
            !tool.as_object().is_some_and(|object| {
                !object.is_empty()
                    && object
                        .keys()
                        .all(|name| name.as_str() == "functionDeclarations")
            })
        }),
        UpstreamProtocol::Openai | UpstreamProtocol::Responses | UpstreamProtocol::Anthropic => {
            tools
                .into_iter()
                .filter_map(|tool| tool.get("type").and_then(Value::as_str))
                .any(|kind| kind != "function")
        }
    }
}

/// Refuse a control Zen does not declare before any normalization.
pub(in crate::transform) fn validate_source(
    data: &Value,
    _policy: ChannelRequestPolicy,
    protocol: DownstreamProtocol,
) -> Result<(), TransformFailure> {
    let protocol = match protocol {
        DownstreamProtocol::Openai => UpstreamProtocol::Openai,
        DownstreamProtocol::Responses => UpstreamProtocol::Responses,
        DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
    };
    if excluded_control(data) || hosted_tool(data, protocol) {
        return Err(target_control_refusal());
    }
    Ok(())
}

/// Zen has no administrator-scoped typed option set, so nothing is injected.
pub(in crate::transform) fn apply_target_policy(
    _data: &mut Value,
    _policy: ChannelRequestPolicy,
) -> Result<(), TransformFailure> {
    Ok(())
}

/// Re-check the same exclusions on a final request or a Patch result so a Patch
/// cannot introduce a control the channel does not serve.
pub(in crate::transform) fn validate_target(
    data: &Value,
    _policy: ChannelRequestPolicy,
    protocol: UpstreamProtocol,
) -> Result<(), TransformFailure> {
    if excluded_control(data) || hosted_tool(data, protocol) {
        return Err(target_control_refusal());
    }
    Ok(())
}

/// Which channel types own this rule set. Kept next to the rules so a future
/// channel cannot inherit them by accident.
pub(in crate::transform) const fn owns_rules(channel_type: ChannelType) -> bool {
    matches!(channel_type, ChannelType::OpencodeZen)
}
