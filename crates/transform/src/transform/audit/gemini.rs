use super::*;

pub(super) fn validate_gemini_parts(
    parts: &[Value],
    phase: TransformPhase,
) -> Result<(), SourceSemanticError> {
    for part in parts {
        if part.get("videoMetadata").is_some() {
            return Err(SourceSemanticError {
                semantic_unit: TransformSemanticUnit::ImageData,
                reason_code: TransformReasonCode::UnsupportedContent,
            });
        }
        let known_keys = [
            "text",
            "executableCode",
            "functionCall",
            "functionResponse",
            "inlineData",
            "fileData",
        ];
        if known_keys
            .iter()
            .filter(|key| part.get(**key).is_some())
            .count()
            != 1
        {
            return Err(SourceSemanticError::unknown(
                TransformSemanticUnit::RequestEnvelope,
            ));
        }
        if part
            .get("thought")
            .is_some_and(|thought| !thought.is_boolean() && !thought.is_null())
        {
            return Err(SourceSemanticError::invalid(
                TransformSemanticUnit::ReasoningContent,
            ));
        }
        if part.get("thoughtSignature").is_some_and(|signature| {
            !signature.is_null()
                && !signature
                    .as_str()
                    .is_some_and(|signature| !signature.is_empty())
        }) {
            return Err(SourceSemanticError::invalid(
                TransformSemanticUnit::Metadata,
            ));
        }
        if let Some(call) = part.get("functionCall") {
            require_non_empty_string(call, "name", TransformSemanticUnit::ToolCall)?;
            if call.get("id").is_some_and(|id| {
                !id.is_null() && !id.as_str().is_some_and(|id| !id.trim().is_empty())
            }) {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolCall,
                ));
            }
            if !call.get("args").is_some_and(Value::is_object) {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolCall,
                ));
            }
        }
        if let Some(result) = part.get("functionResponse") {
            require_non_empty_string(result, "name", TransformSemanticUnit::ToolResult)?;
            if result.get("id").is_some_and(|id| {
                !id.is_null() && !id.as_str().is_some_and(|id| !id.trim().is_empty())
            }) {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolResult,
                ));
            }
            if result.get("response").is_none() {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolResult,
                ));
            }
        }
        if part.get("executableCode").is_some() {
            return Err(SourceSemanticError {
                semantic_unit: TransformSemanticUnit::ExecutableCode,
                reason_code: TransformReasonCode::UnsupportedContent,
            });
        }
        if let Some(inline_data) = part.get("inlineData") {
            let Some(inline_data) = inline_data.as_object() else {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::FileData,
                ));
            };
            let Some(mime_type) = inline_data.get("mimeType").and_then(Value::as_str) else {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::FileData,
                ));
            };
            let Some(kind) = classify_inline_mime(mime_type) else {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::FileData,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            };
            if kind == InlineMediaKind::Video
                || !inline_data
                    .get("data")
                    .and_then(Value::as_str)
                    .is_some_and(is_valid_base64)
            {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::FileData,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            }
            if inline_data
                .get("displayName")
                .is_some_and(|name| !name.is_string() && !name.is_null())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            let display_name = inline_data
                .get("displayName")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty());
            if matches!(kind, InlineMediaKind::Image | InlineMediaKind::Audio(_))
                && display_name.is_some()
            {
                record_minor_drop(phase, TransformSemanticUnit::Metadata);
            }
            if kind == InlineMediaKind::File && display_name.is_none() {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::FileData,
                ));
            }
        }
        if let Some(file_data) = part.get("fileData") {
            let Some(file_data) = file_data.as_object() else {
                return Err(SourceSemanticError::invalid(TransformSemanticUnit::FileUrl));
            };
            let mime_type = file_data.get("mimeType").and_then(Value::as_str);
            let file_uri = file_data.get("fileUri").and_then(Value::as_str);
            let public_portable_url = mime_type.is_some_and(|mime_type| {
                classify_inline_mime(mime_type) == Some(InlineMediaKind::Image)
                    || mime_type == "application/pdf"
            }) && file_uri.is_some_and(|uri| {
                is_valid_http_url(uri)
                    && reqwest::Url::parse(uri).is_ok_and(|url| {
                        url.host_str() != Some("generativelanguage.googleapis.com")
                    })
            });
            if !public_portable_url {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::FileUrl,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            }
            if file_data
                .get("displayName")
                .is_some_and(|name| !name.is_string() && !name.is_null())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            if mime_type.is_some_and(|mime_type| {
                classify_inline_mime(mime_type) == Some(InlineMediaKind::Image)
            }) && file_data
                .get("displayName")
                .and_then(Value::as_str)
                .is_some_and(|name| !name.trim().is_empty())
            {
                record_minor_drop(phase, TransformSemanticUnit::Metadata);
            }
        }
        if part.get("text").and_then(Value::as_str) == Some("") {
            record_no_semantic_output(phase, TransformSemanticUnit::Text);
        }
    }
    Ok(())
}
