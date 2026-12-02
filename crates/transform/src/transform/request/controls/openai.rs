use super::*;

pub(super) fn validate(data: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    for message in elements(data, "messages") {
        if message.get("role").and_then(Value::as_str) != Some("tool")
            && message.get("name").is_some_and(|name| !name.is_null())
        {
            // Participant names affect message interpretation. There is no
            // declared mapping to the other three contracts; do not erase one
            // as unreported metadata. Native requests never enter this walk.
            return Err(transform_failure(
                TransformFailureOrigin::DownstreamInput,
                TransformPhase::RequestDecode,
                U::Role,
                TransformReasonCode::UnsupportedContent,
                None,
            ));
        }
        fields(
            message,
            &[
                "role",
                "content",
                "reasoning_content",
                "tool_calls",
                "name",
                "tool_call_id",
                "refusal",
            ],
            U::RequestEnvelope,
        )?;
        for part in elements(message, "content") {
            match part.get("type").and_then(Value::as_str) {
                Some("text") => fields(part, &["type", "text"], U::Text)?,
                Some("image_url") => {
                    fields(part, &["type", "image_url"], U::ImageUrl)?;
                    optional_fields(part, "image_url", &["url", "detail"], U::ImageUrl)?;
                }
                Some("input_audio") => {
                    fields(part, &["type", "input_audio"], U::AudioData)?;
                    optional_fields(part, "input_audio", &["data", "format"], U::AudioData)?;
                }
                Some("file") => {
                    fields(part, &["type", "file"], U::FileData)?;
                    optional_fields(
                        part,
                        "file",
                        &["file_data", "file_id", "filename"],
                        U::FileData,
                    )?;
                }
                _ => {} // Unknown tags already fail closed in the source audit.
            }
        }
        for call in elements(message, "tool_calls") {
            fields(call, &["id", "type", "function"], U::ToolCall)?;
            // The arguments string is client business JSON, not controls.
            optional_fields(call, "function", &["name", "arguments"], U::ToolCall)?;
        }
    }
    for tool in elements(data, "tools") {
        if tool.get("type").and_then(Value::as_str) == Some("function") {
            fields(tool, &["type", "function"], U::ToolDefinitions)?;
            // parameters is an opaque JSON Schema, including arbitrary names.
            optional_fields(
                tool,
                "function",
                &["name", "description", "parameters", "strict"],
                U::ToolDefinitions,
            )?;
        } else {
            hosted_tools::validate(DownstreamProtocol::Openai, tool)?;
        }
    }
    if let Some(choice) = data.get("tool_choice") {
        match choice.get("type").and_then(Value::as_str) {
            Some("function") => {
                fields(choice, &["type", "function"], U::ToolDefinitions)?;
                optional_fields(choice, "function", &["name"], U::ToolDefinitions)?;
            }
            Some("allowed_tools") => {
                fields(choice, &["type", "allowed_tools"], U::ToolDefinitions)?;
                if let Some(allowed) = choice.get("allowed_tools") {
                    fields(allowed, &["mode", "tools"], U::ToolDefinitions)?;
                    for tool in elements(allowed, "tools") {
                        fields(tool, &["type", "function"], U::ToolDefinitions)?;
                        optional_fields(tool, "function", &["name"], U::ToolDefinitions)?;
                    }
                }
            }
            _ => {}
        }
    }
    optional_fields(data, "stream_options", &["include_usage"], U::Usage)?;
    // response_format/json_schema are already explicitly closed by source audit.
    Ok(())
}
