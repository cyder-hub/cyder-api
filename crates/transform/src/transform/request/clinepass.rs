use super::*;

/// ClinePass and usage-billing Cline share transport, but use different model
/// namespaces. Never manufacture a prefix or switch to a different product.
pub(super) fn validate_upstream_model(model: &str) -> TransformResult<()> {
    let valid = is_valid_model(model);
    if !valid {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestEncode,
            TransformSemanticUnit::Model,
            TransformReasonCode::InvalidProtocolShape,
            None,
        ));
    }
    Ok(transform_success(
        (),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::Model,
        TransformOutcomeKind::Lossless,
        TransformAction::PassThrough,
        TransformReasonCode::LosslessConversion,
    ))
}

fn is_valid_model(model: &str) -> bool {
    cyder_domain::channel::is_valid_clinepass_model_identifier(model)
}

pub(super) fn validate_target(data: &Value) -> Result<(), FinalRequestValidationError> {
    if !data
        .get("model")
        .and_then(Value::as_str)
        .is_some_and(is_valid_model)
    {
        return Err(FinalRequestValidationError {
            path: "/model",
            reason: "must be a complete cline-pass model identifier",
        });
    }
    if !data.get("stream").is_some_and(Value::is_boolean) {
        return Err(FinalRequestValidationError {
            path: "/stream",
            reason: "must explicitly select the ClinePass streaming mode",
        });
    }
    for (field, value) in data.as_object().into_iter().flatten() {
        let target = format!("/{field}");
        cyder_domain::channel::validate_channel_parameter_value(
            cyder_domain::channel::ChannelType::Clinepass,
            cyder_domain::channel::ApiRequestContractId::ChatCompletions,
            &target,
            value,
        )
        .map_err(|violation| FinalRequestValidationError {
            path: violation.target,
            reason: "violates a ClinePass control constraint",
        })?;
    }
    if data.get("max_tokens").is_some_and(|value| !value.is_null())
        && data
            .get("max_completion_tokens")
            .is_some_and(|value| !value.is_null())
    {
        return Err(FinalRequestValidationError {
            path: "/max_tokens",
            reason: "conflicting output-token budget controls",
        });
    }
    validate_history(data)?;
    if !media_supported(data, DownstreamProtocol::Openai)
        || data
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| tools.iter().any(|tool| tool["type"] != "function"))
    {
        return Err(FinalRequestValidationError {
            path: "/messages",
            reason: "ClinePass supports text, images and ordinary function tools only",
        });
    }
    Ok(())
}

fn media_supported(data: &Value, source: DownstreamProtocol) -> bool {
    match source {
        DownstreamProtocol::Openai => data
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .all(|message| {
                !message.get("audio").is_some_and(|audio| !audio.is_null())
                    && message
                        .get("content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .all(|part| {
                            !matches!(
                                part["type"].as_str(),
                                Some("input_audio" | "file" | "audio" | "document" | "video")
                            )
                        })
            }),
        DownstreamProtocol::Responses => data
            .get("input")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .all(|item| {
                item.get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .all(|part| {
                        (matches!(
                            part["type"].as_str(),
                            Some("input_text" | "output_text" | "input_image")
                        ) || (item["type"] == "reasoning" && part["type"] == "reasoning_text"))
                            && !part.get("file_id").is_some_and(|id| !id.is_null())
                    })
            }),
        DownstreamProtocol::Anthropic => data
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .all(|message| {
                message
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .all(|part| match part["type"].as_str() {
                        Some("text" | "thinking" | "redacted_thinking" | "tool_use") => true,
                        Some("image") => {
                            part.pointer("/source/type").and_then(Value::as_str) != Some("file")
                        }
                        Some("tool_result") => part
                            .get("content")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .all(|part| {
                                matches!(part["type"].as_str(), Some("text" | "image"))
                                    && part.pointer("/source/type").and_then(Value::as_str)
                                        != Some("file")
                            }),
                        _ => false,
                    })
            }),
        DownstreamProtocol::Gemini => data
            .get("contents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .all(|content| {
                content
                    .get("parts")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .all(|part| {
                        ["inlineData", "fileData"].into_iter().all(|field| {
                            part.get(field).is_none_or(|media| {
                                media
                                    .get("mimeType")
                                    .and_then(Value::as_str)
                                    .is_some_and(|mime| mime.starts_with("image/"))
                            })
                        })
                    })
            }),
    }
}

fn validate_history(data: &Value) -> Result<(), FinalRequestValidationError> {
    let Some(messages) = data.get("messages").and_then(Value::as_array) else {
        return Ok(());
    };
    let mut calls = std::collections::BTreeSet::new();
    let mut pending = std::collections::BTreeSet::new();
    let fail = || FinalRequestValidationError {
        path: "/messages",
        reason: "tool history must preserve unique calls and matching results",
    };
    for message in messages {
        if let Some(details) = message
            .get("reasoning_details")
            .filter(|value| !value.is_null())
        {
            if message["role"] != "assistant"
                || !details
                    .as_array()
                    .is_some_and(|details| details.iter().all(Value::is_object))
            {
                return Err(FinalRequestValidationError {
                    path: "/messages",
                    reason: "reasoning_details must be an assistant native array",
                });
            }
        }
        for field in ["reasoning", "reasoning_content"] {
            if message.get(field).is_some_and(|value| {
                !value.is_null() && (!value.is_string() || message["role"] != "assistant")
            }) {
                return Err(FinalRequestValidationError {
                    path: "/messages",
                    reason: "reasoning must remain assistant text",
                });
            }
        }
        if let (Some(reasoning), Some(alias)) = (
            message.get("reasoning").filter(|value| !value.is_null()),
            message
                .get("reasoning_content")
                .filter(|value| !value.is_null()),
        ) {
            if reasoning != alias {
                return Err(FinalRequestValidationError {
                    path: "/messages",
                    reason: "conflicting reasoning text aliases",
                });
            }
        }
        if message["role"] == "tool" {
            let id = message
                .get("tool_call_id")
                .and_then(Value::as_str)
                .ok_or_else(fail)?;
            if !pending.remove(id) {
                return Err(fail());
            }
        } else {
            if !pending.is_empty() {
                return Err(fail());
            }
            if let Some(tool_calls) = message.get("tool_calls").filter(|value| !value.is_null()) {
                if message["role"] != "assistant" {
                    return Err(fail());
                }
                let tool_calls = tool_calls.as_array().ok_or_else(fail)?;
                for call in tool_calls {
                    let id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(fail)?;
                    if call["type"] != "function"
                        || !call
                            .pointer("/function/name")
                            .and_then(Value::as_str)
                            .is_some_and(|name| !name.is_empty())
                        || !call
                            .pointer("/function/arguments")
                            .and_then(Value::as_str)
                            .and_then(|arguments| serde_json::from_str::<Value>(arguments).ok())
                            .is_some_and(|arguments| arguments.is_object())
                        || !calls.insert(id)
                        || !pending.insert(id)
                    {
                        return Err(fail());
                    }
                }
            }
        }
    }
    if !pending.is_empty() {
        return Err(fail());
    }
    Ok(())
}

pub(super) fn validate_source(data: &Value, source: DownstreamProtocol) -> TransformResult<()> {
    let unsupported = || {
        transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
            None,
        )
    };
    if !media_supported(data, source) {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::ImageData,
            TransformReasonCode::UnsupportedContent,
            None,
        ));
    }
    let invalid_history = || {
        transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::ToolCall,
            TransformReasonCode::InvalidProtocolShape,
            None,
        )
    };
    if source == DownstreamProtocol::Openai {
        validate_history(data).map_err(|_| invalid_history())?;
    }
    if source == DownstreamProtocol::Responses {
        for item in data
            .get("input")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if matches!(
                item["type"].as_str(),
                Some("function_call" | "function_call_output")
            ) && !item
                .get("call_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.trim().is_empty())
            {
                return Err(invalid_history());
            }
        }
    }
    if source == DownstreamProtocol::Anthropic {
        for message in data
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for block in message
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let key = match block["type"].as_str() {
                    Some("tool_use") => "id",
                    Some("tool_result") => "tool_use_id",
                    _ => continue,
                };
                if !block
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.trim().is_empty())
                {
                    return Err(invalid_history());
                }
            }
        }
    }
    if source == DownstreamProtocol::Anthropic {
        if data
            .pointer("/thinking/budget_tokens")
            .is_some_and(|value| !value.is_null())
        {
            return Err(unsupported());
        }
        if data.get("thinking").is_some_and(|thinking| {
            matches!(thinking["type"].as_str(), Some("adaptive" | "enabled"))
        }) && data.pointer("/output_config/effort").is_none()
        {
            return Err(unsupported());
        }
        for message in data
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for block in message
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if block["type"] == "redacted_thinking"
                    || block["type"] == "thinking"
                        && block.get("signature").is_some_and(|signature| {
                            !signature.is_null() && signature.as_str() != Some("")
                        })
                {
                    return Err(unsupported());
                }
            }
        }
    }
    if source == DownstreamProtocol::Responses {
        for item in data
            .get("input")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if item["type"] == "reasoning"
                && item
                    .get("encrypted_content")
                    .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
            {
                return Err(unsupported());
            }
        }
    }
    Ok(transform_success(
        (),
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
        TransformOutcomeKind::Lossless,
        TransformAction::PassThrough,
        TransformReasonCode::LosslessConversion,
    ))
}
