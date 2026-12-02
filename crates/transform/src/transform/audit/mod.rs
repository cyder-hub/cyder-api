use serde_json::Value;
use std::collections::VecDeque;

use super::capability::TransformValueKind;
use super::diagnostics::record_captured_transform_fact;
use super::media::{
    InlineMediaKind, classify_inline_mime, decode_base64_utf8, is_valid_base64, is_valid_http_url,
    is_valid_image_reference, mime_type_from_filename, mime_type_from_url, parse_base64_data_url,
    portable_gemini_inline_mime,
};
use super::providers::gemini::{GeminiTerminalKind, classify_gemini_terminal};
use super::structured::{is_valid_schema_name, schema_contains_property_ordering};
use super::unified::{
    UnifiedContentPart, UnifiedItem, UnifiedReasoningEffort, UnifiedRequest, UnifiedResponse,
    UnifiedRole, UnifiedStructuredOutput, UnifiedToolChoice, UnifiedToolResultOutput,
};
use super::{
    TransformAction, TransformDiagnosticFact, TransformOutcomeKind, TransformPhase,
    TransformProtocol, TransformReasonCode, TransformSemanticUnit, apply_transform_policy,
};
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::transform) struct SourceSemanticError {
    pub semantic_unit: TransformSemanticUnit,
    pub reason_code: TransformReasonCode,
}

impl SourceSemanticError {
    const fn invalid(semantic_unit: TransformSemanticUnit) -> Self {
        Self {
            semantic_unit,
            reason_code: TransformReasonCode::InvalidProtocolShape,
        }
    }

    const fn unknown(semantic_unit: TransformSemanticUnit) -> Self {
        Self {
            semantic_unit,
            reason_code: TransformReasonCode::UnknownSemanticUnit,
        }
    }
}

fn record_fact(
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
    outcome: TransformOutcomeKind,
    action: TransformAction,
    reason_code: TransformReasonCode,
) {
    record_captured_transform_fact(TransformDiagnosticFact {
        sequence: 0,
        phase,
        semantic_unit,
        outcome,
        action,
        reason_code,
        safe_summary: None,
    });
}

fn record_synthesis(
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
    reason_code: TransformReasonCode,
) {
    record_fact(
        phase,
        semantic_unit,
        TransformOutcomeKind::Lossless,
        TransformAction::Synthesize,
        reason_code,
    );
}

fn record_minor_drop(phase: TransformPhase, semantic_unit: TransformSemanticUnit) {
    record_minor_drop_with_reason(
        phase,
        semantic_unit,
        TransformReasonCode::UnsupportedContent,
    );
}

fn record_minor_drop_with_reason(
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
    reason_code: TransformReasonCode,
) {
    record_fact(
        phase,
        semantic_unit,
        TransformOutcomeKind::ControlledLossMinor,
        TransformAction::Drop,
        reason_code,
    );
}

fn record_minor_reasoning_drop(phase: TransformPhase) {
    record_fact(
        phase,
        TransformSemanticUnit::ReasoningContent,
        TransformOutcomeKind::ControlledLossMinor,
        TransformAction::Drop,
        TransformReasonCode::UnsupportedReasoning,
    );
}

fn record_minor_reasoning_mapping(phase: TransformPhase) {
    record_fact(
        phase,
        TransformSemanticUnit::ReasoningContent,
        TransformOutcomeKind::ControlledLossMinor,
        TransformAction::Synthesize,
        TransformReasonCode::UnsupportedReasoning,
    );
}

fn record_minor_mapping(
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
    reason_code: TransformReasonCode,
) {
    record_fact(
        phase,
        semantic_unit,
        TransformOutcomeKind::ControlledLossMinor,
        TransformAction::Synthesize,
        reason_code,
    );
}

fn record_no_semantic_output(phase: TransformPhase, semantic_unit: TransformSemanticUnit) {
    record_fact(
        phase,
        semantic_unit,
        TransformOutcomeKind::ControlledLossMinor,
        TransformAction::Drop,
        TransformReasonCode::NoSemanticOutput,
    );
}

fn record_rejection(
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
    reason_code: TransformReasonCode,
) {
    record_fact(
        phase,
        semantic_unit,
        TransformOutcomeKind::ExplicitReject,
        TransformAction::Reject,
        reason_code,
    );
}

fn validate_optional_number_range(
    data: &Value,
    field: &str,
    minimum: f64,
    maximum: f64,
) -> Result<(), SourceSemanticError> {
    if let Some(value) = data.get(field).filter(|value| !value.is_null())
        && !value
            .as_f64()
            .is_some_and(|value| value >= minimum && value <= maximum)
    {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::RequestEnvelope,
        ));
    }
    Ok(())
}

fn validate_optional_positive_u32(data: &Value, field: &str) -> Result<(), SourceSemanticError> {
    if let Some(value) = data.get(field).filter(|value| !value.is_null())
        && !value
            .as_u64()
            .is_some_and(|value| value > 0 && u32::try_from(value).is_ok())
    {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::RequestEnvelope,
        ));
    }
    Ok(())
}

fn validate_optional_stop(
    data: &Value,
    field: &str,
    maximum: usize,
) -> Result<(), SourceSemanticError> {
    let Some(value) = data.get(field).filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let valid = value.as_str().is_some_and(|stop| !stop.is_empty())
        || value.as_array().is_some_and(|stops| {
            !stops.is_empty()
                && stops.len() <= maximum
                && stops
                    .iter()
                    .all(|stop| stop.as_str().is_some_and(|stop| !stop.is_empty()))
        });
    if !valid {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::RequestEnvelope,
        ));
    }
    Ok(())
}

fn object_array<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value
        .get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn require_non_empty_string(
    value: &Value,
    field: &str,
    semantic_unit: TransformSemanticUnit,
) -> Result<(), SourceSemanticError> {
    if value
        .get(field)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
    {
        Ok(())
    } else {
        Err(SourceSemanticError::invalid(semantic_unit))
    }
}

fn stable_tool_call_id(
    protocol: &str,
    message_index: usize,
    call_index: usize,
    name: &str,
) -> String {
    let normalized = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    format!("call-{protocol}-{message_index}-{call_index}-{normalized}")
}

fn consume_pending_tool_call_id(pending: &mut VecDeque<String>, explicit_id: Option<&str>) {
    let Some(explicit_id) = explicit_id.filter(|id| !id.is_empty()) else {
        return;
    };
    if let Some(index) = pending.iter().position(|id| id == explicit_id) {
        pending.remove(index);
    }
}

fn validate_portable_function_definition(
    definition: &Value,
    name_field: &str,
    parameters_field: &str,
) -> Result<(), SourceSemanticError> {
    if !definition
        .get(name_field)
        .and_then(Value::as_str)
        .is_some_and(|name| !name.trim().is_empty())
        || !definition
            .get(parameters_field)
            .is_some_and(Value::is_object)
        || definition
            .get("description")
            .is_some_and(|description| !description.is_null() && !description.is_string())
        || definition
            .get("strict")
            .is_some_and(|strict| !strict.is_null() && !strict.is_boolean())
    {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::ToolDefinitions,
        ));
    }
    Ok(())
}

fn source_forces_tool_selection(protocol: DownstreamProtocol, data: &Value) -> bool {
    match protocol {
        DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
            match data.get("tool_choice") {
                Some(Value::String(value)) => value == "required",
                Some(Value::Object(_)) => true,
                _ => false,
            }
        }
        DownstreamProtocol::Anthropic => data
            .get("tool_choice")
            .and_then(|choice| choice.get("type"))
            .and_then(Value::as_str)
            .is_some_and(|choice| matches!(choice, "any" | "tool")),
        DownstreamProtocol::Gemini => {
            let config = data
                .get("toolConfig")
                .and_then(|config| config.get("functionCallingConfig"));
            config
                .and_then(|config| config.get("mode"))
                .and_then(Value::as_str)
                .is_some_and(|mode| mode == "ANY")
                || config
                    .and_then(|config| config.get("allowedFunctionNames"))
                    .and_then(Value::as_array)
                    .is_some_and(|names| !names.is_empty())
        }
    }
}

pub(in crate::transform) fn normalize_portable_tool_request(
    protocol: DownstreamProtocol,
    data: &mut Value,
) -> Result<(), SourceSemanticError> {
    let forced = source_forces_tool_selection(protocol, data);
    let mut dropped = false;
    if let Some(tools) = data.get_mut("tools").and_then(Value::as_array_mut) {
        match protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                tools.retain(|tool| {
                    let portable = tool.get("type").and_then(Value::as_str) == Some("function");
                    dropped |= !portable;
                    portable
                });
            }
            DownstreamProtocol::Anthropic => {
                tools.retain(|tool| {
                    let portable = tool.get("type").is_none()
                        && tool.get("name").and_then(Value::as_str).is_some()
                        && tool.get("input_schema").is_some();
                    dropped |= !portable;
                    portable
                });
            }
            DownstreamProtocol::Gemini => {
                let mut declarations = Vec::new();
                for tool in std::mem::take(tools) {
                    if let Some(functions) =
                        tool.get("functionDeclarations").and_then(Value::as_array)
                    {
                        declarations.extend(functions.iter().cloned());
                    }
                    dropped |= tool.as_object().is_none_or(|object| {
                        object.len() != 1 || !object.contains_key("functionDeclarations")
                    });
                }
                if !declarations.is_empty() {
                    tools.push(serde_json::json!({ "functionDeclarations": declarations }));
                }
            }
        }
    }
    if data
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
    {
        data.as_object_mut()
            .expect("request envelope must be an object")
            .remove("tools");
    }
    if dropped && forced {
        return Err(SourceSemanticError {
            semantic_unit: TransformSemanticUnit::ToolDefinitions,
            reason_code: TransformReasonCode::UnsupportedToolDefinitions,
        });
    }
    if dropped {
        record_minor_drop(
            TransformPhase::RequestDecode,
            TransformSemanticUnit::ToolDefinitions,
        );
    }
    match protocol {
        DownstreamProtocol::Openai => normalize_openai_tool_call_ids(data),
        DownstreamProtocol::Responses => normalize_responses_tool_call_ids(data),
        DownstreamProtocol::Anthropic => normalize_anthropic_tool_call_ids(data),
        DownstreamProtocol::Gemini => {}
    }
    Ok(())
}

fn validate_named_json_schema(
    definition: Option<&serde_json::Map<String, Value>>,
    includes_type_tag: bool,
) -> Result<(), SourceSemanticError> {
    let Some(definition) = definition else {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::StructuredOutput,
        ));
    };
    if definition.keys().any(|key| {
        !matches!(key.as_str(), "name" | "description" | "schema" | "strict")
            && !(includes_type_tag && key == "type")
    }) || (includes_type_tag
        && definition.get("type").and_then(Value::as_str) != Some("json_schema"))
    {
        return Err(SourceSemanticError {
            semantic_unit: TransformSemanticUnit::StructuredOutput,
            reason_code: TransformReasonCode::UnsupportedContent,
        });
    }
    if !definition
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(is_valid_schema_name)
        || !definition.get("schema").is_some_and(Value::is_object)
        || definition
            .get("description")
            .is_some_and(|description| !description.is_null() && !description.is_string())
        || definition
            .get("strict")
            .is_some_and(|strict| !strict.is_null() && !strict.is_boolean())
    {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::StructuredOutput,
        ));
    }
    Ok(())
}

fn record_structured_name_synthesis() {
    record_minor_mapping(
        TransformPhase::RequestDecode,
        TransformSemanticUnit::StructuredOutput,
        TransformReasonCode::SyntheticEnvelope,
    );
}

mod anthropic;
mod gemini;
mod openai;
mod responses;
mod source;
mod target;

use anthropic::*;
use gemini::*;
use openai::*;
pub(in crate::transform) use responses::normalize_same_wire_responses_tool_call_ids;
use responses::*;
pub(in crate::transform) use source::{
    validate_deepseek_request, validate_downstream_request,
    validate_plain_thought_anthropic_request, validate_upstream_response,
};
pub(in crate::transform) use target::{
    audit_deepseek_chat_request, audit_target_request, audit_target_response,
};

#[cfg(test)]
mod tests;
