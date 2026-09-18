use super::*;

pub(super) fn validate(data: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    for content in elements(data, "contents") {
        fields(content, &["role", "parts"], U::RequestEnvelope)?;
        parts(content)?;
    }
    if let Some(system) = data.get("systemInstruction") {
        fields(system, &["parts"], U::RequestEnvelope)?;
        parts(system)?;
    }
    for tool in elements(data, "tools") {
        hosted_tools::gemini(tool)?;
        if tool.get("functionDeclarations").is_some() {
            for declaration in elements(tool, "functionDeclarations") {
                fields(
                    declaration,
                    &["name", "description", "parameters"],
                    U::ToolDefinitions,
                )?;
            }
        }
    }
    if let Some(config) = data.get("toolConfig") {
        fields(config, &["functionCallingConfig"], U::ToolDefinitions)?;
        optional_fields(
            config,
            "functionCallingConfig",
            &["mode", "allowedFunctionNames"],
            U::ToolDefinitions,
        )?;
    }
    if let Some(config) = data.get("generationConfig") {
        fields(
            config,
            &[
                "candidateCount",
                "temperature",
                "maxOutputTokens",
                "topP",
                "seed",
                "presencePenalty",
                "frequencyPenalty",
                "topK",
                "stopSequences",
                "thinkingConfig",
                "responseMimeType",
                "responseSchema",
                "responseJsonSchema",
                "responseFormat",
            ],
            U::RequestEnvelope,
        )?;
        // thinkingConfig and responseFormat are already closed by source audit.
        if let Some(format) = config.get("responseFormat") {
            optional_fields(format, "text", &["mimeType", "schema"], U::StructuredOutput)?;
        }
    }
    Ok(())
}

fn parts(content: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    for part in elements(content, "parts") {
        // Keep the established semantic refusal for known unsupported video.
        if part.get("videoMetadata").is_some() {
            continue;
        }
        fields(
            part,
            &[
                "text",
                "thought",
                "thoughtSignature",
                "executableCode",
                "functionCall",
                "functionResponse",
                "inlineData",
                "fileData",
            ],
            U::RequestEnvelope,
        )?;
        optional_fields(part, "functionCall", &["id", "name", "args"], U::ToolCall)?;
        optional_fields(
            part,
            "functionResponse",
            &["id", "name", "response"],
            U::ToolResult,
        )?;
        optional_fields(
            part,
            "inlineData",
            &["mimeType", "data", "displayName"],
            U::FileData,
        )?;
        optional_fields(
            part,
            "fileData",
            &["mimeType", "fileUri", "displayName"],
            U::FileUrl,
        )?;
        optional_fields(
            part,
            "executableCode",
            &["language", "code"],
            U::ExecutableCode,
        )?;
        // args, response and all schema values are opaque business JSON.
    }
    Ok(())
}
