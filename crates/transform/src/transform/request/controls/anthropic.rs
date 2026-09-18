use super::*;

pub(super) fn validate(data: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    for message in elements(data, "messages") {
        fields(message, &["role", "content"], U::RequestEnvelope)?;
        for block in elements(message, "content") {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => fields(
                    block,
                    &["type", "text", "cache_control", "citations"],
                    U::Text,
                )?,
                Some("image") => {
                    fields(block, &["type", "source", "cache_control"], U::ImageData)?;
                    source(block, U::ImageData)?;
                }
                Some("document") => {
                    fields(
                        block,
                        &[
                            "type",
                            "source",
                            "title",
                            "context",
                            "citations",
                            "cache_control",
                        ],
                        U::FileData,
                    )?;
                    source(block, U::FileData)?;
                    if block.get("citations").is_some_and(|value| !value.is_null())
                        || block.get("context").is_some_and(|value| {
                            !value.is_null() && !value.as_str().is_some_and(str::is_empty)
                        })
                    {
                        return Err(transform_failure(
                            TransformFailureOrigin::DownstreamInput,
                            TransformPhase::RequestDecode,
                            U::Metadata,
                            TransformReasonCode::UnsupportedContent,
                            None,
                        ));
                    }
                }
                Some("tool_use") => fields(block, &["type", "id", "name", "input"], U::ToolCall)?,
                Some("tool_result") => {
                    fields(
                        block,
                        &["type", "tool_use_id", "content", "is_error"],
                        U::ToolResult,
                    )?;
                    for part in elements(block, "content") {
                        tool_content_controls(part)?;
                    }
                }
                _ => {} // Unknown/redacted reasoning blocks already fail closed.
            }
            cache_hint(block)?;
            // input and object-valued result data are opaque; declared content
            // array positions are protocol blocks, not business JSON recipes.
        }
    }
    for block in elements(data, "system") {
        fields(
            block,
            &["type", "text", "cache_control"],
            U::RequestEnvelope,
        )?;
        cache_hint(block)?;
    }
    for tool in elements(data, "tools") {
        if tool.get("type").is_none() {
            fields(
                tool,
                &["name", "description", "input_schema", "strict"],
                U::ToolDefinitions,
            )?;
        } else {
            hosted_tools::validate(DownstreamProtocol::Anthropic, tool)?;
        }
    }
    optional_fields(
        data,
        "tool_choice",
        &["type", "name", "disable_parallel_tool_use"],
        U::ToolDefinitions,
    )?;
    // thinking and output_config.format already have explicit closed checks.
    optional_fields(
        data,
        "output_config",
        &["effort", "format"],
        U::ReasoningContent,
    )?;
    Ok(())
}

pub(super) fn validate_explicit_result_values(data: &Value) -> Result<(), TransformFailure> {
    for message in elements(data, "messages") {
        for block in elements(message, "content") {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            for part in elements(block, "content") {
                let Some(kind) = part
                    .get("type")
                    .and_then(Value::as_str)
                    .filter(|kind| !kind.trim().is_empty())
                else {
                    return Err(invalid_explicit_control(TransformSemanticUnit::ToolResult));
                };
                match kind {
                    "text" if !part.get("text").is_some_and(Value::is_string) => {
                        return Err(invalid_explicit_control(TransformSemanticUnit::ToolResult));
                    }
                    "image" | "document" => {
                        if super::super::validate_anthropic_media_source(
                            kind,
                            part.get("source").unwrap_or(&Value::Null),
                            true,
                        )
                        .is_err()
                            || part
                                .get("title")
                                .is_some_and(|title| !title.is_null() && !title.is_string())
                        {
                            return Err(invalid_explicit_control(
                                TransformSemanticUnit::ToolResult,
                            ));
                        }
                    }
                    _ => {} // Native open structures retain future tagged blocks.
                }
            }
        }
    }
    Ok(())
}

fn tool_content_controls(part: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    let kind = part.get("type").and_then(Value::as_str).unwrap_or_default();
    match kind {
        "text" => {
            fields(
                part,
                &["type", "text", "cache_control", "citations"],
                U::ToolResult,
            )?;
            if part.get("citations").is_some() {
                return Err(unmapped_tool_content());
            }
        }
        "image" | "document" => {
            let allowed: &[&str] = if kind == "image" {
                &["type", "source", "cache_control"]
            } else {
                &[
                    "type",
                    "source",
                    "title",
                    "context",
                    "citations",
                    "cache_control",
                ]
            };
            fields(part, allowed, U::ToolResult)?;
            source(part, U::ToolResult)?;
            let source_type = part.pointer("/source/type").and_then(Value::as_str);
            if !matches!(source_type, Some("base64" | "url"))
                || kind == "document"
                    && source_type == Some("base64")
                    && part.pointer("/source/media_type").and_then(Value::as_str)
                        != Some("application/pdf")
                || part.get("context").is_some_and(|value| {
                    !value.is_null() && !value.as_str().is_some_and(str::is_empty)
                })
                || part.get("citations").is_some_and(|value| !value.is_null())
            {
                return Err(unmapped_tool_content());
            }
        }
        _ => {
            return Err(transform_failure(
                TransformFailureOrigin::DownstreamInput,
                TransformPhase::RequestDecode,
                U::ToolResult,
                TransformReasonCode::UnknownSemanticUnit,
                None,
            ));
        }
    }
    cache_hint(part)
}

fn unmapped_tool_content() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::ToolResult,
        TransformReasonCode::UnsupportedContent,
        None,
    )
}

fn cache_hint(block: &Value) -> Result<(), TransformFailure> {
    let Some(hint) = block.get("cache_control").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    fields(hint, &["type", "ttl"], TransformSemanticUnit::Metadata)?;
    if !hint.is_object()
        || hint.get("type").and_then(Value::as_str) != Some("ephemeral")
        || hint
            .get("ttl")
            .is_some_and(|ttl| !ttl.as_str().is_some_and(|ttl| matches!(ttl, "5m" | "1h")))
    {
        return Err(invalid_explicit_control(TransformSemanticUnit::Metadata));
    }
    Ok(())
}

fn source(block: &Value, unit: TransformSemanticUnit) -> Result<(), TransformFailure> {
    if let Some(source) = block.get("source") {
        match source.get("type").and_then(Value::as_str) {
            Some("base64") => fields(source, &["type", "media_type", "data"], unit)?,
            Some("url") => fields(source, &["type", "url"], unit)?,
            _ => {}
        }
    }
    Ok(())
}
