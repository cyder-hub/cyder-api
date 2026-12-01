use super::*;

/// Validates the invariant-bearing core of the already materialized request.
///
/// This intentionally borrows the existing JSON tree instead of cloning and
/// deserializing the whole payload again. Channel/API extension policy is
/// layered onto this boundary without turning unknown vendor fields into a
/// global rejection policy.
pub(in crate::transform) fn validate_final_generation_request(
    data: &Value,
    upstream_protocol: UpstreamProtocol,
    channel_api: &ChannelApiIdentity,
) -> Result<(), FinalRequestValidationError> {
    validate_final_generation_request_for_downstream(data, None, upstream_protocol, channel_api)
}

pub(in crate::transform) fn validate_final_generation_request_for_downstream(
    data: &Value,
    downstream_protocol: Option<DownstreamProtocol>,
    upstream_protocol: UpstreamProtocol,
    channel_api: &ChannelApiIdentity,
) -> Result<(), FinalRequestValidationError> {
    let api = channel_api
        .definition()
        .map_err(|_| FinalRequestValidationError {
            path: "$",
            reason: "API is not defined for this channel",
        })?;
    if !api.implements_operation(cyder_domain::enums::RequestOperation::Conversation)
        || api.request_contract.wire_protocol() != upstream_protocol
    {
        return Err(FinalRequestValidationError {
            path: "$",
            reason: "API does not match the target generation contract",
        });
    }
    // Every declared channel now has its own request rule set. The
    // channel-local rules run in `assessment` before this shared wire
    // validation, so this function stays a wire-shape check only.
    if !data.is_object() {
        return Err(FinalRequestValidationError {
            path: "$",
            reason: "must be a JSON object",
        });
    }
    if api.constraint_policy == cyder_domain::channel::ChannelConstraintPolicy::OllamaCloud {
        ollama_cloud::validate_target(data, api.request_contract)?;
    }
    let target_protocol = match upstream_protocol {
        UpstreamProtocol::Openai => DownstreamProtocol::Openai,
        UpstreamProtocol::Responses => DownstreamProtocol::Responses,
        UpstreamProtocol::Anthropic => DownstreamProtocol::Anthropic,
        UpstreamProtocol::Gemini => DownstreamProtocol::Gemini,
    };
    controls::validate_known_message_shapes(target_protocol, data)?;

    // Only code-owned protocol control positions are inspected. Tool arguments,
    // JSON Schema properties and user JSON are never recursively filtered.
    let controls: &[&str] = match api.request_contract {
        cyder_domain::channel::ApiRequestContractId::ChatCompletions => &[
            "/temperature",
            "/top_p",
            "/n",
            "/max_tokens",
            "/max_completion_tokens",
            "/logit_bias",
        ],
        cyder_domain::channel::ApiRequestContractId::Responses => {
            &["/temperature", "/top_p", "/max_output_tokens"]
        }
        cyder_domain::channel::ApiRequestContractId::AnthropicMessages => {
            &["/temperature", "/top_p", "/top_k", "/max_tokens"]
        }
        cyder_domain::channel::ApiRequestContractId::GeminiGenerateContent => &[
            "/generationConfig/temperature",
            "/generationConfig/topP",
            "/generationConfig/topK",
            "/generationConfig/maxOutputTokens",
        ],
        _ => unreachable!("generation operation was validated above"),
    };
    for control in controls {
        if let Some(value) = data.pointer(control).filter(|value| !value.is_null()) {
            cyder_domain::channel::validate_channel_parameter_value(
                channel_api.channel_type,
                api.request_contract,
                control,
                value,
            )
            .map_err(|violation| FinalRequestValidationError {
                path: violation.target,
                reason: "violates a known channel parameter constraint",
            })?;
        }
    }

    if channel_api.channel_type == cyder_domain::channel::ChannelType::Clinepass {
        clinepass::validate_target(data)?;
    }
    if channel_api.channel_type == cyder_domain::channel::ChannelType::Deepseek {
        deepseek::validate_target(
            data,
            api.request_contract,
            downstream_protocol == Some(DownstreamProtocol::Responses),
        )?;
        if api.request_contract == cyder_domain::channel::ApiRequestContractId::AnthropicMessages {
            return Ok(());
        }
    }
    if channel_api.channel_type == cyder_domain::channel::ChannelType::Cliproxyapi {
        cliproxyapi::validate_target(data, api.request_contract)?;
    }
    if channel_api.channel_type == cyder_domain::channel::ChannelType::Siliconflow {
        siliconflow::validate_target(data, api.request_contract)?;
    }
    if xai::owns_rules(channel_api.channel_type) {
        xai::validate_target(data, upstream_protocol)?;
    }
    if newapi::owns_rules(channel_api.channel_type) {
        newapi::validate_target(data, upstream_protocol)?;
    }
    match upstream_protocol {
        UpstreamProtocol::Openai => {
            crate::transform::providers::openai::validate_openai_target_request(data, channel_api)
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
                && !(channel_api.channel_type == cyder_domain::channel::ChannelType::Deepseek
                    && !data
                        .as_object()
                        .is_some_and(|object| object.contains_key("input"))
                    && data.get("instructions").is_some_and(Value::is_string))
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
                        && !(channel_api.channel_type
                            == cyder_domain::channel::ChannelType::Deepseek
                            && effort.as_str() == Some("max"))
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
                let valid_parameters = tool.get("parameters").is_some_and(Value::is_object)
                    || channel_api.channel_type == cyder_domain::channel::ChannelType::Deepseek
                        && tool.get("parameters").is_none_or(Value::is_null);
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
            validate_final_responses_media(
                data,
                channel_api.channel_type == cyder_domain::channel::ChannelType::Deepseek,
            )?;
            validate_final_responses_structured_output(data)?;
            validate_final_responses_stateless_controls(data)?;
            Ok(())
        }
        UpstreamProtocol::Anthropic => {
            if channel_api.channel_type == cyder_domain::channel::ChannelType::Siliconflow {
                anthropic::validate_final_siliconflow_messages_request(
                    data,
                    downstream_protocol == Some(DownstreamProtocol::Anthropic),
                )
            } else {
                validate_final_anthropic_request(
                    data,
                    downstream_protocol == Some(DownstreamProtocol::Anthropic),
                )
            }
        }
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
