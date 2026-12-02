//! SiliconFlow owns two conversation contracts with deliberately different
//! reasoning controls.  This module keeps those controls out of the generic
//! four-wire codecs until the selected platform API is known.

use super::*;
use cyder_domain::channel::ApiRequestContractId as C;

#[derive(Debug)]
enum ReasoningControl {
    Chat {
        enabled: Option<bool>,
        budget: Option<u64>,
        effort: Option<String>,
    },
    Messages {
        enabled: bool,
        budget: Option<u64>,
    },
    ResponsesEffort(String),
    GeminiBudget(i64),
}

#[derive(Debug, Default)]
pub(super) struct RequestPolicy {
    reasoning: Option<ReasoningControl>,
    top_k: Option<Value>,
    min_p: Option<Value>,
    ignored_repetition_penalty: bool,
}

pub(super) fn take(
    data: &mut Value,
    source: DownstreamProtocol,
    target: C,
) -> Result<RequestPolicy, TransformFailure> {
    validate_native_envelope(data, source, target)?;
    // Establish downstream shape precedence before platform semantic checks.
    // This keeps malformed message/media bodies attributed to client input.
    super::controls::validate_explicit_controls(source, data)?;
    reject_unproved_max_token_mapping(data, source, target)?;

    let object = data.as_object_mut().ok_or_else(invalid_shape)?;
    let mut policy = RequestPolicy::default();
    match source {
        DownstreamProtocol::Openai => {
            let enabled = take_optional_bool(object, "enable_thinking")?;
            let budget = take_optional_u64(object, "thinking_budget")?;
            if budget.is_some_and(|value| !(128..=32_768).contains(&value)) {
                return Err(invalid_shape());
            }
            let effort = take_optional_string(object, "reasoning_effort")?;
            if effort
                .as_deref()
                .is_some_and(|value| !matches!(value, "high" | "max"))
            {
                return Err(invalid_shape());
            }
            if enabled == Some(false) && (budget.is_some() || effort.is_some()) {
                return Err(invalid_shape());
            }
            let top_k = object.remove("top_k").filter(|value| !value.is_null());
            if top_k
                .as_ref()
                .is_some_and(|value| !bounded_number(value, 0.0, 100.0))
            {
                return Err(invalid_shape());
            }
            policy.top_k = top_k;
            let min_p = object.remove("min_p").filter(|value| !value.is_null());
            if min_p
                .as_ref()
                .is_some_and(|value| !bounded_number(value, 0.0, 1.0))
            {
                return Err(invalid_shape());
            }
            policy.min_p = min_p;
            if let Some(value) = object.remove("repetition_penalty").filter(|v| !v.is_null()) {
                if !value.as_f64().is_some_and(f64::is_finite) {
                    return Err(invalid_shape());
                }
                policy.ignored_repetition_penalty = true;
            }
            if enabled.is_some() || budget.is_some() || effort.is_some() {
                policy.reasoning = Some(ReasoningControl::Chat {
                    enabled,
                    budget,
                    effort,
                });
            }
        }
        DownstreamProtocol::Anthropic => {
            if let Some(thinking) = object.remove("thinking").filter(|value| !value.is_null()) {
                let thinking = thinking.as_object().ok_or_else(invalid_shape)?;
                if thinking
                    .keys()
                    .any(|key| !matches!(key.as_str(), "type" | "budget_tokens"))
                {
                    return Err(invalid_shape());
                }
                let kind = thinking
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid_shape)?;
                let budget = thinking.get("budget_tokens").filter(|v| !v.is_null());
                let reasoning = match kind {
                    "disabled" if budget.is_none() => ReasoningControl::Messages {
                        enabled: false,
                        budget: None,
                    },
                    "enabled" => {
                        let budget = budget.and_then(Value::as_u64).ok_or_else(invalid_shape)?;
                        ReasoningControl::Messages {
                            enabled: true,
                            budget: Some(budget),
                        }
                    }
                    _ => return Err(invalid_shape()),
                };
                policy.reasoning = Some(reasoning);
            }
        }
        DownstreamProtocol::Responses => {
            if let Some(reasoning) = object.remove("reasoning").filter(|value| !value.is_null()) {
                let reasoning = reasoning.as_object().ok_or_else(invalid_shape)?;
                if reasoning.keys().any(|key| key != "effort") {
                    return Err(unsupported_reasoning());
                }
                if let Some(effort) = reasoning.get("effort").filter(|v| !v.is_null()) {
                    let effort = effort.as_str().ok_or_else(invalid_shape)?;
                    if !matches!(effort, "high" | "max") {
                        return Err(unsupported_reasoning());
                    }
                    policy.reasoning = Some(ReasoningControl::ResponsesEffort(effort.to_owned()));
                }
            }
        }
        DownstreamProtocol::Gemini => {
            if let Some(config) = object
                .get_mut("generationConfig")
                .and_then(Value::as_object_mut)
            {
                if let Some(thinking) = config.remove("thinkingConfig").filter(|v| !v.is_null()) {
                    let thinking = thinking.as_object().ok_or_else(invalid_shape)?;
                    if thinking.keys().any(|key| key != "thinkingBudget") {
                        return Err(unsupported_reasoning());
                    }
                    let budget = thinking
                        .get("thinkingBudget")
                        .and_then(Value::as_i64)
                        .ok_or_else(invalid_shape)?;
                    if budget < 0 || budget > 32_768 {
                        return Err(invalid_shape());
                    }
                    policy.reasoning = Some(ReasoningControl::GeminiBudget(budget));
                }
            }
        }
    }
    policy.validate_target(target)?;
    Ok(policy)
}

impl RequestPolicy {
    fn validate_target(&self, target: C) -> Result<(), TransformFailure> {
        match (target, self.reasoning.as_ref()) {
            (
                C::AnthropicMessages,
                Some(ReasoningControl::Chat {
                    enabled,
                    budget,
                    effort,
                }),
            ) => {
                if effort.is_some()
                    || budget.is_some() && enabled.is_none()
                    || *enabled == Some(true) && budget.is_none()
                {
                    return Err(unsupported_reasoning());
                }
            }
            (C::AnthropicMessages, Some(ReasoningControl::ResponsesEffort(_))) => {
                return Err(unsupported_reasoning());
            }
            _ => {}
        }
        if target == C::AnthropicMessages && self.min_p.is_some() {
            return Err(unsupported_control());
        }
        Ok(())
    }

    pub(super) fn apply(
        self,
        data: &mut Value,
        target: C,
        is_stream: bool,
    ) -> Result<TransformOutcomeSummary, TransformFailure> {
        let object = data.as_object_mut().ok_or_else(invalid_shape)?;
        object.insert("stream".into(), Value::Bool(is_stream));
        if let Some(top_k) = self.top_k {
            object.insert("top_k".into(), top_k);
        }
        if let Some(min_p) = self.min_p {
            object.insert("min_p".into(), min_p);
        }
        match (target, self.reasoning) {
            (
                C::ChatCompletions,
                Some(ReasoningControl::Chat {
                    enabled,
                    budget,
                    effort,
                }),
            ) => {
                if let Some(enabled) = enabled {
                    object.insert("enable_thinking".into(), Value::Bool(enabled));
                }
                if let Some(budget) = budget {
                    object.insert("thinking_budget".into(), Value::from(budget));
                }
                if let Some(effort) = effort {
                    object.insert("reasoning_effort".into(), Value::String(effort));
                }
            }
            (C::ChatCompletions, Some(ReasoningControl::Messages { enabled, budget })) => {
                object.insert("enable_thinking".into(), Value::Bool(enabled));
                if let Some(budget) = budget {
                    object.insert("thinking_budget".into(), Value::from(budget));
                }
            }
            (C::ChatCompletions, Some(ReasoningControl::ResponsesEffort(effort))) => {
                object.insert("reasoning_effort".into(), Value::String(effort));
            }
            (C::ChatCompletions, Some(ReasoningControl::GeminiBudget(budget))) => {
                object.insert("enable_thinking".into(), Value::Bool(budget != 0));
                if budget != 0 {
                    object.insert("thinking_budget".into(), Value::from(budget));
                }
            }
            (
                C::AnthropicMessages,
                Some(ReasoningControl::Chat {
                    enabled, budget, ..
                }),
            ) => {
                if let Some(enabled) = enabled {
                    object.insert(
                        "thinking".into(),
                        if enabled {
                            serde_json::json!({"type":"enabled", "budget_tokens":budget.expect("validated Chat budget")})
                        } else {
                            serde_json::json!({"type":"disabled"})
                        },
                    );
                }
            }
            (C::AnthropicMessages, Some(ReasoningControl::Messages { enabled, budget })) => {
                object.insert(
                    "thinking".into(),
                    if enabled {
                        serde_json::json!({"type":"enabled", "budget_tokens":budget.expect("validated Messages budget")})
                    } else {
                        serde_json::json!({"type":"disabled"})
                    },
                );
            }
            (C::AnthropicMessages, Some(ReasoningControl::GeminiBudget(budget))) => {
                object.insert(
                    "thinking".into(),
                    if budget == 0 {
                        serde_json::json!({"type":"disabled"})
                    } else {
                        serde_json::json!({"type":"enabled", "budget_tokens":budget})
                    },
                );
            }
            (_, Some(ReasoningControl::ResponsesEffort(_))) => return Err(unsupported_reasoning()),
            (_, None) => {}
            _ => unreachable!("SiliconFlow has exactly Chat and Messages generation contracts"),
        }

        let mut collector = crate::TransformDiagnosticCollector::default();
        if self.ignored_repetition_penalty {
            collector.record(crate::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::RequestEnvelope,
                outcome: TransformOutcomeKind::ControlledLossMinor,
                action: TransformAction::Drop,
                reason_code: TransformReasonCode::UnsupportedContent,
                safe_summary: None,
            });
        }
        Ok(collector.snapshot())
    }
}

pub(super) fn validate_target(
    data: &Value,
    contract: C,
) -> Result<(), FinalRequestValidationError> {
    let object = data.as_object().ok_or(FinalRequestValidationError {
        path: "$",
        reason: "must be a JSON object",
    })?;
    if contract == C::AnthropicMessages
        && object
            .get("output_config")
            .is_some_and(|value| !value.is_null())
    {
        return Err(FinalRequestValidationError {
            path: "/output_config/format",
            reason: "Messages does not declare structured output controls",
        });
    }
    let allowed: &[&str] = match contract {
        C::ChatCompletions => &[
            "model",
            "messages",
            "stream",
            "stream_options",
            "max_tokens",
            "enable_thinking",
            "thinking_budget",
            "reasoning_effort",
            "min_p",
            "stop",
            "temperature",
            "top_p",
            "top_k",
            "frequency_penalty",
            "n",
            "response_format",
            "tools",
            "tool_choice",
        ],
        C::AnthropicMessages => &[
            "model",
            "messages",
            "system",
            "stream",
            "max_tokens",
            "temperature",
            "top_p",
            "top_k",
            "stop_sequences",
            "tools",
            "tool_choice",
            "thinking",
        ],
        _ => {
            return Err(FinalRequestValidationError {
                path: "$",
                reason: "unsupported SiliconFlow conversation contract",
            });
        }
    };
    if object
        .keys()
        .any(|field| !allowed.contains(&field.as_str()))
    {
        return Err(FinalRequestValidationError {
            path: "$",
            reason: "contains a control not declared by the SiliconFlow API",
        });
    }
    match contract {
        C::ChatCompletions => validate_chat_target(data),
        C::AnthropicMessages => validate_messages_target(data),
        _ => unreachable!(),
    }
}

fn validate_chat_target(data: &Value) -> Result<(), FinalRequestValidationError> {
    reject_content_types(
        data,
        &[
            "input_audio",
            "audio_url",
            "video_url",
            "file",
            "input_file",
        ],
    )?;
    for (path, valid) in [
        (
            "/enable_thinking",
            data.get("enable_thinking").is_none_or(|v| v.is_boolean()),
        ),
        (
            "/thinking_budget",
            data.get("thinking_budget")
                .is_none_or(|v| v.as_u64().is_some_and(|n| (128..=32_768).contains(&n))),
        ),
        (
            "/reasoning_effort",
            data.get("reasoning_effort")
                .is_none_or(|v| matches!(v.as_str(), Some("high" | "max"))),
        ),
        (
            "/min_p",
            data.get("min_p")
                .is_none_or(|v| bounded_number(v, 0.0, 1.0)),
        ),
        (
            "/top_k",
            data.get("top_k")
                .is_none_or(|v| bounded_number(v, 0.0, 100.0)),
        ),
        (
            "/frequency_penalty",
            data.get("frequency_penalty")
                .is_none_or(|v| bounded_number(v, -2.0, 2.0)),
        ),
    ] {
        if !valid {
            return Err(FinalRequestValidationError {
                path,
                reason: "violates the SiliconFlow Chat parameter contract",
            });
        }
    }
    if data.get("enable_thinking") == Some(&Value::Bool(false))
        && (data.get("thinking_budget").is_some() || data.get("reasoning_effort").is_some())
    {
        return Err(FinalRequestValidationError {
            path: "/enable_thinking",
            reason: "disabled thinking conflicts with budget or effort",
        });
    }
    validate_stop(data.get("stop"), "/stop")?;
    Ok(())
}

fn validate_messages_target(data: &Value) -> Result<(), FinalRequestValidationError> {
    reject_content_types(data, &["document", "audio", "video", "file", "input_file"])?;
    if let Some(thinking) = data.get("thinking").filter(|value| !value.is_null()) {
        let object = thinking.as_object().ok_or(FinalRequestValidationError {
            path: "/thinking",
            reason: "must be an object",
        })?;
        let valid = match object.get("type").and_then(Value::as_str) {
            Some("disabled") => object.len() == 1,
            Some("enabled") => {
                object.len() == 2
                    && object
                        .get("budget_tokens")
                        .and_then(Value::as_u64)
                        .is_some()
            }
            _ => false,
        };
        if !valid {
            return Err(FinalRequestValidationError {
                path: "/thinking",
                reason: "must be a documented SiliconFlow thinking object",
            });
        }
    }
    for tool in data
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if tool.get("strict").is_some_and(|value| !value.is_null()) {
            return Err(FinalRequestValidationError {
                path: "/tools/*/strict",
                reason: "Messages does not declare strict tool semantics",
            });
        }
    }
    Ok(())
}

fn validate_native_envelope(
    data: &Value,
    source: DownstreamProtocol,
    target: C,
) -> Result<(), TransformFailure> {
    let native = matches!(
        (source, target),
        (DownstreamProtocol::Openai, C::ChatCompletions)
            | (DownstreamProtocol::Anthropic, C::AnthropicMessages)
    );
    if !native {
        return Ok(());
    }
    let object = data.as_object().ok_or_else(invalid_shape)?;
    if target == C::AnthropicMessages
        && object
            .get("output_config")
            .is_some_and(|value| !value.is_null())
    {
        return Err(unsupported_schema());
    }
    let allowed: &[&str] = match source {
        DownstreamProtocol::Openai => &[
            "model",
            "messages",
            "stream",
            "stream_options",
            "max_tokens",
            "enable_thinking",
            "thinking_budget",
            "reasoning_effort",
            "min_p",
            "stop",
            "temperature",
            "top_p",
            "top_k",
            "frequency_penalty",
            "n",
            "response_format",
            "tools",
            "tool_choice",
            "repetition_penalty",
        ],
        DownstreamProtocol::Anthropic => &[
            "model",
            "messages",
            "system",
            "stream",
            "max_tokens",
            "temperature",
            "top_p",
            "top_k",
            "stop_sequences",
            "tools",
            "tool_choice",
            "thinking",
        ],
        _ => unreachable!(),
    };
    if object
        .keys()
        .any(|field| !allowed.contains(&field.as_str()))
    {
        return Err(unsupported_control());
    }
    Ok(())
}

fn take_optional_bool(
    object: &mut serde_json::Map<String, Value>,
    field: &str,
) -> Result<Option<bool>, TransformFailure> {
    object
        .remove(field)
        .filter(|value| !value.is_null())
        .map(|value| value.as_bool().ok_or_else(invalid_shape))
        .transpose()
}

fn reject_unproved_max_token_mapping(
    data: &Value,
    source: DownstreamProtocol,
    target: C,
) -> Result<(), TransformFailure> {
    let source_is_platform_equivalent = matches!(
        source,
        DownstreamProtocol::Openai | DownstreamProtocol::Anthropic
    );
    let cross = !crate::protocols_share_wire_format(source, target.wire_protocol());
    if source_is_platform_equivalent || !cross {
        return Ok(());
    }
    let supplied = match source {
        DownstreamProtocol::Responses => data.get("max_output_tokens"),
        DownstreamProtocol::Gemini => data.pointer("/generationConfig/maxOutputTokens"),
        _ => None,
    };
    if supplied.is_some_and(|value| !value.is_null()) {
        return Err(unsupported_control());
    }
    Ok(())
}

fn take_optional_u64(
    object: &mut serde_json::Map<String, Value>,
    field: &str,
) -> Result<Option<u64>, TransformFailure> {
    object
        .remove(field)
        .filter(|value| !value.is_null())
        .map(|value| value.as_u64().ok_or_else(invalid_shape))
        .transpose()
}

fn take_optional_string(
    object: &mut serde_json::Map<String, Value>,
    field: &str,
) -> Result<Option<String>, TransformFailure> {
    object
        .remove(field)
        .filter(|value| !value.is_null())
        .map(|value| value.as_str().map(str::to_owned).ok_or_else(invalid_shape))
        .transpose()
}

fn bounded_number(value: &Value, minimum: f64, maximum: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|value| value.is_finite() && (minimum..=maximum).contains(&value))
}

fn validate_stop(
    value: Option<&Value>,
    path: &'static str,
) -> Result<(), FinalRequestValidationError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(());
    };
    if value.is_string()
        || value.as_array().is_some_and(|items| {
            !items.is_empty() && items.len() <= 4 && items.iter().all(Value::is_string)
        })
    {
        return Ok(());
    }
    Err(FinalRequestValidationError {
        path,
        reason: "must be a string or one to four strings",
    })
}

fn reject_content_types(
    data: &Value,
    forbidden: &[&str],
) -> Result<(), FinalRequestValidationError> {
    for message in data
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for part in message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if part
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| forbidden.contains(&kind))
            {
                return Err(FinalRequestValidationError {
                    path: "/messages/*/content/*",
                    reason: "SiliconFlow conversation APIs accept only text, image, and tool content",
                });
            }
        }
    }
    Ok(())
}

fn invalid_shape() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}

fn unsupported_control() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::UnknownSemanticUnit,
        None,
    )
}

fn unsupported_reasoning() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::RequestEncode,
        TransformSemanticUnit::ReasoningContent,
        TransformReasonCode::UnsupportedReasoning,
        None,
    )
}

fn unsupported_schema() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::RequestEncode,
        TransformSemanticUnit::StructuredOutput,
        TransformReasonCode::StrictSchemaConstraintNotPortable,
        None,
    )
}
