use super::*;

pub(super) fn normalize_responses_tool_call_ids(data: &mut Value) {
    let Some(items) = data.get_mut("input").and_then(Value::as_array_mut) else {
        return;
    };
    let mut pending = VecDeque::new();
    for (item_index, item) in items.iter_mut().enumerate() {
        let type_name = item.get("type").and_then(Value::as_str);
        match type_name {
            Some("function_call") => {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("function")
                    .to_string();
                let call_id = item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        let id = stable_tool_call_id("responses", item_index, 0, &name);
                        item.as_object_mut()
                            .expect("Responses input item must be an object")
                            .insert("call_id".to_string(), Value::String(id.clone()));
                        record_synthesis(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::ToolCall,
                            TransformReasonCode::SyntheticCorrelationId,
                        );
                        id
                    });
                pending.push_back(call_id);
                if item.get("id").is_none() {
                    item.as_object_mut()
                        .expect("Responses input item must be an object")
                        .insert("id".to_string(), Value::String(format!("fc-{item_index}")));
                }
            }
            Some("function_call_output") => {
                if item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                {
                    let id = pending.pop_front().unwrap_or_else(|| {
                        stable_tool_call_id("responses-output", item_index, 0, "function")
                    });
                    item.as_object_mut()
                        .expect("Responses input item must be an object")
                        .insert("call_id".to_string(), Value::String(id));
                    record_synthesis(
                        TransformPhase::RequestDecode,
                        TransformSemanticUnit::ToolResult,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                } else {
                    consume_pending_tool_call_id(
                        &mut pending,
                        item.get("call_id").and_then(Value::as_str),
                    );
                }
                if item.get("id").is_none() {
                    item.as_object_mut()
                        .expect("Responses input item must be an object")
                        .insert("id".to_string(), Value::String(format!("fco-{item_index}")));
                }
            }
            _ => {}
        }
    }
}

pub(in crate::transform) fn normalize_same_wire_responses_tool_call_ids(data: &mut Value) {
    normalize_responses_tool_call_ids(data);
}

pub(super) fn validate_responses_text_format(format: &Value) -> Result<(), SourceSemanticError> {
    let Some(format) = format.as_object() else {
        return Err(SourceSemanticError::invalid(
            TransformSemanticUnit::StructuredOutput,
        ));
    };
    match format.get("type").and_then(Value::as_str) {
        Some("text" | "json_object") if format.keys().all(|key| key == "type") => Ok(()),
        Some("json_schema") => validate_named_json_schema(Some(format), true),
        Some(_) => Err(SourceSemanticError {
            semantic_unit: TransformSemanticUnit::StructuredOutput,
            reason_code: TransformReasonCode::UnsupportedContent,
        }),
        None => Err(SourceSemanticError::invalid(
            TransformSemanticUnit::StructuredOutput,
        )),
    }
}

pub(super) fn validate_responses_items(
    items: &[Value],
    phase: TransformPhase,
) -> Result<(), SourceSemanticError> {
    validate_responses_items_profile(items, phase, false)
}

pub(super) fn validate_responses_items_profile(
    items: &[Value],
    phase: TransformPhase,
    deepseek: bool,
) -> Result<(), SourceSemanticError> {
    let status_supported = |status: &str| {
        status == "completed" || (phase == TransformPhase::ResponseDecode && status == "incomplete")
    };
    for item in items {
        let type_name = item.get("type").and_then(Value::as_str);
        match type_name {
            Some("message") => {
                let role = item.get("role").and_then(Value::as_str);
                if role == Some("developer") {
                    record_minor_mapping(
                        phase,
                        TransformSemanticUnit::Role,
                        TransformReasonCode::SystemInstructionMerged,
                    );
                }
                if item.get("id").is_none() {
                    record_synthesis(
                        phase,
                        TransformSemanticUnit::Metadata,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                }
                if item
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|status| !status_supported(status))
                {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: TransformReasonCode::UnsupportedContent,
                    });
                }
                for part in object_array(item, "content") {
                    let role = item.get("role").and_then(Value::as_str);
                    let is_media = matches!(
                        part.get("type").and_then(Value::as_str),
                        Some("input_image" | "input_audio" | "input_file")
                    );
                    if is_media && role != Some("user") {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::Role,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    match part.get("type").and_then(Value::as_str) {
                        Some("input_image") => {
                            let image_url = part.get("image_url").filter(|value| !value.is_null());
                            let file_id = part.get("file_id").filter(|value| !value.is_null());
                            if image_url.is_some() == file_id.is_some()
                                || image_url.is_some_and(|url| {
                                    !url.as_str().is_some_and(is_valid_image_reference)
                                })
                                || file_id.is_some_and(|id| {
                                    !id.as_str().is_some_and(|id| !id.trim().is_empty())
                                })
                                || part.get("detail").is_some_and(|detail| {
                                    !detail.is_null()
                                        && !matches!(detail.as_str(), Some("auto" | "low" | "high"))
                                        && !(deepseek && detail.as_str() == Some("original"))
                                })
                            {
                                return Err(SourceSemanticError::invalid(
                                    TransformSemanticUnit::ImageUrl,
                                ));
                            }
                            if file_id.is_some() {
                                record_minor_mapping(
                                    phase,
                                    TransformSemanticUnit::FileId,
                                    TransformReasonCode::UnsupportedContent,
                                );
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
                        Some("input_file") => {
                            let present = ["file_url", "file_id", "file_data"]
                                .into_iter()
                                .filter(|field| {
                                    part.get(*field).is_some_and(|value| !value.is_null())
                                })
                                .collect::<Vec<_>>();
                            if present.len() != 1 {
                                return Err(SourceSemanticError::invalid(
                                    TransformSemanticUnit::FileData,
                                ));
                            }
                            match present[0] {
                                "file_url" => {
                                    let url = part.get("file_url").and_then(Value::as_str);
                                    let filename = part.get("filename").and_then(Value::as_str);
                                    if !url.is_some_and(is_valid_http_url)
                                        || filename
                                            .and_then(mime_type_from_filename)
                                            .or_else(|| url.and_then(mime_type_from_url))
                                            != Some("application/pdf")
                                    {
                                        return Err(SourceSemanticError {
                                            semantic_unit: TransformSemanticUnit::FileUrl,
                                            reason_code: TransformReasonCode::UnsupportedContent,
                                        });
                                    }
                                }
                                "file_id"
                                    if !part
                                        .get("file_id")
                                        .and_then(Value::as_str)
                                        .is_some_and(|id| !id.trim().is_empty()) =>
                                {
                                    return Err(SourceSemanticError::invalid(
                                        TransformSemanticUnit::FileId,
                                    ));
                                }
                                "file_data" => {
                                    let filename = part
                                        .get("filename")
                                        .and_then(Value::as_str)
                                        .filter(|filename| !filename.trim().is_empty());
                                    let Some(file_data) =
                                        part.get("file_data").and_then(Value::as_str)
                                    else {
                                        return Err(SourceSemanticError::invalid(
                                            TransformSemanticUnit::FileData,
                                        ));
                                    };
                                    let valid = if let Some(data_url) =
                                        parse_base64_data_url(file_data)
                                    {
                                        if data_url.has_parameters {
                                            record_minor_drop_with_reason(
                                                    phase,
                                                    TransformSemanticUnit::Metadata,
                                                    TransformReasonCode::MediaDataUrlParametersNotPortable,
                                                );
                                        }
                                        classify_inline_mime(data_url.mime_type)
                                            == Some(InlineMediaKind::File)
                                    } else {
                                        filename.and_then(mime_type_from_filename).is_some_and(
                                            |mime_type| {
                                                classify_inline_mime(mime_type)
                                                    == Some(InlineMediaKind::File)
                                            },
                                        ) && is_valid_base64(file_data)
                                    };
                                    if filename.is_none() || !valid {
                                        return Err(SourceSemanticError::invalid(
                                            TransformSemanticUnit::FileData,
                                        ));
                                    }
                                }
                                _ => {}
                            }
                        }
                        Some(
                            "input_text" | "output_text" | "text" | "summary_text"
                            | "reasoning_text" | "refusal",
                        ) => {}
                        _ => {
                            return Err(SourceSemanticError::unknown(
                                TransformSemanticUnit::ResponsesUnknownItem,
                            ));
                        }
                    }
                }
                if object_array(item, "content").is_empty() {
                    record_no_semantic_output(phase, TransformSemanticUnit::Text);
                }
            }
            Some("function_call") => {
                if item.get("id").is_none() {
                    record_synthesis(
                        phase,
                        TransformSemanticUnit::ToolCall,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                }
                if item
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|status| !status_supported(status))
                {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: TransformReasonCode::UnsupportedContent,
                    });
                }
                require_non_empty_string(item, "name", TransformSemanticUnit::ToolCall)?;
                require_non_empty_string(item, "call_id", TransformSemanticUnit::ToolCall)?;
                let arguments = item
                    .get("arguments")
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
            Some("function_call_output") => {
                if item.get("id").is_none() {
                    record_synthesis(
                        phase,
                        TransformSemanticUnit::ToolResult,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                }
                if item
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|status| !status_supported(status))
                {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: TransformReasonCode::UnsupportedContent,
                    });
                }
                require_non_empty_string(item, "call_id", TransformSemanticUnit::ToolResult)?;
            }
            Some("reasoning") => {}
            None if item.get("role").is_some() && item.get("content").is_some() => {
                let mut expanded = item.clone();
                expanded
                    .as_object_mut()
                    .expect("Responses shorthand message must be an object")
                    .insert("type".to_string(), Value::String("message".to_string()));
                validate_responses_items(std::slice::from_ref(&expanded), phase)?;
            }
            _ => {
                return Err(SourceSemanticError::unknown(
                    TransformSemanticUnit::ResponsesUnknownItem,
                ));
            }
        }
    }
    Ok(())
}
