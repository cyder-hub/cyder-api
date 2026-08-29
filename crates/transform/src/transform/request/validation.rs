use super::*;

/// Validates the invariant-bearing core of the already materialized request.
///
/// This intentionally borrows the existing JSON tree instead of cloning and
/// deserializing the whole payload again. Profile-specific extension policy is
/// layered onto this boundary without turning unknown vendor fields into a
/// global rejection policy.
pub(in crate::transform) fn validate_final_generation_request(
    data: &Value,
    upstream_protocol: UpstreamProtocol,
    profile_type: &UpstreamProfileType,
) -> Result<(), FinalRequestValidationError> {
    validate_final_generation_request_for_downstream(data, None, upstream_protocol, profile_type)
}

pub(in crate::transform) fn validate_final_generation_request_for_downstream(
    data: &Value,
    downstream_protocol: Option<DownstreamProtocol>,
    upstream_protocol: UpstreamProtocol,
    profile_type: &UpstreamProfileType,
) -> Result<(), FinalRequestValidationError> {
    if !data.is_object() {
        return Err(FinalRequestValidationError {
            path: "$",
            reason: "must be a JSON object",
        });
    }

    match upstream_protocol {
        UpstreamProtocol::Openai => {
            crate::transform::providers::openai::validate_openai_target_request(data, profile_type)
                .map_err(|error| FinalRequestValidationError {
                    path: error.path,
                    reason: error.reason,
                })
        }
        UpstreamProtocol::Responses => {
            require_non_empty_string(data, "/model", "model")?;
            if !data
                .get("input")
                .is_some_and(|value| value.is_string() || value.is_array())
            {
                return Err(FinalRequestValidationError {
                    path: "/input",
                    reason: "must be a string or array",
                });
            }
            if data
                .get("parallel_tool_calls")
                .is_some_and(|value| !value.is_null() && !value.is_boolean())
            {
                return Err(FinalRequestValidationError {
                    path: "/parallel_tool_calls",
                    reason: "must be a boolean when present",
                });
            }
            if let Some(reasoning) = data.get("reasoning").filter(|value| !value.is_null()) {
                let Some(reasoning) = reasoning.as_object() else {
                    return Err(FinalRequestValidationError {
                        path: "/reasoning",
                        reason: "must be an object when present",
                    });
                };
                if reasoning.get("effort").is_some_and(|effort| {
                    !effort.is_null()
                        && !matches!(
                            effort.as_str(),
                            Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh")
                        )
                }) {
                    return Err(FinalRequestValidationError {
                        path: "/reasoning/effort",
                        reason: "must be a supported qualitative effort",
                    });
                }
                if reasoning.get("summary").is_some_and(|summary| {
                    !summary.is_null()
                        && !matches!(summary.as_str(), Some("concise" | "detailed" | "auto"))
                }) {
                    return Err(FinalRequestValidationError {
                        path: "/reasoning/summary",
                        reason: "must be concise, detailed, or auto",
                    });
                }
            }
            for tool in data
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if tool.get("type").and_then(Value::as_str) != Some("function") {
                    continue;
                }
                let valid_name = tool
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| !name.trim().is_empty());
                let valid_description = tool
                    .get("description")
                    .is_none_or(|value| value.is_null() || value.is_string());
                let valid_parameters = tool.get("parameters").is_some_and(Value::is_object);
                let valid_strict = tool
                    .get("strict")
                    .is_none_or(|value| value.is_null() || value.is_boolean());
                if !(valid_name && valid_description && valid_parameters && valid_strict) {
                    return Err(FinalRequestValidationError {
                        path: "/tools",
                        reason: "portable function definitions require a non-empty name, object parameters, optional string description, and optional boolean strict",
                    });
                }
            }
            validate_final_responses_media(data)?;
            validate_final_responses_structured_output(data)?;
            validate_final_responses_stateless_controls(data)?;
            Ok(())
        }
        UpstreamProtocol::Anthropic => validate_final_anthropic_request(
            data,
            downstream_protocol == Some(DownstreamProtocol::Anthropic),
        ),
        UpstreamProtocol::Gemini => {
            crate::transform::providers::gemini::validate_gemini_target_request(
                data,
                downstream_protocol == Some(DownstreamProtocol::Gemini),
            )
            .map_err(|error| FinalRequestValidationError {
                path: error.path,
                reason: error.reason,
            })
        }
    }
}
