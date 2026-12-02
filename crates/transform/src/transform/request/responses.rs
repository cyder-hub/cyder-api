use super::*;

pub(super) fn responses_state_control_is_active(data: &Value, field: &str) -> bool {
    match data.get(field) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(false)) if matches!(field, "store" | "background") => false,
        Some(Value::String(value)) if matches!(field, "previous_response_id" | "conversation") => {
            !value.is_empty()
        }
        Some(_) => true,
    }
}

pub(super) fn reject_responses_stateful_controls(data: &Value) -> Result<(), TransformFailure> {
    if [
        "store",
        "previous_response_id",
        "conversation",
        "background",
    ]
    .into_iter()
    .any(|field| responses_state_control_is_active(data, field))
    {
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::PolicyOverride,
            None,
        ));
    }
    Ok(())
}

pub(super) fn enforce_responses_stateless_target(data: &mut Value) {
    if let Value::Object(object) = data {
        if !object.contains_key("store") {
            record_captured_transform_fact(crate::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::RequestEnvelope,
                outcome: TransformOutcomeKind::Lossless,
                action: TransformAction::Synthesize,
                reason_code: TransformReasonCode::SyntheticEnvelope,
                safe_summary: None,
            });
        }
        object.insert("store".to_string(), Value::Bool(false));
    }
}

pub(super) fn validate_final_responses_stateless_controls(
    data: &Value,
) -> Result<(), FinalRequestValidationError> {
    if data.get("store") != Some(&Value::Bool(false)) {
        return Err(FinalRequestValidationError {
            path: "/store",
            reason: "must be false",
        });
    }
    for (field, path) in [
        ("previous_response_id", "/previous_response_id"),
        ("conversation", "/conversation"),
        ("background", "/background"),
    ] {
        if responses_state_control_is_active(data, field) {
            return Err(FinalRequestValidationError {
                path,
                reason: "must be absent, null, empty, or false",
            });
        }
    }
    Ok(())
}

pub(super) fn invalid_responses_media(
    path: &'static str,
    reason: &'static str,
) -> FinalRequestValidationError {
    FinalRequestValidationError { path, reason }
}

pub(super) fn validate_final_responses_media(
    data: &Value,
    deepseek: bool,
) -> Result<(), FinalRequestValidationError> {
    let Some(items) = data.get("input").and_then(Value::as_array) else {
        return Ok(());
    };

    for item in items {
        let role = item.get("role").and_then(Value::as_str);
        let Some(parts) = item.get("content").and_then(Value::as_array) else {
            continue;
        };
        for part in parts {
            let part_type = part.get("type").and_then(Value::as_str);
            let is_media = matches!(
                part_type,
                Some("input_image" | "input_audio" | "input_file")
            );
            if is_media && role != Some("user") {
                return Err(invalid_responses_media(
                    "/input/*/role",
                    "media input is only allowed on user messages",
                ));
            }

            match part_type {
                Some("input_image") => {
                    let image_url = part.get("image_url").filter(|value| !value.is_null());
                    let file_id = part.get("file_id").filter(|value| !value.is_null());
                    if image_url.is_some() == file_id.is_some()
                        || image_url.is_some_and(|value| {
                            !value
                                .as_str()
                                .is_some_and(crate::transform::media::is_valid_image_reference)
                        })
                        || file_id.is_some_and(|value| {
                            !value
                                .as_str()
                                .is_some_and(|file_id| !file_id.trim().is_empty())
                        })
                        || part.get("detail").is_some_and(|value| {
                            !value.is_null()
                                && !matches!(value.as_str(), Some("auto" | "low" | "high"))
                                && !(deepseek && value.as_str() == Some("original"))
                        })
                    {
                        return Err(invalid_responses_media(
                            "/input/*/content/*/input_image",
                            "must contain exactly one valid image_url or file_id and an optional supported detail",
                        ));
                    }
                }
                Some("input_audio") => {
                    let audio = part.get("input_audio").and_then(Value::as_object);
                    if !audio
                        .and_then(|value| value.get("data"))
                        .and_then(Value::as_str)
                        .is_some_and(crate::transform::media::is_valid_base64)
                        || !matches!(
                            audio
                                .and_then(|value| value.get("format"))
                                .and_then(Value::as_str),
                            Some("wav" | "mp3")
                        )
                    {
                        return Err(invalid_responses_media(
                            "/input/*/content/*/input_audio",
                            "must contain valid base64 wav or mp3 input",
                        ));
                    }
                }
                Some("input_file") => {
                    let filename = part.get("filename").filter(|value| !value.is_null());
                    if filename.is_some_and(|value| {
                        !value
                            .as_str()
                            .is_some_and(|filename| !filename.trim().is_empty())
                    }) {
                        return Err(invalid_responses_media(
                            "/input/*/content/*/filename",
                            "must be a non-empty string when present",
                        ));
                    }
                    let present = ["file_url", "file_id", "file_data"]
                        .into_iter()
                        .filter(|field| part.get(*field).is_some_and(|value| !value.is_null()))
                        .collect::<Vec<_>>();
                    if present.len() != 1 {
                        return Err(invalid_responses_media(
                            "/input/*/content/*/input_file",
                            "must contain exactly one portable file source",
                        ));
                    }
                    match present[0] {
                        "file_url" => {
                            return Err(invalid_responses_media(
                                "/input/*/content/*/file_url",
                                "external file URLs are not portable",
                            ));
                        }
                        "file_id"
                            if !part
                                .get("file_id")
                                .and_then(Value::as_str)
                                .is_some_and(|file_id| !file_id.trim().is_empty()) =>
                        {
                            return Err(invalid_responses_media(
                                "/input/*/content/*/file_id",
                                "must be a non-empty same-target file id",
                            ));
                        }
                        "file_data" => {
                            let Some(filename) = filename.and_then(Value::as_str) else {
                                return Err(invalid_responses_media(
                                    "/input/*/content/*/filename",
                                    "inline files require a non-empty filename",
                                ));
                            };
                            let Some(file_data) = part.get("file_data").and_then(Value::as_str)
                            else {
                                return Err(invalid_responses_media(
                                    "/input/*/content/*/file_data",
                                    "must be valid portable inline file data",
                                ));
                            };
                            let valid = if let Some(data_url) =
                                crate::transform::media::parse_base64_data_url(file_data)
                            {
                                crate::transform::media::classify_inline_mime(data_url.mime_type)
                                    == Some(crate::transform::media::InlineMediaKind::File)
                            } else {
                                crate::transform::media::mime_type_from_filename(filename)
                                    .is_some_and(|mime_type| {
                                        crate::transform::media::classify_inline_mime(mime_type)
                                            == Some(crate::transform::media::InlineMediaKind::File)
                                    })
                                    && crate::transform::media::is_valid_base64(file_data)
                            };
                            if !valid {
                                return Err(invalid_responses_media(
                                    "/input/*/content/*/file_data",
                                    "must be valid PDF, text, Markdown, CSV, or JSON inline data",
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub(super) fn validate_final_responses_structured_output(
    data: &Value,
) -> Result<(), FinalRequestValidationError> {
    if data
        .get("response_format")
        .is_some_and(|value| !value.is_null())
    {
        return Err(FinalRequestValidationError {
            path: "/response_format",
            reason: "must use Responses text.format instead",
        });
    }
    let Some(text) = data.get("text").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let Some(text) = text.as_object() else {
        return Err(FinalRequestValidationError {
            path: "/text",
            reason: "must be an object when present",
        });
    };
    let Some(format) = text.get("format").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let Some(format) = format.as_object() else {
        return Err(FinalRequestValidationError {
            path: "/text/format",
            reason: "must be an object when present",
        });
    };
    match format.get("type").and_then(Value::as_str) {
        Some("text") => {
            if ["name", "description", "schema", "strict"]
                .into_iter()
                .any(|field| format.get(field).is_some_and(|value| !value.is_null()))
            {
                return Err(FinalRequestValidationError {
                    path: "/text/format",
                    reason: "plain text format cannot contain JSON schema controls",
                });
            }
        }
        Some("json_object") => {
            if ["name", "description", "schema", "strict"]
                .into_iter()
                .any(|field| format.get(field).is_some_and(|value| !value.is_null()))
            {
                return Err(FinalRequestValidationError {
                    path: "/text/format",
                    reason: "json_object cannot contain JSON schema controls",
                });
            }
        }
        Some("json_schema") => {
            if !format
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(crate::transform::structured::is_valid_schema_name)
            {
                return Err(FinalRequestValidationError {
                    path: "/text/format/name",
                    reason: "must be a valid non-empty schema name",
                });
            }
            if format
                .get("description")
                .is_some_and(|value| !value.is_null() && !value.is_string())
            {
                return Err(FinalRequestValidationError {
                    path: "/text/format/description",
                    reason: "must be a string when present",
                });
            }
            if !format.get("schema").is_some_and(Value::is_object) {
                return Err(FinalRequestValidationError {
                    path: "/text/format/schema",
                    reason: "must be a JSON object",
                });
            }
            if format
                .get("strict")
                .is_some_and(|value| !value.is_null() && !value.is_boolean())
            {
                return Err(FinalRequestValidationError {
                    path: "/text/format/strict",
                    reason: "must be a boolean when present",
                });
            }
        }
        _ => {
            return Err(FinalRequestValidationError {
                path: "/text/format/type",
                reason: "must be text, json_object, or json_schema",
            });
        }
    }
    Ok(())
}
