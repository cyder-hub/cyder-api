use super::*;

pub(super) fn normalize_openai_tool_call_ids(data: &mut Value) {
    let Some(messages) = data.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    let mut pending = VecDeque::new();
    for (message_index, message) in messages.iter_mut().enumerate() {
        if let Some(calls) = message.get_mut("tool_calls").and_then(Value::as_array_mut) {
            for (call_index, call) in calls.iter_mut().enumerate() {
                let name = call
                    .get("function")
                    .and_then(|function| function.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("function")
                    .to_string();
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        let id = stable_tool_call_id("openai", message_index, call_index, &name);
                        call.as_object_mut()
                            .expect("OpenAI tool call must be an object")
                            .insert("id".to_string(), Value::String(id.clone()));
                        record_synthesis(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::ToolCall,
                            TransformReasonCode::SyntheticCorrelationId,
                        );
                        id
                    });
                pending.push_back(id);
            }
        }
        if message.get("role").and_then(Value::as_str) == Some("tool")
            && message
                .get("tool_call_id")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            let id = pending.pop_front().unwrap_or_else(|| {
                stable_tool_call_id("openai-result", message_index, 0, "function")
            });
            message
                .as_object_mut()
                .expect("OpenAI message must be an object")
                .insert("tool_call_id".to_string(), Value::String(id));
            record_synthesis(
                TransformPhase::RequestDecode,
                TransformSemanticUnit::ToolResult,
                TransformReasonCode::SyntheticCorrelationId,
            );
        } else if message.get("role").and_then(Value::as_str) == Some("tool") {
            consume_pending_tool_call_id(
                &mut pending,
                message.get("tool_call_id").and_then(Value::as_str),
            );
        }
    }
}

pub(super) fn validate_openai_response_format(format: &Value) -> Result<(), SourceSemanticError> {
    let Some(format) = format.as_object() else {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::StructuredOutput,
        ));
    };
    match format.get("type").and_then(Value::as_str) {
        Some("text" | "json_object") if format.keys().all(|key| key == "type") => Ok(()),
        Some("json_schema") => {
            if format
                .keys()
                .any(|key| key != "type" && key != "json_schema")
            {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::StructuredOutput,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            }
            validate_named_json_schema(format.get("json_schema").and_then(Value::as_object), false)
        }
        Some(_) => Err(SourceSemanticError {
            semantic_unit: TransformSemanticUnit::StructuredOutput,
            reason_code: TransformReasonCode::UnsupportedContent,
        }),
        None => Err(SourceSemanticError::invalid(
            TransformSemanticUnit::StructuredOutput,
        )),
    }
}

pub(super) fn validate_openai_tool_calls(
    messages: &[Value],
    phase: TransformPhase,
) -> Result<(), SourceSemanticError> {
    validate_openai_tool_calls_profile(messages, phase, false)
}

pub(super) fn validate_openai_tool_calls_profile(
    messages: &[Value],
    phase: TransformPhase,
    deepseek: bool,
) -> Result<(), SourceSemanticError> {
    for message in messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if role == "function" {
            return Err(SourceSemanticError {
                semantic_unit: TransformSemanticUnit::Role,
                reason_code: TransformReasonCode::UnsupportedContent,
            });
        }
        if !matches!(role, "system" | "developer" | "user" | "assistant" | "tool") {
            return Err(SourceSemanticError::unknown(TransformSemanticUnit::Role));
        }
        if deepseek
            && message
                .get("tool_call_id")
                .is_some_and(|value| !value.is_null())
            && role != "tool"
        {
            return Err(SourceSemanticError::invalid(
                TransformSemanticUnit::ToolResult,
            ));
        }
        if role == "developer" {
            record_minor_mapping(
                phase,
                TransformSemanticUnit::Role,
                TransformReasonCode::SystemInstructionMerged,
            );
        }
        if deepseek
            && role != "assistant"
            && message
                .get("tool_calls")
                .is_some_and(|value| value.as_array().is_some_and(|calls| !calls.is_empty()))
        {
            return Err(SourceSemanticError::invalid(
                TransformSemanticUnit::ToolCall,
            ));
        }
        if deepseek
            && role == "tool"
            && (message.get("refusal").is_some_and(|value| !value.is_null())
                || message
                    .get("tool_calls")
                    .is_some_and(|value| value.as_array().is_some_and(|calls| !calls.is_empty())))
        {
            return Err(SourceSemanticError::invalid(
                TransformSemanticUnit::ToolResult,
            ));
        }

        if let Some(parts) = message.get("content").and_then(Value::as_array) {
            for part in parts {
                let kind = part.get("type").and_then(Value::as_str);
                if deepseek
                    && role == "tool"
                    && !matches!(kind, Some("text" | "image_url"))
                    && !(kind == Some("file")
                        && part.get("file").is_some_and(
                            crate::transform::media::is_valid_deepseek_inline_image_file,
                        ))
                {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::ToolResult,
                        reason_code: TransformReasonCode::UnsupportedContent,
                    });
                }
                if role != "user" && !(deepseek && role == "tool") && !matches!(kind, Some("text"))
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::RequestEnvelope,
                    ));
                }
                match kind {
                    Some("text") if part.get("text").and_then(Value::as_str).is_some() => {}
                    Some("image_url") => {
                        let image_url = part.get("image_url").and_then(Value::as_object);
                        if !image_url
                            .and_then(|image| image.get("url"))
                            .and_then(Value::as_str)
                            .is_some_and(is_valid_image_reference)
                            || image_url.and_then(|image| image.get("detail")).is_some_and(
                                |detail| {
                                    !detail.is_null()
                                        && !matches!(detail.as_str(), Some("auto" | "low" | "high"))
                                        && !(deepseek && detail.as_str() == Some("original"))
                                },
                            )
                        {
                            return Err(SourceSemanticError::invalid(
                                TransformSemanticUnit::ImageUrl,
                            ));
                        }
                    }
                    Some("input_audio") => {
                        let input_audio = part.get("input_audio").and_then(Value::as_object);
                        if !input_audio
                            .and_then(|audio| audio.get("data"))
                            .and_then(Value::as_str)
                            .is_some_and(is_valid_base64)
                            || !matches!(
                                input_audio
                                    .and_then(|audio| audio.get("format"))
                                    .and_then(Value::as_str),
                                Some("wav" | "mp3")
                            )
                        {
                            return Err(SourceSemanticError::invalid(
                                TransformSemanticUnit::AudioData,
                            ));
                        }
                    }
                    Some("file") => {
                        if deepseek
                            && part.get("file").is_some_and(
                                crate::transform::media::is_valid_deepseek_inline_image_file,
                            )
                        {
                            if part["file"]
                                .get("filename")
                                .is_some_and(|value| !value.is_null())
                            {
                                record_fact(
                                    phase,
                                    TransformSemanticUnit::Metadata,
                                    TransformOutcomeKind::ControlledLossMinor,
                                    TransformAction::Drop,
                                    TransformReasonCode::UnsupportedContent,
                                );
                            }
                            continue;
                        }
                        let Some(file) = part.get("file").and_then(Value::as_object) else {
                            return Err(SourceSemanticError::invalid(
                                TransformSemanticUnit::FileData,
                            ));
                        };
                        let file_data = file.get("file_data").filter(|value| !value.is_null());
                        let file_id = file.get("file_id").filter(|value| !value.is_null());
                        if (file_data.is_some() == file_id.is_some())
                            || file_data.is_some_and(|data| {
                                !data.as_str().is_some_and(is_valid_base64)
                                    || !file
                                        .get("filename")
                                        .and_then(Value::as_str)
                                        .is_some_and(|filename| !filename.trim().is_empty())
                                    || !file
                                        .get("filename")
                                        .and_then(Value::as_str)
                                        .and_then(mime_type_from_filename)
                                        .is_some_and(|mime_type| {
                                            classify_inline_mime(mime_type)
                                                == Some(InlineMediaKind::File)
                                        })
                            })
                            || file_id.is_some_and(|id| {
                                !id.as_str().is_some_and(|id| !id.trim().is_empty())
                            })
                        {
                            return Err(SourceSemanticError::invalid(
                                TransformSemanticUnit::FileData,
                            ));
                        }
                    }
                    _ => {
                        return Err(SourceSemanticError::unknown(
                            TransformSemanticUnit::RequestEnvelope,
                        ));
                    }
                }
            }
        }

        if deepseek
            && role == "tool"
            && message
                .get("reasoning_content")
                .is_some_and(|value| !value.is_null())
        {
            return Err(SourceSemanticError::invalid(
                TransformSemanticUnit::ReasoningContent,
            ));
        }
        if message.get("tool_call_id").is_some() && message.get("content").is_none() {
            record_synthesis(
                phase,
                TransformSemanticUnit::ToolResult,
                TransformReasonCode::SyntheticEnvelope,
            );
        }

        for call in object_array(message, "tool_calls") {
            if call.get("type").and_then(Value::as_str) != Some("function") {
                return Err(SourceSemanticError::unknown(
                    TransformSemanticUnit::ToolCall,
                ));
            }
            let function = call
                .get("function")
                .ok_or_else(|| SourceSemanticError::invalid(TransformSemanticUnit::ToolCall))?;
            require_non_empty_string(function, "name", TransformSemanticUnit::ToolCall)?;
            let arguments = call
                .get("function")
                .and_then(|function| function.get("arguments"))
                .and_then(Value::as_str)
                .ok_or_else(|| SourceSemanticError::invalid(TransformSemanticUnit::ToolCall))?;
            if arguments.trim().is_empty() {
                record_synthesis(
                    phase,
                    TransformSemanticUnit::ToolCall,
                    TransformReasonCode::SyntheticEnvelope,
                );
            } else if !serde_json::from_str::<Value>(arguments)
                .is_ok_and(|arguments| arguments.is_object())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolCall,
                ));
            }
        }
    }
    Ok(())
}
