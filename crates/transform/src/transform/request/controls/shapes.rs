use super::*;

fn invalid(path: &'static str) -> FinalRequestValidationError {
    FinalRequestValidationError {
        path,
        reason: "invalid known message shape",
    }
}

fn object(value: &Value, path: &'static str) -> Result<(), FinalRequestValidationError> {
    value.is_object().then_some(()).ok_or_else(|| invalid(path))
}

fn string(value: Option<&Value>, path: &'static str) -> Result<(), FinalRequestValidationError> {
    value
        .is_some_and(Value::is_string)
        .then_some(())
        .ok_or_else(|| invalid(path))
}

fn name(value: Option<&Value>, path: &'static str) -> Result<(), FinalRequestValidationError> {
    value
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
        .then_some(())
        .ok_or_else(|| invalid(path))
}

fn optional_string(
    value: &Value,
    key: &str,
    path: &'static str,
) -> Result<(), FinalRequestValidationError> {
    if let Some(value) = value.get(key).filter(|value| !value.is_null()) {
        string(Some(value), path)?;
    }
    Ok(())
}

fn array<'a>(
    value: &'a Value,
    path: &'static str,
) -> Result<&'a [Value], FinalRequestValidationError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid(path))
}

fn tagged<'a>(
    value: &'a Value,
    path: &'static str,
) -> Result<&'a str, FinalRequestValidationError> {
    object(value, path)?;
    name(value.get("type"), path)?;
    Ok(value["type"].as_str().expect("validated type"))
}

fn responses_parts(value: &Value) -> Result<(), FinalRequestValidationError> {
    for part in array(value, "/input/*/content")? {
        match tagged(part, "/input/*/content/*")? {
            "input_text" | "text" | "output_text" | "summary_text" | "reasoning_text" => {
                string(part.get("text"), "/input/*/content/*/text")?;
            }
            "refusal" => string(part.get("refusal"), "/input/*/content/*/refusal")?,
            "input_image" => {
                for key in ["image_url", "file_id", "detail"] {
                    optional_string(part, key, "/input/*/content/*/input_image")?;
                }
            }
            "input_file" => {
                for key in ["file_data", "file_url", "file_id", "filename"] {
                    optional_string(part, key, "/input/*/content/*/input_file")?;
                }
            }
            "input_audio" => {
                let audio = part
                    .get("input_audio")
                    .ok_or_else(|| invalid("/input/*/content/*/input_audio"))?;
                object(audio, "/input/*/content/*/input_audio")?;
                string(audio.get("data"), "/input/*/content/*/input_audio/data")?;
                string(audio.get("format"), "/input/*/content/*/input_audio/format")?;
            }
            _ => {} // Future native tags and their business payloads stay opaque.
        }
    }
    Ok(())
}

fn responses(data: &Value) -> Result<(), FinalRequestValidationError> {
    let Some(input) = data.get("input") else {
        return Ok(());
    };
    if input.is_string() {
        return Ok(());
    }
    for item in array(input, "/input")? {
        object(item, "/input/*")?;
        if item.get("type").is_some() {
            name(item.get("type"), "/input/*/type")?;
        }
        let kind = item.get("type").and_then(Value::as_str);
        match kind {
            Some("message") | None if item.get("role").is_some() || kind == Some("message") => {
                name(item.get("role"), "/input/*/role")?;
                if let Some(content) = item.get("content") {
                    if !content.is_string() {
                        responses_parts(content)?;
                    }
                }
            }
            Some("reasoning") => {
                for key in ["summary", "content"] {
                    if let Some(parts) = item.get(key).filter(|parts| !parts.is_null()) {
                        responses_parts(parts)?;
                    }
                }
            }
            Some("function_call") => {
                name(item.get("name"), "/input/*/name")?;
                optional_string(item, "arguments", "/input/*/arguments")?;
            }
            _ => {} // Outputs and unknown item payloads are not generic JSON controls.
        }
    }
    Ok(())
}

fn anthropic_part(block: &Value, nested: bool) -> Result<(), FinalRequestValidationError> {
    let kind = tagged(block, "/messages/*/content/*")?;
    match kind {
        "text" => string(block.get("text"), "/messages/*/content/*/text")?,
        "image" | "document" => {
            super::super::validate_anthropic_media_source(
                kind,
                block.get("source").unwrap_or(&Value::Null),
                true,
            )?;
            optional_string(block, "title", "/messages/*/content/*/title")?;
        }
        "tool_use" if !nested => {
            name(block.get("name"), "/messages/*/content/*/name")?;
            object(
                block.get("input").unwrap_or(&Value::Null),
                "/messages/*/content/*/input",
            )?;
        }
        "thinking" if !nested => {
            string(block.get("thinking"), "/messages/*/content/*/thinking")?;
            optional_string(block, "signature", "/messages/*/content/*/signature")?;
        }
        "tool_result" if !nested => {
            if let Some(content) = block.get("content").filter(|content| content.is_array()) {
                for part in array(content, "/messages/*/content/*/content")? {
                    anthropic_part(part, true)?;
                }
            }
            // Object-valued results remain complete opaque business JSON.
        }
        _ => {}
    }
    Ok(())
}

fn anthropic(data: &Value) -> Result<(), FinalRequestValidationError> {
    if let Some(messages) = data.get("messages") {
        for message in array(messages, "/messages")? {
            object(message, "/messages/*")?;
            name(message.get("role"), "/messages/*/role")?;
            if let Some(content) = message.get("content") {
                if !content.is_string() {
                    for block in array(content, "/messages/*/content")? {
                        anthropic_part(block, false)?;
                    }
                }
            }
        }
    }
    if let Some(system) = data
        .get("system")
        .filter(|system| !system.is_null() && !system.is_string())
    {
        for block in array(system, "/system")? {
            anthropic_part(block, true)?;
        }
    }
    Ok(())
}

fn gemini_content(content: &Value) -> Result<(), FinalRequestValidationError> {
    object(content, "/contents/*")?;
    if content.get("role").is_some() {
        name(content.get("role"), "/contents/*/role")?;
    }
    for part in array(
        content.get("parts").unwrap_or(&Value::Null),
        "/contents/*/parts",
    )? {
        object(part, "/contents/*/parts/*")?;
        if part.as_object().is_some_and(|part| part.is_empty()) {
            return Err(invalid("/contents/*/parts/*"));
        }
        if [
            "text",
            "inlineData",
            "fileData",
            "functionCall",
            "functionResponse",
            "executableCode",
        ]
        .iter()
        .filter(|field| part.get(**field).is_some())
        .count()
            > 1
        {
            return Err(invalid("/contents/*/parts/*"));
        }
        for key in ["thought", "thoughtSignature"] {
            if part.get(key).is_some_and(|value| {
                if value.is_null() {
                    return false;
                }
                if key == "thought" {
                    !value.is_boolean()
                } else {
                    !value.is_string()
                }
            }) {
                return Err(invalid("/contents/*/parts/*"));
            }
        }
        if let Some(text) = part.get("text") {
            string(Some(text), "/contents/*/parts/*/text")?;
        }
        for key in ["functionCall", "functionResponse"] {
            if let Some(function) = part.get(key) {
                let path = if key == "functionCall" {
                    "/contents/*/parts/*/functionCall"
                } else {
                    "/contents/*/parts/*/functionResponse"
                };
                object(function, path)?;
                name(function.get("name"), path)?;
                if let Some(id) = function.get("id").filter(|id| !id.is_null()) {
                    name(Some(id), path)?;
                }
                let field = if key == "functionCall" {
                    "args"
                } else {
                    "response"
                };
                if let Some(value) = function.get(field) {
                    object(value, path)?;
                }
                // Never inspect the keys inside the declared business object.
            }
        }
        if let Some(data) = part.get("inlineData") {
            object(data, "/contents/*/parts/*/inlineData")?;
            name(
                data.get("mimeType"),
                "/contents/*/parts/*/inlineData/mimeType",
            )?;
            if !data
                .get("data")
                .and_then(Value::as_str)
                .is_some_and(crate::transform::media::is_valid_base64)
            {
                return Err(invalid("/contents/*/parts/*/inlineData/data"));
            }
            optional_string(
                data,
                "displayName",
                "/contents/*/parts/*/inlineData/displayName",
            )?;
        }
        if let Some(file) = part.get("fileData") {
            object(file, "/contents/*/parts/*/fileData")?;
            if let Some(mime_type) = file.get("mimeType").filter(|value| !value.is_null()) {
                name(Some(mime_type), "/contents/*/parts/*/fileData/mimeType")?;
            }
            name(file.get("fileUri"), "/contents/*/parts/*/fileData/fileUri")?;
            optional_string(
                file,
                "displayName",
                "/contents/*/parts/*/fileData/displayName",
            )?;
        }
        if let Some(code) = part.get("executableCode") {
            object(code, "/contents/*/parts/*/executableCode")?;
            name(
                code.get("language"),
                "/contents/*/parts/*/executableCode/language",
            )?;
            string(code.get("code"), "/contents/*/parts/*/executableCode/code")?;
        }
    }
    Ok(())
}

pub(in crate::transform::request) fn validate_known_message_shapes(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), FinalRequestValidationError> {
    match protocol {
        DownstreamProtocol::Openai => Ok(()), // Shared provider validator handles this wire.
        DownstreamProtocol::Responses => responses(data),
        DownstreamProtocol::Anthropic => anthropic(data),
        DownstreamProtocol::Gemini => {
            if let Some(contents) = data.get("contents") {
                for content in array(contents, "/contents")? {
                    gemini_content(content)?;
                }
            }
            if let Some(system) = data
                .get("systemInstruction")
                .filter(|system| !system.is_string())
            {
                gemini_content(system)?;
            }
            Ok(())
        }
    }
}
