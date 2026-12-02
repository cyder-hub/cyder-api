//! Reasoning aliases in ClinePass, OpenRouter and Command Code Chat payloads.
use super::*;
use crate::transform_failure;
use serde_json::Value;

/// Native delivery can carry late reasoning even after the portable codec has opened a text block.
pub(super) fn observe_native_stream_text(body: &mut Value, text_started: bool) -> bool {
    let visible = |value: &Value| value.as_str().is_some_and(unified::meaningful_text);
    let mut meaningful = false;
    for choice in body
        .get_mut("choices")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
            meaningful |= delta.get("reasoning").is_some_and(visible)
                || delta.get("reasoning_content").is_some_and(visible)
                || delta
                    .get("reasoning_details")
                    .and_then(Value::as_array)
                    .is_some_and(|details| {
                        details.iter().any(|block| {
                            block["type"] == "reasoning.text" && visible(&block["text"])
                        })
                    });
            if text_started && delta.get("reasoning_content").is_some_and(Value::is_string) {
                delta.remove("reasoning_content");
            }
        }
    }
    meaningful
}

/// Normalize a content-codec scratch copy; the actual native body stays intact.
pub(super) fn prepare_content(data: &mut Value, cross_wire: bool) -> Result<(), TransformFailure> {
    prepare_blocks(
        data,
        cross_wire,
        "message",
        TransformPhase::ResponseDecode,
        TransformPhase::ResponseEncode,
    )
}

pub(super) fn prepare_stream_content(
    data: &mut Value,
    cross_wire: bool,
) -> Result<(), TransformFailure> {
    prepare_blocks(
        data,
        cross_wire,
        "delta",
        TransformPhase::StreamDecode,
        TransformPhase::StreamEncode,
    )
}

/// Project OpenRouter-style deltas for a different downstream protocol.
pub(super) fn project_stream_content(
    body: &mut Value,
    first: bool,
) -> Result<(), TransformFailure> {
    for choice in body["choices"].as_array().into_iter().flatten() {
        if choice["delta"]["reasoning_details"]
            .as_array()
            .is_some_and(|blocks| {
                blocks.iter().any(|block| {
                    block
                        .get("signature")
                        .is_some_and(|s| !s.is_null() && s.as_str() != Some(""))
                })
            })
        {
            return Err(transform_failure(
                TransformFailureOrigin::TargetCapability,
                TransformPhase::StreamEncode,
                TransformSemanticUnit::ReasoningContent,
                TransformReasonCode::UnsupportedReasoning,
                None,
            ));
        }
    }
    prepare_stream_content(body, true)?;
    // The initial reasoning delta can omit role; target protocols require a message start.
    if first
        && let Some(delta) = body
            .pointer_mut("/choices/0/delta")
            .and_then(Value::as_object_mut)
        && delta
            .get("reasoning_content")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        && delta.get("role").is_none_or(Value::is_null)
    {
        delta.insert("role".into(), Value::String("assistant".into()));
        record_captured_transform_fact(TransformDiagnosticFact {
            sequence: 0,
            phase: TransformPhase::StreamDecode,
            semantic_unit: TransformSemanticUnit::Metadata,
            outcome: TransformOutcomeKind::Lossless,
            action: TransformAction::Synthesize,
            reason_code: TransformReasonCode::SyntheticEnvelope,
            safe_summary: None,
        });
    }
    Ok(())
}

fn prepare_blocks(
    data: &mut Value,
    cross_wire: bool,
    field: &str,
    decode_phase: TransformPhase,
    encode_phase: TransformPhase,
) -> Result<(), TransformFailure> {
    let invalid_shape = || {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            decode_phase,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::InvalidProtocolShape,
            None,
        )
    };
    for choice in data
        .get_mut("choices")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let message = choice
            .get_mut(field)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| invalid_shape())?;
        for field in ["reasoning", "reasoning_content"] {
            if message
                .get(field)
                .is_some_and(|value| !value.is_null() && !value.is_string())
            {
                return Err(invalid_shape());
            }
        }
        let reasoning = message
            .get("reasoning")
            .filter(|value| !value.is_null())
            .cloned();
        if let Some(reasoning) = reasoning {
            if message
                .get("reasoning_content")
                .is_some_and(|value| !value.is_null() && *value != reasoning)
            {
                return Err(invalid_shape());
            }
            message.insert("reasoning_content".into(), reasoning);
        }
        if let Some(details) = message
            .get("reasoning_details")
            .filter(|value| !value.is_null())
        {
            let details = details
                .as_array()
                .filter(|details| details.iter().all(Value::is_object))
                .ok_or_else(|| invalid_shape())?;
            if cross_wire
                && details.iter().any(|detail| {
                    detail["type"] != "reasoning.text"
                        || !detail.get("text").is_some_and(Value::is_string)
                })
            {
                return Err(transform_failure(
                    TransformFailureOrigin::TargetCapability,
                    encode_phase,
                    TransformSemanticUnit::ReasoningContent,
                    TransformReasonCode::UnsupportedReasoning,
                    None,
                ));
            }
            if cross_wire && !details.is_empty() {
                let text = details
                    .iter()
                    .filter_map(|detail| detail["text"].as_str())
                    .collect::<String>();
                if message
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .is_some_and(|reasoning| reasoning != text)
                {
                    return Err(transform_failure(
                        TransformFailureOrigin::TargetCapability,
                        encode_phase,
                        TransformSemanticUnit::ReasoningContent,
                        TransformReasonCode::UnsupportedReasoning,
                        None,
                    ));
                }
                super::diagnostics::record_captured_transform_fact(TransformDiagnosticFact {
                    sequence: 0,
                    phase: decode_phase,
                    semantic_unit: TransformSemanticUnit::Metadata,
                    outcome: TransformOutcomeKind::ControlledLossMinor,
                    action: TransformAction::Drop,
                    reason_code: TransformReasonCode::UnsupportedContent,
                    safe_summary: None,
                });
                if message.get("reasoning_content").is_none_or(Value::is_null) {
                    message.insert("reasoning_content".into(), Value::String(text));
                }
            }
        }
        message.remove("reasoning");
        message.remove("reasoning_details");
    }
    Ok(())
}
