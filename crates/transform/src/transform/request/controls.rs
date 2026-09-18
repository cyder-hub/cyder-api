use super::*;
use crate::TransformDiagnosticFact;

mod anthropic;
mod gemini;
mod hosted_tools;
mod numeric;
mod openai;
mod responses;
mod shapes;
pub(super) use shapes::validate_known_message_shapes;
#[cfg(test)]
mod tests;

/// Values explicitly supplied in protected correlation/control positions must
/// not become synthesized replacements during normalization. Missing IDs still
/// follow the existing deterministic, reference-preserving synthesis policy.
pub(super) fn validate_explicit_controls(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), TransformFailure> {
    validate_explicit_controls_profile(protocol, data, false)
}

pub(super) fn validate_deepseek_explicit_controls(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), TransformFailure> {
    validate_explicit_controls_profile(protocol, data, true)
}

fn validate_explicit_controls_profile(
    protocol: DownstreamProtocol,
    data: &Value,
    deepseek_native: bool,
) -> Result<(), TransformFailure> {
    if !data.is_object() {
        return Err(invalid_explicit_control(
            TransformSemanticUnit::RequestEnvelope,
        ));
    }
    numeric::validate(protocol, data)?;
    validate_known_message_shapes(protocol, data).map_err(|error| {
        // These are static code-owned positions, not paths derived from body
        // values. Preserve the existing semantic diagnostic attribution.
        let unit = match error.path {
            "/input/*/name"
            | "/input/*/arguments"
            | "/messages/*/content/*/name"
            | "/messages/*/content/*/input"
            | "/contents/*/parts/*/functionCall" => TransformSemanticUnit::ToolCall,
            "/contents/*/parts/*/functionResponse" => TransformSemanticUnit::ToolResult,
            _ => TransformSemanticUnit::RequestEnvelope,
        };
        invalid_explicit_control(unit)
    })?;
    match protocol {
        DownstreamProtocol::Openai => {
            if let Some(messages) = data.get("messages") {
                let Some(messages) = messages.as_array() else {
                    return Err(invalid_explicit_control(
                        TransformSemanticUnit::RequestEnvelope,
                    ));
                };
                for message in messages {
                    if !message.is_object() {
                        return Err(invalid_explicit_control(
                            TransformSemanticUnit::RequestEnvelope,
                        ));
                    }
                    if !message.get("role").is_some_and(|role| {
                        role.as_str().is_some_and(|role| !role.trim().is_empty())
                    }) {
                        return Err(invalid_explicit_control(TransformSemanticUnit::Role));
                    }
                    if message.get("content").is_some_and(|content| {
                        !content.is_null() && !content.is_string() && !content.is_array()
                    }) {
                        return Err(invalid_explicit_control(TransformSemanticUnit::Text));
                    }
                    if let Some(content) = message.get("content") {
                        let validate = if deepseek_native {
                            crate::transform::providers::openai::validate_deepseek_known_content
                        } else {
                            crate::transform::providers::openai::validate_known_content
                        };
                        validate(content).map_err(|_| {
                            invalid_explicit_control(TransformSemanticUnit::RequestEnvelope)
                        })?;
                    }
                }
            }
            if let Some(options) = data.get("stream_options").filter(|value| !value.is_null()) {
                if !options.is_object()
                    || options
                        .get("include_usage")
                        .is_some_and(|value| !value.is_boolean())
                {
                    return Err(invalid_explicit_control(TransformSemanticUnit::Usage));
                }
            }
            if data.get("max_tokens").is_some_and(|value| !value.is_null())
                && data
                    .get("max_completion_tokens")
                    .is_some_and(|value| !value.is_null())
            {
                return Err(invalid_explicit_control(
                    TransformSemanticUnit::RequestEnvelope,
                ));
            }
            for message in elements(data, "messages") {
                for call in elements(message, "tool_calls") {
                    if !call.is_object() {
                        return Err(invalid_explicit_control(TransformSemanticUnit::ToolCall));
                    }
                    explicit_id(call, "id", false, TransformSemanticUnit::ToolCall)?;
                }
                if message.get("role").and_then(Value::as_str) == Some("tool") {
                    explicit_id(
                        message,
                        "tool_call_id",
                        false,
                        TransformSemanticUnit::ToolResult,
                    )?;
                }
            }
        }
        DownstreamProtocol::Responses => {
            responses::validate_explicit_result_values(data)?;
            for item in elements(data, "input") {
                match item.get("type").and_then(Value::as_str) {
                    Some("function_call") => {
                        explicit_id(item, "call_id", false, TransformSemanticUnit::ToolCall)?
                    }
                    Some("function_call_output") => {
                        explicit_id(item, "call_id", false, TransformSemanticUnit::ToolResult)?
                    }
                    _ => {}
                }
            }
        }
        DownstreamProtocol::Anthropic => {
            anthropic::validate_explicit_result_values(data)?;
            for message in elements(data, "messages") {
                for block in elements(message, "content") {
                    match block.get("type").and_then(Value::as_str) {
                        Some("tool_use") => {
                            explicit_id(block, "id", false, TransformSemanticUnit::ToolCall)?
                        }
                        Some("tool_result") => {
                            explicit_id(
                                block,
                                "tool_use_id",
                                false,
                                TransformSemanticUnit::ToolResult,
                            )?;
                            if block.get("is_error").is_some_and(|flag| !flag.is_boolean()) {
                                return Err(invalid_explicit_control(
                                    TransformSemanticUnit::ToolResult,
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        DownstreamProtocol::Gemini => {
            for content in elements(data, "contents") {
                for part in elements(content, "parts") {
                    for (key, unit) in [
                        ("functionCall", TransformSemanticUnit::ToolCall),
                        ("functionResponse", TransformSemanticUnit::ToolResult),
                    ] {
                        if let Some(function) = part.get(key) {
                            // Gemini's established optional ID contract accepts
                            // null as absence, unlike the required string IDs.
                            explicit_id(function, "id", true, unit)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn explicit_id(
    value: &Value,
    key: &str,
    nullable: bool,
    unit: TransformSemanticUnit,
) -> Result<(), TransformFailure> {
    if value.get(key).is_some_and(|id| {
        !(nullable && id.is_null()) && !id.as_str().is_some_and(|id| !id.trim().is_empty())
    }) {
        return Err(invalid_explicit_control(unit));
    }
    Ok(())
}

fn invalid_explicit_control(unit: TransformSemanticUnit) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        unit,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}

fn record_registered_minor_drop(unit: TransformSemanticUnit) {
    record_captured_transform_fact(TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::RequestDecode,
        semantic_unit: unit,
        outcome: TransformOutcomeKind::ControlledLossMinor,
        action: TransformAction::Drop,
        reason_code: TransformReasonCode::UnsupportedContent,
        safe_summary: None,
    });
}

/// Inspect the raw protocol envelope before a lossy Serde decode. These names
/// are controls consumed by the existing codecs (or explicit gateway policy),
/// not a recursive whitelist over client-defined JSON values.
pub(super) fn validate_cross_contract_envelope_controls(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), TransformFailure> {
    validate_cross_contract_envelope_controls_profile(protocol, data, false)
}

pub(super) fn validate_deepseek_cross_contract_envelope_controls(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), TransformFailure> {
    validate_cross_contract_envelope_controls_profile(protocol, data, true)
}

fn validate_cross_contract_envelope_controls_profile(
    protocol: DownstreamProtocol,
    data: &Value,
    deepseek: bool,
) -> Result<(), TransformFailure> {
    let fields: &[&str] = match protocol {
        DownstreamProtocol::Openai => &[
            "model",
            "messages",
            "tools",
            "tool_choice",
            "stream",
            "stream_options",
            "temperature",
            "max_tokens",
            "max_completion_tokens",
            "top_p",
            "stop",
            "n",
            "seed",
            "presence_penalty",
            "frequency_penalty",
            "logit_bias",
            "logprobs",
            "top_logprobs",
            "response_format",
            "user",
            "parallel_tool_calls",
            "reasoning_effort",
            "modalities",
        ],
        DownstreamProtocol::Responses => &[
            "model",
            "input",
            "instructions",
            "tools",
            "tool_choice",
            "text",
            "reasoning",
            "parallel_tool_calls",
            "stream",
            "max_output_tokens",
            "temperature",
            "top_p",
            "store",
            "previous_response_id",
            "conversation",
            "background",
        ],
        DownstreamProtocol::Anthropic => &[
            "model",
            "messages",
            "system",
            "max_tokens",
            "tools",
            "tool_choice",
            "temperature",
            "top_p",
            "stop_sequences",
            "stream",
            "metadata",
            "top_k",
            "thinking",
            "output_config",
        ],
        DownstreamProtocol::Gemini => &[
            "contents",
            "systemInstruction",
            "tools",
            "toolConfig",
            "generationConfig",
            "safetySettings",
        ],
    };
    let object = data.as_object().ok_or_else(|| {
        transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::InvalidProtocolShape,
            Some(TransformSafeSummary::from_json(data)),
        )
    })?;
    if object.keys().any(|field| !fields.contains(&field.as_str())) {
        return Err(reject_envelope_controls(data));
    }
    if protocol == DownstreamProtocol::Gemini
        && data.get("safetySettings").is_some_and(|settings| {
            !settings.is_null() && !settings.as_array().is_some_and(Vec::is_empty)
        })
    {
        // Retain the established semantic refusal for a known supplier policy,
        // including malformed settings which Serde must not silently ignore.
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::UnsupportedContent,
            None,
        ));
    }
    match protocol {
        DownstreamProtocol::Openai => openai::validate(data),
        DownstreamProtocol::Responses => responses::validate_profile(data, deepseek),
        DownstreamProtocol::Anthropic => anthropic::validate(data),
        DownstreamProtocol::Gemini => gemini::validate(data),
    }
}

// Walk only explicitly selected protocol positions. A value below an opaque
// business boundary is never passed back into these helpers. Invalid shapes
// remain the semantic decoder's responsibility; unknown object controls are
// refused here while their original names/values are still present.
fn fields(
    value: &Value,
    allowed: &[&str],
    unit: TransformSemanticUnit,
) -> Result<(), TransformFailure> {
    if value.as_object().is_some_and(|object| {
        object
            .keys()
            .any(|field| !allowed.contains(&field.as_str()))
    }) {
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            unit,
            if unit == TransformSemanticUnit::StructuredOutput {
                TransformReasonCode::UnsupportedContent
            } else {
                TransformReasonCode::UnknownSemanticUnit
            },
            Some(TransformSafeSummary::from_json(value)),
        ));
    }
    Ok(())
}

fn optional_fields(
    value: &Value,
    key: &str,
    allowed: &[&str],
    unit: TransformSemanticUnit,
) -> Result<(), TransformFailure> {
    if let Some(value) = value.get(key) {
        fields(value, allowed, unit)?;
    }
    Ok(())
}

fn elements<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn reject_envelope_controls(data: &Value) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::UnknownSemanticUnit,
        Some(TransformSafeSummary::from_json(data)),
    )
}
