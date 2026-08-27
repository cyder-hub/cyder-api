use std::collections::HashSet;

use serde_json::Value;

use super::capability::TransformValueKind;
use super::diagnostics::record_captured_transform_fact;
use super::providers::{
    anthropic as anthropic_wire, gemini as gemini_wire, openai as openai_wire,
    responses as responses_wire,
};
use super::stream::session::{MAX_STREAM_TOOL_ARGUMENT_BYTES, try_append_tool_arguments};
use super::stream::{AnthropicActiveBlockKind, StreamTransformContext};
use super::unified::{
    UnifiedChunkResponse, UnifiedContentPartDelta, UnifiedItem, UnifiedRole, UnifiedStreamEvent,
};
use super::{
    TransformAction, TransformDiagnosticFact, TransformOutcomeKind, TransformPhase,
    TransformProtocol, TransformReasonCode, TransformSemanticUnit, apply_transform_policy,
};
use crate::schema::enum_def::{DownstreamProtocol, UpstreamProtocol};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::transform) struct SourceStreamSemanticError {
    pub semantic_unit: TransformSemanticUnit,
    pub reason_code: TransformReasonCode,
}

impl SourceStreamSemanticError {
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

    const fn decode(semantic_unit: TransformSemanticUnit) -> Self {
        Self {
            semantic_unit,
            reason_code: TransformReasonCode::SourceDecodeFailed,
        }
    }
}

fn record_fact(
    semantic_unit: TransformSemanticUnit,
    outcome: TransformOutcomeKind,
    action: TransformAction,
    reason_code: TransformReasonCode,
) {
    record_captured_transform_fact(TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::StreamEncode,
        semantic_unit,
        outcome,
        action,
        reason_code,
        safe_summary: None,
    });
}

fn record_source_fact(
    semantic_unit: TransformSemanticUnit,
    outcome: TransformOutcomeKind,
    action: TransformAction,
    reason_code: TransformReasonCode,
) {
    record_captured_transform_fact(TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::StreamDecode,
        semantic_unit,
        outcome,
        action,
        reason_code,
        safe_summary: None,
    });
}

fn record_source_synthesis(semantic_unit: TransformSemanticUnit, reason_code: TransformReasonCode) {
    record_source_fact(
        semantic_unit,
        TransformOutcomeKind::Lossless,
        TransformAction::Synthesize,
        reason_code,
    );
}

fn record_source_no_output(semantic_unit: TransformSemanticUnit) {
    record_source_fact(
        semantic_unit,
        TransformOutcomeKind::Lossless,
        TransformAction::Drop,
        TransformReasonCode::NoSemanticOutput,
    );
}

fn record_source_drop(semantic_unit: TransformSemanticUnit) {
    record_source_fact(
        semantic_unit,
        TransformOutcomeKind::ControlledLossMinor,
        TransformAction::Drop,
        TransformReasonCode::UnsupportedContent,
    );
}

fn record_synthesis(semantic_unit: TransformSemanticUnit, reason_code: TransformReasonCode) {
    record_fact(
        semantic_unit,
        TransformOutcomeKind::Lossless,
        TransformAction::Synthesize,
        reason_code,
    );
}

fn record_no_output(semantic_unit: TransformSemanticUnit) {
    record_fact(
        semantic_unit,
        TransformOutcomeKind::Lossless,
        TransformAction::Drop,
        TransformReasonCode::NoSemanticOutput,
    );
}

fn record_rejection(semantic_unit: TransformSemanticUnit, reason_code: TransformReasonCode) {
    record_fact(
        semantic_unit,
        TransformOutcomeKind::ExplicitReject,
        TransformAction::Reject,
        reason_code,
    );
}

fn require_object(
    value: &Value,
    semantic_unit: TransformSemanticUnit,
) -> Result<(), SourceStreamSemanticError> {
    if value.is_object() {
        Ok(())
    } else {
        Err(SourceStreamSemanticError::invalid(semantic_unit))
    }
}

fn require_array_field<'a>(
    value: &'a Value,
    field: &str,
    semantic_unit: TransformSemanticUnit,
) -> Result<&'a [Value], SourceStreamSemanticError> {
    value
        .get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| SourceStreamSemanticError::invalid(semantic_unit))
}

fn require_non_empty_string<'a>(
    value: &'a Value,
    field: &str,
    semantic_unit: TransformSemanticUnit,
) -> Result<&'a str, SourceStreamSemanticError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| SourceStreamSemanticError::invalid(semantic_unit))
}

fn require_u32(
    value: &Value,
    field: &str,
    semantic_unit: TransformSemanticUnit,
) -> Result<u32, SourceStreamSemanticError> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| SourceStreamSemanticError::invalid(semantic_unit))
}

fn optional_string_is_valid(value: &Value, field: &str) -> bool {
    value
        .get(field)
        .is_none_or(|value| value.is_null() || value.is_string())
}

fn validate_json_object_text(arguments: &str) -> bool {
    if arguments.trim().is_empty() {
        return true;
    }
    serde_json::from_str::<Value>(arguments).is_ok_and(|value| value.is_object())
}

mod anthropic;
mod gemini;
mod openai;
mod responses;
mod source;
mod target;

pub(in crate::transform) use anthropic::validate_anthropic_stream_event;
use anthropic::*;
use gemini::*;
pub(in crate::transform) use openai::validate_openai_stream_chunk;
use openai::*;
pub(in crate::transform) use responses::validate_responses_stream_chunk;
use responses::*;
pub(in crate::transform) use source::validate_upstream_stream_frame;
pub(in crate::transform) use target::{audit_target_legacy_chunk, audit_target_stream_events};

#[cfg(test)]
mod tests;
