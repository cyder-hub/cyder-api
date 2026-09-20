use super::*;

pub(super) fn invalid_anthropic_request(
    path: &'static str,
    reason: &'static str,
) -> FinalRequestValidationError {
    FinalRequestValidationError { path, reason }
}

pub(super) fn validate_anthropic_system(data: &Value) -> Result<(), FinalRequestValidationError> {
    let Some(system) = data.get("system").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    if system.is_string() {
        return Ok(());
    }
    let Some(blocks) = system.as_array() else {
        return Err(invalid_anthropic_request(
            "/system",
            "must be a string or an array of text blocks",
        ));
    };
    for block in blocks {
        if block.get("type").and_then(Value::as_str) != Some("text")
            || block.get("text").and_then(Value::as_str).is_none()
        {
            return Err(invalid_anthropic_request(
                "/system/*",
                "must be an Anthropic text block",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_anthropic_media_source(
    block_type: &str,
    source: &Value,
    same_wire: bool,
) -> Result<(), FinalRequestValidationError> {
    let Some(source) = source.as_object() else {
        return Err(invalid_anthropic_request(
            "/messages/*/content/*/source",
            "must be an object",
        ));
    };
    match (block_type, source.get("type").and_then(Value::as_str)) {
        ("image", Some("base64")) => {
            let valid_mime = source
                .get("media_type")
                .and_then(Value::as_str)
                .is_some_and(|mime| {
                    matches!(
                        mime,
                        "image/jpeg" | "image/png" | "image/gif" | "image/webp"
                    )
                });
            let valid_data = source
                .get("data")
                .and_then(Value::as_str)
                .is_some_and(crate::transform::media::is_valid_base64);
            if !valid_mime || !valid_data {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*/source",
                    "image base64 sources require a supported media_type and valid base64 data",
                ));
            }
        }
        ("image", Some("url")) => {
            if !source
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(crate::transform::media::is_valid_http_url)
            {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*/source/url",
                    "must be an HTTP or HTTPS URL",
                ));
            }
        }
        ("document", Some("base64")) => {
            let valid_mime = source
                .get("media_type")
                .and_then(Value::as_str)
                .is_some_and(|mime| {
                    if same_wire {
                        crate::transform::media::classify_inline_mime(mime)
                            == Some(crate::transform::media::InlineMediaKind::File)
                    } else {
                        mime == "application/pdf"
                    }
                });
            let valid_data = source
                .get("data")
                .and_then(Value::as_str)
                .is_some_and(crate::transform::media::is_valid_base64);
            if !valid_mime || !valid_data {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*/source",
                    "document base64 sources require a supported media_type and valid base64 data",
                ));
            }
        }
        ("document", Some("url")) => {
            if !source
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(crate::transform::media::is_valid_http_url)
            {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*/source/url",
                    "must be an HTTP or HTTPS URL",
                ));
            }
        }
        ("document", Some("text")) => {
            let supported_mime = source
                .get("media_type")
                .and_then(Value::as_str)
                .is_some_and(|mime| {
                    if same_wire {
                        matches!(
                            mime,
                            "text/plain" | "text/markdown" | "text/csv" | "application/json"
                        )
                    } else {
                        mime == "text/plain"
                    }
                });
            if !supported_mime || source.get("data").and_then(Value::as_str).is_none() {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*/source",
                    "text documents require supported UTF-8 media_type and string data",
                ));
            }
        }
        (_, Some("file")) if same_wire => {
            if !source
                .get("file_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.trim().is_empty())
            {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*/source/file_id",
                    "must be a non-empty string",
                ));
            }
        }
        (_, Some(_)) if same_wire => {}
        _ => {
            return Err(invalid_anthropic_request(
                "/messages/*/content/*/source/type",
                "is not a portable Anthropic media source",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_final_anthropic_tools(
    data: &Value,
    same_wire: bool,
) -> Result<(BTreeSet<String>, bool), FinalRequestValidationError> {
    let Some(tools) = data.get("tools").filter(|value| !value.is_null()) else {
        return Ok((BTreeSet::new(), false));
    };
    let Some(tools) = tools.as_array() else {
        return Err(invalid_anthropic_request(
            "/tools",
            "must be an array when present",
        ));
    };
    let mut names = BTreeSet::new();
    for tool in tools {
        let Some(tool) = tool.as_object() else {
            return Err(invalid_anthropic_request("/tools/*", "must be an object"));
        };
        if tool.get("type").is_some() {
            if same_wire
                && tool
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| !kind.trim().is_empty())
            {
                if let Some(name) = tool
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                {
                    if !names.insert(name.to_string()) {
                        return Err(invalid_anthropic_request(
                            "/tools/*/name",
                            "tool names must be unique",
                        ));
                    }
                }
                continue;
            }
            return Err(invalid_anthropic_request(
                "/tools/*/type",
                "non-portable Anthropic tools are only allowed on same-wire requests",
            ));
        }
        let Some(name) = tool
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            return Err(invalid_anthropic_request(
                "/tools/*/name",
                "must be a non-empty string",
            ));
        };
        if !names.insert(name.to_string()) {
            return Err(invalid_anthropic_request(
                "/tools/*/name",
                "tool names must be unique",
            ));
        }
        if !tool.get("input_schema").is_some_and(Value::is_object) {
            return Err(invalid_anthropic_request(
                "/tools/*/input_schema",
                "must be a JSON object",
            ));
        }
        if tool
            .get("description")
            .is_some_and(|value| !value.is_null() && !value.is_string())
            || tool
                .get("strict")
                .is_some_and(|value| !value.is_null() && !value.is_boolean())
        {
            return Err(invalid_anthropic_request(
                "/tools/*",
                "description must be a string and strict must be a boolean when present",
            ));
        }
    }
    Ok((names, !tools.is_empty()))
}

pub(super) fn validate_final_anthropic_tool_choice(
    data: &Value,
    tool_names: &BTreeSet<String>,
    has_tools: bool,
) -> Result<(), FinalRequestValidationError> {
    let Some(choice) = data.get("tool_choice").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let Some(choice) = choice.as_object() else {
        return Err(invalid_anthropic_request(
            "/tool_choice",
            "must be an object when present",
        ));
    };
    let choice_type = choice.get("type").and_then(Value::as_str);
    if !matches!(choice_type, Some("none" | "auto" | "any" | "tool")) {
        return Err(invalid_anthropic_request(
            "/tool_choice/type",
            "must be none, auto, any, or tool",
        ));
    }
    if choice
        .get("disable_parallel_tool_use")
        .is_some_and(|value| !value.is_null() && !value.is_boolean())
    {
        return Err(invalid_anthropic_request(
            "/tool_choice/disable_parallel_tool_use",
            "must be a boolean when present",
        ));
    }
    if choice_type == Some("tool") {
        let Some(name) = choice.get("name").and_then(Value::as_str) else {
            return Err(invalid_anthropic_request(
                "/tool_choice/name",
                "named tool choice requires a name",
            ));
        };
        if !tool_names.contains(name) {
            return Err(invalid_anthropic_request(
                "/tool_choice/name",
                "must reference a declared portable tool",
            ));
        }
    } else if choice.get("name").is_some_and(|value| !value.is_null()) {
        return Err(invalid_anthropic_request(
            "/tool_choice/name",
            "is only valid for named tool choice",
        ));
    }
    if !has_tools && choice_type != Some("none") {
        return Err(invalid_anthropic_request(
            "/tool_choice",
            "requires at least one declared portable tool",
        ));
    }
    Ok(())
}

fn validate_final_anthropic_reasoning_and_output_profile(
    data: &Value,
    same_wire: bool,
    siliconflow: bool,
) -> Result<(), FinalRequestValidationError> {
    let max_tokens = data
        .get("max_tokens")
        .and_then(Value::as_u64)
        .expect("Anthropic max_tokens must be validated before reasoning configuration");
    let thinking_type = match data.get("thinking").filter(|value| !value.is_null()) {
        None => None,
        Some(thinking) => {
            let Some(thinking) = thinking.as_object() else {
                return Err(invalid_anthropic_request(
                    "/thinking",
                    "must be an object when present",
                ));
            };
            let kind = thinking.get("type").and_then(Value::as_str);
            if !matches!(kind, Some("adaptive" | "enabled" | "disabled"))
                || siliconflow && kind == Some("adaptive")
            {
                return Err(invalid_anthropic_request(
                    "/thinking/type",
                    "must be adaptive, enabled, or disabled",
                ));
            }
            let budget = thinking
                .get("budget_tokens")
                .filter(|value| !value.is_null());
            if kind == Some("enabled") {
                let valid = if siliconflow {
                    budget.and_then(Value::as_u64).is_some()
                } else {
                    budget
                        .and_then(Value::as_u64)
                        .is_some_and(|value| value >= 1024 && value < max_tokens)
                };
                if !valid {
                    return Err(invalid_anthropic_request(
                        "/thinking/budget_tokens",
                        if siliconflow {
                            "enabled thinking requires a non-negative integer budget"
                        } else {
                            "enabled thinking requires a budget of at least 1024 tokens and less than max_tokens"
                        },
                    ));
                }
            } else if budget.is_some() {
                return Err(invalid_anthropic_request(
                    "/thinking/budget_tokens",
                    "is only valid for enabled thinking",
                ));
            }
            if thinking.get("display").is_some_and(|value| {
                !value.is_null() && !matches!(value.as_str(), Some("summarized" | "omitted"))
            }) {
                return Err(invalid_anthropic_request(
                    "/thinking/display",
                    "must be summarized or omitted when present",
                ));
            }
            kind
        }
    };

    if let Some(output) = data.get("output_config").filter(|value| !value.is_null()) {
        let Some(output) = output.as_object() else {
            return Err(invalid_anthropic_request(
                "/output_config",
                "must be an object when present",
            ));
        };
        if !same_wire
            && output
                .keys()
                .any(|key| !matches!(key.as_str(), "effort" | "format"))
        {
            return Err(invalid_anthropic_request(
                "/output_config",
                "cross-wire output_config only supports effort and format",
            ));
        }
        if output.get("effort").is_some_and(|value| {
            !value.is_null()
                && !matches!(
                    value.as_str(),
                    Some("low" | "medium" | "high" | "xhigh" | "max")
                )
        }) {
            return Err(invalid_anthropic_request(
                "/output_config/effort",
                "must be a supported qualitative effort",
            ));
        }
        if thinking_type == Some("disabled")
            && output.get("effort").is_some_and(|value| !value.is_null())
        {
            return Err(invalid_anthropic_request(
                "/output_config/effort",
                "cannot be combined with disabled thinking",
            ));
        }
        if let Some(format) = output.get("format").filter(|value| !value.is_null()) {
            let Some(format) = format.as_object() else {
                return Err(invalid_anthropic_request(
                    "/output_config/format",
                    "must be an object when present",
                ));
            };
            if !same_wire
                && format
                    .keys()
                    .any(|key| !matches!(key.as_str(), "type" | "schema"))
            {
                return Err(invalid_anthropic_request(
                    "/output_config/format",
                    "cross-wire json_schema format only supports type and schema",
                ));
            }
            if format.get("type").and_then(Value::as_str) != Some("json_schema")
                || !format.get("schema").is_some_and(Value::is_object)
            {
                return Err(invalid_anthropic_request(
                    "/output_config/format",
                    "must be json_schema with an object schema",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn validate_final_anthropic_messages(
    data: &Value,
    same_wire: bool,
) -> Result<(), FinalRequestValidationError> {
    let Some(messages) = data.get("messages").and_then(Value::as_array) else {
        return Err(invalid_anthropic_request("/messages", "must be an array"));
    };
    if messages.is_empty() {
        return Err(invalid_anthropic_request(
            "/messages",
            "must contain at least one message",
        ));
    }
    let mut tool_uses = BTreeSet::new();
    let mut tool_results = BTreeSet::new();
    for message in messages {
        let Some(message) = message.as_object() else {
            return Err(invalid_anthropic_request(
                "/messages/*",
                "must be an object",
            ));
        };
        let role = message.get("role").and_then(Value::as_str);
        if !matches!(role, Some("user" | "assistant")) {
            return Err(invalid_anthropic_request(
                "/messages/*/role",
                "must be user or assistant",
            ));
        }
        let Some(content) = message.get("content") else {
            return Err(invalid_anthropic_request(
                "/messages/*/content",
                "is required",
            ));
        };
        if content.is_string() {
            continue;
        }
        let Some(blocks) = content.as_array().filter(|blocks| !blocks.is_empty()) else {
            return Err(invalid_anthropic_request(
                "/messages/*/content",
                "must be a string or non-empty block array",
            ));
        };
        let mut saw_non_tool_result = false;
        for block in blocks {
            let Some(block) = block.as_object() else {
                return Err(invalid_anthropic_request(
                    "/messages/*/content/*",
                    "must be an object",
                ));
            };
            let block_type = block.get("type").and_then(Value::as_str);
            match block_type {
                Some("text") => {
                    saw_non_tool_result = true;
                    if block.get("text").and_then(Value::as_str).is_none() {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*/text",
                            "must be a string",
                        ));
                    }
                }
                Some("image" | "document") if role == Some("user") => {
                    saw_non_tool_result = true;
                    validate_anthropic_media_source(
                        block_type.expect("matched block type"),
                        block.get("source").unwrap_or(&Value::Null),
                        same_wire,
                    )?;
                }
                Some("tool_use") if role == Some("assistant") => {
                    saw_non_tool_result = true;
                    let Some(id) = block
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.trim().is_empty())
                    else {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*/id",
                            "tool_use id must be a non-empty string",
                        ));
                    };
                    if !tool_uses.insert(id.to_string()) {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*/id",
                            "tool_use ids must be unique",
                        ));
                    }
                    if !block
                        .get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|name| !name.trim().is_empty())
                        || !block.get("input").is_some_and(Value::is_object)
                    {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*",
                            "tool_use requires a name and object input",
                        ));
                    }
                }
                Some("tool_result") if role == Some("user") => {
                    if let Some(parts) = block.get("content").and_then(Value::as_array) {
                        for part in parts {
                            match part.get("type").and_then(Value::as_str) {
                                Some("text") if part.get("text").is_some_and(Value::is_string) => {}
                                Some(kind @ ("image" | "document")) => {
                                    validate_anthropic_media_source(
                                        kind,
                                        part.get("source").unwrap_or(&Value::Null),
                                        same_wire,
                                    )
                                    .map_err(|error| {
                                        invalid_anthropic_request(
                                            "/messages/*/content/*/content/*/source",
                                            error.reason,
                                        )
                                    })?
                                }
                                Some("text") | None => {
                                    return Err(invalid_anthropic_request(
                                        "/messages/*/content/*/content/*",
                                        "must be a typed content block with valid known values",
                                    ));
                                }
                                Some(_) if same_wire => {}
                                _ => {
                                    return Err(invalid_anthropic_request(
                                        "/messages/*/content/*/content/*/type",
                                        "is not portable nested tool content",
                                    ));
                                }
                            }
                        }
                    }
                    if saw_non_tool_result {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content",
                            "tool_result blocks must precede other user content",
                        ));
                    }
                    let Some(id) = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.trim().is_empty())
                    else {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*/tool_use_id",
                            "must be a non-empty string",
                        ));
                    };
                    if !tool_uses.contains(id) || !tool_results.insert(id.to_string()) {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*/tool_use_id",
                            "must uniquely reference an earlier tool_use",
                        ));
                    }
                    if block
                        .get("is_error")
                        .is_some_and(|value| !value.is_null() && !value.is_boolean())
                    {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*/is_error",
                            "must be a boolean when present",
                        ));
                    }
                }
                Some("thinking") if role == Some("assistant") => {
                    saw_non_tool_result = true;
                    if block.get("thinking").and_then(Value::as_str).is_none()
                        || block
                            .get("signature")
                            .is_some_and(|value| !value.is_null() && !value.is_string())
                    {
                        return Err(invalid_anthropic_request(
                            "/messages/*/content/*",
                            "thinking blocks require string thinking and optional string signature",
                        ));
                    }
                }
                Some(_) if same_wire => {
                    saw_non_tool_result = true;
                }
                _ => {
                    return Err(invalid_anthropic_request(
                        "/messages/*/content/*/type",
                        "is not valid for the message role or target wire",
                    ));
                }
            }
        }
    }
    if tool_uses != tool_results {
        return Err(invalid_anthropic_request(
            "/messages",
            "every tool_use must have exactly one later tool_result",
        ));
    }
    Ok(())
}

pub(super) fn validate_final_anthropic_request(
    data: &Value,
    same_wire: bool,
) -> Result<(), FinalRequestValidationError> {
    validate_final_anthropic_request_profile(data, same_wire, false)
}

pub(super) fn validate_final_siliconflow_messages_request(
    data: &Value,
    same_wire: bool,
) -> Result<(), FinalRequestValidationError> {
    validate_final_anthropic_request_profile(data, same_wire, true)
}

fn validate_final_anthropic_request_profile(
    data: &Value,
    same_wire: bool,
    siliconflow: bool,
) -> Result<(), FinalRequestValidationError> {
    require_non_empty_string(data, "/model", "model")?;
    let max_tokens = data.get("max_tokens").and_then(Value::as_u64);
    if !max_tokens.is_some_and(|value| value > 0 && value <= u32::MAX as u64) {
        return Err(invalid_anthropic_request(
            "/max_tokens",
            "must be a positive u32 integer",
        ));
    }
    if data
        .get("stream")
        .is_some_and(|value| !value.is_null() && !value.is_boolean())
    {
        return Err(invalid_anthropic_request(
            "/stream",
            "must be a boolean when present",
        ));
    }
    if data.get("stop_sequences").is_some_and(|value| {
        !value.is_null()
            && !value.as_array().is_some_and(|values| {
                values
                    .iter()
                    .all(|value| value.as_str().is_some_and(|value| !value.is_empty()))
            })
    }) {
        return Err(invalid_anthropic_request(
            "/stop_sequences",
            "must be an array of non-empty strings when present",
        ));
    }
    for (field, path, min, max) in [
        (
            "temperature",
            "/temperature",
            0.0,
            if siliconflow { 2.0 } else { 1.0 },
        ),
        ("top_p", "/top_p", 0.0, 1.0),
    ] {
        if data.get(field).is_some_and(|value| {
            !value.is_null()
                && !value
                    .as_f64()
                    .is_some_and(|value| value.is_finite() && value >= min && value <= max)
        }) {
            return Err(invalid_anthropic_request(
                path,
                "must be a finite number in the supported range",
            ));
        }
    }
    if data.get("top_k").is_some_and(|value| {
        !value.is_null()
            && if siliconflow {
                !value
                    .as_f64()
                    .is_some_and(|value| value.is_finite() && (0.0..=100.0).contains(&value))
            } else {
                !value
                    .as_u64()
                    .is_some_and(|value| value > 0 && value <= u32::MAX as u64)
            }
    }) {
        return Err(invalid_anthropic_request(
            "/top_k",
            "must be a positive u32 integer when present",
        ));
    }
    if data
        .get("metadata")
        .is_some_and(|value| !value.is_null() && !value.is_object())
    {
        return Err(invalid_anthropic_request(
            "/metadata",
            "must be an object when present",
        ));
    }
    validate_anthropic_system(data)?;
    validate_final_anthropic_messages(data, same_wire)?;
    let (tool_names, has_tools) = validate_final_anthropic_tools(data, same_wire)?;
    validate_final_anthropic_tool_choice(data, &tool_names, has_tools)?;
    validate_final_anthropic_reasoning_and_output_profile(data, same_wire, siliconflow)
}
