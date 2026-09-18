use super::*;

pub(super) fn validate_profile(data: &Value, deepseek: bool) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    for item in elements(data, "input") {
        let keys: &[&str] = match item.get("type").and_then(Value::as_str) {
            Some("message") | None if item.get("role").is_some() => {
                &["type", "id", "status", "role", "content"]
            }
            Some("function_call") => &["type", "id", "call_id", "name", "arguments", "status"],
            Some("function_call_output") => &["type", "id", "call_id", "output", "status"],
            Some("reasoning") => &["type", "id", "content", "summary", "encrypted_content"],
            _ => continue,
        };
        fields(item, keys, U::RequestEnvelope)?;
        // Responses item identity/lifecycle have no field on the other request
        // contracts. Same-wire bypass preserves them; cross-wire conversion is
        // allowed only as this explicit, bounded minor loss.
        if item.get("id").is_some_and(|value| !value.is_null()) {
            record_registered_minor_drop(U::Metadata);
        }
        if item.get("type").and_then(Value::as_str) == Some("reasoning") {
            if let Some(encrypted) = item
                .get("encrypted_content")
                .filter(|value| !value.is_null())
            {
                if !encrypted.as_str().is_some_and(str::is_empty) {
                    return Err(unmapped(
                        U::ReasoningContent,
                        TransformReasonCode::UnsupportedReasoning,
                    ));
                }
            }
        }
        for key in ["content", "summary"] {
            for part in elements(item, key) {
                part_controls(part)?;
            }
        }
        if item.get("type").and_then(Value::as_str) == Some("function_call_output") {
            for part in elements(item, "output") {
                match part.get("type").and_then(Value::as_str) {
                    Some("input_text") if deepseek => {
                        fields(part, &["type", "text"], U::ToolResult)?;
                    }
                    Some("input_image") if deepseek => {
                        fields(
                            part,
                            &["type", "image_url", "file_id", "detail"],
                            U::ToolResult,
                        )?;
                    }
                    Some("text" | "output_text") => {
                        fields(part, &["type", "text"], U::ToolResult)?;
                    }
                    Some("file") => {
                        fields(part, &["type", "filename", "file_url"], U::ToolResult)?;
                    }
                    Some("image") => {
                        fields(part, &["type", "image_url", "file_url"], U::ToolResult)?;
                    }
                    _ if part.get("type").is_some() => {
                        return Err(unmapped(
                            U::ToolResult,
                            TransformReasonCode::UnknownSemanticUnit,
                        ));
                    }
                    _ => {} // Untagged JSON business parts remain opaque.
                }
            }
        }
        // arguments and untagged output JSON remain opaque business data.
    }
    for tool in elements(data, "tools") {
        if tool.get("type").and_then(Value::as_str) == Some("function") {
            fields(
                tool,
                &["type", "name", "description", "parameters", "strict"],
                U::ToolDefinitions,
            )?;
        } else {
            hosted_tools::validate(DownstreamProtocol::Responses, tool)?;
        }
    }
    if let Some(choice) = data.get("tool_choice") {
        match choice.get("type").and_then(Value::as_str) {
            Some("function") => fields(choice, &["type", "name"], U::ToolDefinitions)?,
            Some("allowed_tools") => {
                fields(choice, &["type", "tools", "mode"], U::ToolDefinitions)?;
                for tool in elements(choice, "tools") {
                    fields(tool, &["type", "name"], U::ToolDefinitions)?;
                }
            }
            _ => {}
        }
    }
    // No tested cross-contract verbosity mapping currently exists. Keep it raw
    // for same-contract requests; do not silently erase it when splitting text.
    optional_fields(data, "text", &["format"], U::StructuredOutput)?;
    optional_fields(
        data,
        "reasoning",
        &["effort", "summary"],
        U::ReasoningContent,
    )?;
    // text.format/schema already have an explicitly closed source audit.
    Ok(())
}

pub(super) fn validate_explicit_result_values(data: &Value) -> Result<(), TransformFailure> {
    for item in elements(data, "input") {
        if item.get("type").and_then(Value::as_str) != Some("function_call_output") {
            continue;
        }
        for part in elements(item, "output") {
            if part
                .get("type")
                .is_some_and(|value| !value.as_str().is_some_and(|kind| !kind.trim().is_empty()))
            {
                return Err(invalid_explicit_control(TransformSemanticUnit::ToolResult));
            }
            match part.get("type").and_then(Value::as_str) {
                Some("text" | "output_text") => {
                    if !part.get("text").is_some_and(Value::is_string) {
                        return Err(invalid_explicit_control(TransformSemanticUnit::ToolResult));
                    }
                }
                Some("file") => optional_result_strings(part, &["filename", "file_url"])?,
                Some("image") => optional_result_strings(part, &["image_url", "file_url"])?,
                _ => {} // Untagged and unknown business values stay opaque.
            }
        }
    }
    Ok(())
}

fn optional_result_strings(part: &Value, keys: &[&str]) -> Result<(), TransformFailure> {
    if keys.iter().any(|key| {
        part.get(key)
            .is_some_and(|value| !value.is_null() && !value.is_string())
    }) {
        return Err(unmapped(
            TransformSemanticUnit::ToolResult,
            TransformReasonCode::InvalidProtocolShape,
        ));
    }
    Ok(())
}

fn part_controls(part: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    match part.get("type").and_then(Value::as_str) {
        Some("input_text" | "text" | "summary_text" | "reasoning_text") => {
            fields(part, &["type", "text"], U::Text)?
        }
        Some("output_text") => {
            fields(part, &["type", "text", "annotations", "logprobs"], U::Text)?;
            for key in ["annotations", "logprobs"] {
                if let Some(value) = part.get(key).filter(|value| !value.is_null()) {
                    if !value.as_array().is_some_and(Vec::is_empty) {
                        return Err(unmapped(
                            U::Metadata,
                            TransformReasonCode::UnsupportedContent,
                        ));
                    }
                }
            }
        }
        Some("refusal") => fields(part, &["type", "refusal"], U::Refusal)?,
        Some("input_image") => fields(
            part,
            &["type", "image_url", "file_id", "detail"],
            U::ImageUrl,
        )?,
        Some("input_audio") => {
            fields(part, &["type", "input_audio"], U::AudioData)?;
            optional_fields(part, "input_audio", &["data", "format"], U::AudioData)?;
        }
        Some("input_file") => fields(
            part,
            &["type", "filename", "file_url", "file_id", "file_data"],
            U::FileData,
        )?,
        _ => {}
    }
    Ok(())
}

fn unmapped(unit: TransformSemanticUnit, reason: TransformReasonCode) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        unit,
        reason,
        None,
    )
}
