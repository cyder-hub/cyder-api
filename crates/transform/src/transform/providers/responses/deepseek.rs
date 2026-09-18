//! DeepSeek native tool-image recipes. Generic Responses business JSON is unchanged.
use super::payload::*;
use crate::transform::unified::*;
use serde_json::{Value, json};

pub(crate) fn normalize_deepseek_tool_images(
    request: &mut UnifiedRequest,
) -> Result<(), crate::TransformFailure> {
    fn output(output: &mut UnifiedToolResultOutput) -> Result<(), crate::TransformFailure> {
        let UnifiedToolResultOutput::Content { parts } = output else {
            return Ok(());
        };
        for part in parts {
            let UnifiedToolResultPart::Json { value } = part else {
                continue;
            };
            match value.get("type").and_then(Value::as_str) {
                Some("input_image") => {
                    let valid =
                        value.as_object().is_some_and(|object| {
                            object.keys().all(|key| {
                                matches!(key.as_str(), "type" | "image_url" | "detail" | "file_id")
                            })
                        }) && value.get("image_url").and_then(Value::as_str).is_some_and(
                            crate::transform::media::is_valid_deepseek_image_reference,
                        ) && value.get("file_id").is_none_or(Value::is_null)
                            && value.get("detail").is_none_or(|detail| {
                                detail.is_null()
                                    || matches!(
                                        detail.as_str(),
                                        Some("auto" | "low" | "high" | "original")
                                    )
                            });
                    if !valid {
                        return Err(unsupported());
                    }
                    *part = UnifiedToolResultPart::Image {
                        image_url: value
                            .get("image_url")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        file_url: None,
                        detail: value
                            .get("detail")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    };
                }
                Some("input_text") => {
                    if !value.as_object().is_some_and(|object| object.len() == 2)
                        || !value["text"].is_string()
                    {
                        return Err(unsupported());
                    }
                    *part = UnifiedToolResultPart::Text {
                        text: value["text"].as_str().unwrap().to_owned(),
                    };
                }
                Some(_) => return Err(unsupported()),
                None => {}
            }
        }
        Ok(())
    }
    for message in &mut request.messages {
        for part in &mut message.content {
            if let UnifiedContentPart::ToolResult(result) = part {
                output(&mut result.output)?;
            }
        }
    }
    for item in &mut request.items {
        if let UnifiedItem::FunctionCallOutput(result) = item {
            output(&mut result.output)?;
        }
    }
    Ok(())
}

fn unsupported() -> crate::TransformFailure {
    crate::transform::diagnostics::transform_failure(
        crate::transform::TransformFailureOrigin::TargetCapability,
        crate::transform::TransformPhase::RequestEncode,
        crate::transform::TransformSemanticUnit::ToolResult,
        crate::transform::TransformReasonCode::UnsupportedContent,
        None,
    )
}

pub(super) fn deepseek_function_output(
    output: UnifiedToolResultOutput,
) -> FunctionCallOutputPayload {
    let parts = match output {
        UnifiedToolResultOutput::Content { parts } => parts,
        UnifiedToolResultOutput::Image {
            image_url,
            file_url,
        } => vec![UnifiedToolResultPart::Image {
            image_url,
            file_url,
            detail: None,
        }],
        other => {
            return super::response_mapping::unified_tool_result_to_function_output_payload(other);
        }
    };
    FunctionCallOutputPayload::Content(
        parts
            .into_iter()
            .map(|part| match part {
                UnifiedToolResultPart::Image {
                    image_url,
                    file_url,
                    detail,
                } => {
                    let mut value =
                        json!({"type":"input_image","image_url":image_url.or(file_url)});
                    if let Some(detail) = detail {
                        value["detail"] = Value::String(detail)
                    }
                    FunctionCallOutputContent::Unknown(value)
                }
                UnifiedToolResultPart::Text { text } => {
                    FunctionCallOutputContent::Unknown(json!({"type":"input_text","text":text}))
                }
                UnifiedToolResultPart::File { filename, file_url } => {
                    FunctionCallOutputContent::File { filename, file_url }
                }
                UnifiedToolResultPart::Json { value } => FunctionCallOutputContent::Unknown(value),
            })
            .collect(),
    )
}
