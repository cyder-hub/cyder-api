//! OpenRouter conversation request rules.
//!
//! Only root-level protocol control positions are inspected. Business JSON —
//! tool `function.parameters`, tool-call `arguments`, `response_format` schemas
//! and user content — is never recursively treated as a control, so a business
//! property named `models` or `plugins` cannot trigger a refusal.
//!
//! Diagnostics carry only a bounded semantic unit and reason code; the refused
//! field name or value never enters a log, digest or evidence payload.

use cyder_domain::channel::{ChannelRequestPolicy, ChannelType};
use serde_json::{Value, json};

use super::*;
use crate::TransformDiagnosticFact;

/// Root-level controls that re-target the call or hand it to a platform-hosted
/// feature. They are refused on the original request and again on the final
/// request, so a Patch cannot introduce them.
const EXCLUDED_ROOT_CONTROLS: [&str; 7] = [
    "models",
    "fallbacks",
    "route",
    "preset",
    "presets",
    "plugins",
    "web_search_options",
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
    EXCLUDED_ROOT_CONTROLS
        .into_iter()
        .any(|name| data.get(name).is_some_and(|value| !value.is_null()))
}

/// Any tool whose declared `type` is not a plain `function` is either a
/// platform-hosted tool or an unknown hosted namespace. Native Anthropic tools
/// declare no `type` and stay ordinary client functions.
fn hosted_tool(data: &Value) -> bool {
    data.get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.get("type").and_then(Value::as_str))
        .any(|kind| kind != "function")
}

fn provider_require_parameters(data: &Value) -> Option<&Value> {
    data.pointer("/provider/require_parameters")
        .filter(|value| !value.is_null())
}

/// Refuse an unsupported same-channel control on the original request, before
/// any normalization. An explicit `require_parameters:false` is refused here
/// even though a Patch could later set it to `true`.
pub(in crate::transform) fn validate_source(
    data: &Value,
    policy: ChannelRequestPolicy,
) -> Result<(), TransformFailure> {
    if excluded_control(data) || hosted_tool(data) {
        return Err(target_control_refusal());
    }
    if let Some(provider) = data.get("provider").filter(|value| !value.is_null())
        && !provider.is_object()
    {
        return Err(target_control_refusal());
    }
    if policy.requires_parameter_support() {
        match provider_require_parameters(data) {
            None => {}
            Some(Value::Bool(true)) => {}
            Some(_) => return Err(target_control_refusal()),
        }
    }
    Ok(())
}

/// Materialize the administrator policy once, after the shared codecs ran and
/// before the request is frozen. Nothing is injected when the policy is off,
/// and a legal caller value is never rewritten.
pub(in crate::transform) fn apply_target_policy(
    data: &mut Value,
    policy: ChannelRequestPolicy,
) -> Result<(), TransformFailure> {
    if !policy.requires_parameter_support() {
        return Ok(());
    }
    let Some(object) = data.as_object_mut() else {
        return Err(target_control_refusal());
    };
    match object.get_mut("provider") {
        None => {
            object.insert("provider".to_owned(), json!({ "require_parameters": true }));
        }
        Some(Value::Object(map)) => match map.get("require_parameters") {
            Some(Value::Bool(true)) => return Ok(()),
            None => {
                map.insert("require_parameters".to_owned(), Value::Bool(true));
            }
            // A `false` reaching this point is not a caller value: the source
            // check already refused one. Refuse rather than silently rewrite.
            Some(_) => return Err(target_control_refusal()),
        },
        Some(_) => return Err(target_control_refusal()),
    }
    record_captured_transform_fact(TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::RequestEncode,
        semantic_unit: TransformSemanticUnit::RequestEnvelope,
        outcome: TransformOutcomeKind::Lossless,
        action: TransformAction::Synthesize,
        reason_code: TransformReasonCode::PolicyOverride,
        safe_summary: None,
    });
    Ok(())
}

/// Re-check the frozen policy on a final request or a Patch result. A deleted
/// `provider` object, a `false`/absent value and a retargeting control are all
/// refused.
pub(in crate::transform) fn validate_target(
    data: &Value,
    policy: ChannelRequestPolicy,
) -> Result<(), TransformFailure> {
    if excluded_control(data) || hosted_tool(data) {
        return Err(target_control_refusal());
    }
    if policy.requires_parameter_support()
        && provider_require_parameters(data) != Some(&Value::Bool(true))
    {
        return Err(target_control_refusal());
    }
    Ok(())
}

/// Which channel types own this rule set. Kept next to the rules so a future
/// channel cannot inherit them by accident.
pub(in crate::transform) const fn owns_rules(channel_type: ChannelType) -> bool {
    matches!(channel_type, ChannelType::Openrouter)
}
