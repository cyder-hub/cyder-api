use super::*;

pub(super) fn normalize_anthropic_tool_call_ids(data: &mut Value) {
    let Some(messages) = data.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    let mut pending = VecDeque::new();
    for (message_index, message) in messages.iter_mut().enumerate() {
        let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        for (block_index, block) in blocks.iter_mut().enumerate() {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("function")
                        .to_string();
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| {
                            let id =
                                stable_tool_call_id("anthropic", message_index, block_index, &name);
                            block
                                .as_object_mut()
                                .expect("Anthropic content block must be an object")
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
                Some("tool_result")
                    if block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty) =>
                {
                    let id = pending.pop_front().unwrap_or_else(|| {
                        stable_tool_call_id(
                            "anthropic-result",
                            message_index,
                            block_index,
                            "function",
                        )
                    });
                    block
                        .as_object_mut()
                        .expect("Anthropic content block must be an object")
                        .insert("tool_use_id".to_string(), Value::String(id));
                    record_synthesis(
                        TransformPhase::RequestDecode,
                        TransformSemanticUnit::ToolResult,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                }
                Some("tool_result") => consume_pending_tool_call_id(
                    &mut pending,
                    block.get("tool_use_id").and_then(Value::as_str),
                ),
                _ => {}
            }
        }
    }
}

pub(super) fn validate_anthropic_messages(
    messages: &[Value],
    deepseek_thinking_history: bool,
) -> Result<(), SourceSemanticError> {
    for message in messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(role, "user" | "assistant") {
            return Err(SourceSemanticError::unknown(TransformSemanticUnit::Role));
        }

        let Some(content) = message.get("content") else {
            return Err(SourceSemanticError::invalid(TransformSemanticUnit::Text));
        };
        if content.is_string() {
            continue;
        }
        let Some(blocks) = content.as_array() else {
            return Err(SourceSemanticError::invalid(TransformSemanticUnit::Text));
        };
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("thinking") if deepseek_thinking_history && role == "assistant" => {
                    if !block.get("thinking").is_some_and(Value::is_string)
                        || block.as_object().is_none_or(|object| {
                            object.keys().any(|key| {
                                !matches!(key.as_str(), "type" | "thinking" | "signature")
                            })
                        })
                    {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::ReasoningContent,
                        ));
                    }
                    if block
                        .get("signature")
                        .is_some_and(|signature| !signature.is_null())
                    {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::ReasoningContent,
                            reason_code: TransformReasonCode::UnsupportedReasoning,
                        });
                    }
                }
                Some("text") => {
                    if block.get("text").and_then(Value::as_str).is_none() {
                        return Err(SourceSemanticError::invalid(TransformSemanticUnit::Text));
                    }
                    if block.get("citations").is_some() {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::Metadata,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    if block.get("cache_control").is_some() {
                        record_minor_drop(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::Metadata,
                        );
                    }
                }
                Some("image") => {
                    if role != "user" {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::Role,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    let source = block.get("source").ok_or_else(|| {
                        SourceSemanticError::invalid(TransformSemanticUnit::ImageData)
                    })?;
                    let source_type = source.get("type").and_then(Value::as_str);
                    if !matches!(source_type, Some("base64") | Some("url")) {
                        return Err(SourceSemanticError::unknown(
                            TransformSemanticUnit::ImageData,
                        ));
                    }
                    let required_fields_present = match source_type {
                        Some("base64") => {
                            source
                                .get("media_type")
                                .and_then(Value::as_str)
                                .is_some_and(|mime_type| {
                                    classify_inline_mime(mime_type) == Some(InlineMediaKind::Image)
                                })
                                && source
                                    .get("data")
                                    .and_then(Value::as_str)
                                    .is_some_and(is_valid_base64)
                        }
                        Some("url") => source
                            .get("url")
                            .and_then(Value::as_str)
                            .is_some_and(is_valid_image_reference),
                        _ => false,
                    };
                    if !required_fields_present {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::ImageData,
                        ));
                    }
                    if block.get("cache_control").is_some() {
                        record_minor_drop(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::Metadata,
                        );
                    }
                }
                Some("document") => {
                    if role != "user" {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::Role,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    let source = block.get("source").ok_or_else(|| {
                        SourceSemanticError::invalid(TransformSemanticUnit::FileData)
                    })?;
                    if source.get("type").and_then(Value::as_str) != Some("base64")
                        || source.get("media_type").and_then(Value::as_str).is_none_or(
                            |mime_type| {
                                classify_inline_mime(mime_type) != Some(InlineMediaKind::File)
                            },
                        )
                        || !source
                            .get("data")
                            .and_then(Value::as_str)
                            .is_some_and(is_valid_base64)
                    {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::FileData,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    if block
                        .get("title")
                        .is_some_and(|title| !title.is_string() && !title.is_null())
                    {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::Metadata,
                        ));
                    }
                    if !block
                        .get("title")
                        .and_then(Value::as_str)
                        .is_some_and(|title| !title.trim().is_empty())
                    {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::FileData,
                        ));
                    }
                    if block.get("context").is_some() || block.get("citations").is_some() {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::FileData,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    if block.get("cache_control").is_some() {
                        record_minor_drop(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::Metadata,
                        );
                    }
                }
                Some("tool_use") if role == "assistant" => {
                    require_non_empty_string(block, "id", TransformSemanticUnit::ToolCall)?;
                    require_non_empty_string(block, "name", TransformSemanticUnit::ToolCall)?;
                    if !block.get("input").is_some_and(Value::is_object) {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::ToolCall,
                        ));
                    }
                }
                Some("tool_result") if role == "user" => {
                    // Nested blocks were raw-validated before decode. Their
                    // registered cache hint omission needs the same provenance
                    // as ordinary content blocks, not an untracked JSON drop.
                    for part in object_array(block, "content") {
                        if part
                            .get("cache_control")
                            .is_some_and(|hint| !hint.is_null())
                        {
                            record_minor_drop(
                                TransformPhase::RequestDecode,
                                TransformSemanticUnit::Metadata,
                            );
                        }
                    }
                    require_non_empty_string(
                        block,
                        "tool_use_id",
                        TransformSemanticUnit::ToolResult,
                    )?;
                    if block
                        .get("is_error")
                        .is_some_and(|value| !value.is_boolean() && !value.is_null())
                    {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::ToolResult,
                        ));
                    }
                    if block.get("content").is_none() {
                        record_synthesis(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::ToolResult,
                            TransformReasonCode::SyntheticEnvelope,
                        );
                    }
                }
                Some("tool_use" | "tool_result") => {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolRoleMessage,
                    ));
                }
                _ => {
                    return Err(SourceSemanticError::unknown(
                        TransformSemanticUnit::RequestEnvelope,
                    ));
                }
            }
        }
    }
    Ok(())
}
