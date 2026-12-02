use super::*;

pub(in crate::transform) fn validate_downstream_request(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), SourceSemanticError> {
    validate_downstream_request_profile(protocol, data, false)
}

pub(in crate::transform) fn validate_plain_thought_anthropic_request(
    data: &Value,
) -> Result<(), SourceSemanticError> {
    validate_downstream_request_profile(DownstreamProtocol::Anthropic, data, true)
}

pub(in crate::transform) fn validate_deepseek_request(
    protocol: DownstreamProtocol,
    data: &Value,
) -> Result<(), SourceSemanticError> {
    validate_downstream_request_profile(protocol, data, true)
}

fn validate_downstream_request_profile(
    protocol: DownstreamProtocol,
    data: &Value,
    deepseek: bool,
) -> Result<(), SourceSemanticError> {
    match protocol {
        DownstreamProtocol::Openai => {
            require_non_empty_string(data, "model", TransformSemanticUnit::Model)?;
            validate_optional_number_range(data, "temperature", 0.0, 2.0)?;
            validate_optional_positive_u32(data, "max_tokens")?;
            validate_optional_positive_u32(data, "max_completion_tokens")?;
            if data.get("max_tokens").is_some_and(|value| !value.is_null())
                && data
                    .get("max_completion_tokens")
                    .is_some_and(|value| !value.is_null())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::RequestEnvelope,
                ));
            }
            validate_optional_number_range(data, "top_p", 0.0, 1.0)?;
            validate_optional_stop(data, "stop", 5)?;
            validate_optional_positive_u32(data, "n")?;
            if data
                .get("seed")
                .filter(|value| !value.is_null())
                .is_some_and(|value| value.as_i64().is_none())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::RequestEnvelope,
                ));
            }
            validate_optional_number_range(data, "presence_penalty", -2.0, 2.0)?;
            validate_optional_number_range(data, "frequency_penalty", -2.0, 2.0)?;
            if let Some(effort) = data
                .get("reasoning_effort")
                .filter(|value| !value.is_null())
            {
                if !matches!(
                    effort.as_str(),
                    Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh")
                ) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                record_minor_reasoning_mapping(TransformPhase::RequestDecode);
            }
            if data
                .get("parallel_tool_calls")
                .is_some_and(|value| !value.is_null() && !value.is_boolean())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolDefinitions,
                ));
            }
            if let Some(tool_choice) = data.get("tool_choice") {
                let valid = match tool_choice {
                    Value::String(value) => matches!(value.as_str(), "none" | "auto" | "required"),
                    Value::Object(value) => match value.get("type").and_then(Value::as_str) {
                        Some("function") => value
                            .get("function")
                            .and_then(|function| function.get("name"))
                            .and_then(Value::as_str)
                            .is_some_and(|name| !name.is_empty()),
                        Some("allowed_tools") => {
                            value.get("allowed_tools").is_some_and(|allowed| {
                                matches!(
                                    allowed.get("mode").and_then(Value::as_str),
                                    Some("auto" | "required")
                                ) && allowed.get("tools").and_then(Value::as_array).is_some_and(
                                    |tools| {
                                        !tools.is_empty()
                                            && tools.iter().all(|tool| {
                                                tool.get("type").and_then(Value::as_str)
                                                    == Some("function")
                                                    && tool
                                                        .get("function")
                                                        .and_then(|function| function.get("name"))
                                                        .and_then(Value::as_str)
                                                        .is_some_and(|name| !name.is_empty())
                                            })
                                    },
                                )
                            })
                        }
                        _ => false,
                    },
                    _ => false,
                };
                if !valid {
                    return Err(SourceSemanticError::unknown(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
            }
            if let Some(format) = data.get("response_format") {
                validate_openai_response_format(format)?;
            }
            if data
                .get("logit_bias")
                .is_some_and(|value| !value.is_object())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            if data
                .get("logprobs")
                .is_some_and(|value| !value.is_null() && !value.is_boolean())
                || data.get("top_logprobs").is_some_and(|value| {
                    !value.is_null()
                        && !value
                            .as_u64()
                            .is_some_and(|count| count <= 20 && u32::try_from(count).is_ok())
                })
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            if data.get("modalities").is_some_and(|value| {
                !value.is_null()
                    && !value.as_array().is_some_and(|modalities| {
                        !modalities.is_empty()
                            && modalities
                                .iter()
                                .all(|modality| matches!(modality.as_str(), Some("text" | "audio")))
                    })
            }) {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            for tool in object_array(data, "tools") {
                if tool.get("type").and_then(Value::as_str) != Some("function") {
                    return Err(SourceSemanticError::unknown(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
                let function = tool.get("function").ok_or_else(|| {
                    SourceSemanticError::invalid(TransformSemanticUnit::ToolDefinitions)
                })?;
                validate_portable_function_definition(function, "name", "parameters")?;
            }
            validate_openai_tool_calls_profile(
                object_array(data, "messages"),
                TransformPhase::RequestDecode,
                deepseek,
            )
        }
        DownstreamProtocol::Responses => {
            require_non_empty_string(data, "model", TransformSemanticUnit::Model)?;
            validate_optional_number_range(data, "temperature", 0.0, 2.0)?;
            validate_optional_positive_u32(data, "max_output_tokens")?;
            validate_optional_number_range(data, "top_p", 0.0, 1.0)?;
            if data
                .get("parallel_tool_calls")
                .is_some_and(|value| !value.is_null() && !value.is_boolean())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::ToolDefinitions,
                ));
            }
            if let Some(choice) = data.get("tool_choice").filter(|value| !value.is_null()) {
                let valid = match choice {
                    Value::String(value) => matches!(value.as_str(), "none" | "auto" | "required"),
                    Value::Object(value) => match value.get("type").and_then(Value::as_str) {
                        Some("function") => value
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|name| !name.is_empty()),
                        Some("allowed_tools") => {
                            matches!(
                                value.get("mode").and_then(Value::as_str),
                                Some("auto" | "required")
                            ) && value
                                .get("tools")
                                .and_then(Value::as_array)
                                .is_some_and(|tools| {
                                    !tools.is_empty()
                                        && tools.iter().all(|tool| {
                                            tool.get("type").and_then(Value::as_str)
                                                == Some("function")
                                                && tool
                                                    .get("name")
                                                    .and_then(Value::as_str)
                                                    .is_some_and(|name| !name.is_empty())
                                        })
                                })
                        }
                        _ => false,
                    },
                    _ => false,
                };
                if !valid {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
            }
            if let Some(text) = data.get("text").filter(|value| !value.is_null()) {
                let Some(text) = text.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::StructuredOutput,
                    ));
                };
                if let Some(format) = text.get("format").filter(|value| !value.is_null()) {
                    validate_responses_text_format(format)?;
                }
            }
            if let Some(reasoning) = data.get("reasoning").filter(|value| !value.is_null()) {
                let Some(reasoning) = reasoning.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                };
                if reasoning.get("effort").is_some_and(|effort| {
                    !effort.is_null()
                        && !matches!(
                            effort.as_str(),
                            Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh")
                        )
                }) || reasoning.get("summary").is_some_and(|summary| {
                    !summary.is_null()
                        && !matches!(summary.as_str(), Some("concise" | "detailed" | "auto"))
                }) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if reasoning
                    .get("summary")
                    .is_some_and(|summary| !summary.is_null())
                {
                    record_minor_reasoning_drop(TransformPhase::RequestDecode);
                }
            }
            if let Some(items) = data.get("input").and_then(Value::as_array) {
                validate_responses_items_profile(items, TransformPhase::RequestDecode, deepseek)?;
            }
            for tool in object_array(data, "tools") {
                if tool.get("type").and_then(Value::as_str) != Some("function") {
                    return Err(SourceSemanticError::unknown(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
                validate_portable_function_definition(tool, "name", "parameters")?;
            }
            Ok(())
        }
        DownstreamProtocol::Anthropic => {
            require_non_empty_string(data, "model", TransformSemanticUnit::Model)?;
            validate_optional_number_range(data, "temperature", 0.0, 1.0)?;
            validate_optional_positive_u32(data, "max_tokens")?;
            validate_optional_number_range(data, "top_p", 0.0, 1.0)?;
            validate_optional_stop(data, "stop_sequences", 5)?;
            validate_optional_positive_u32(data, "top_k")?;
            if let Some(choice) = data.get("tool_choice").filter(|value| !value.is_null()) {
                let Some(choice) = choice.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                };
                let choice_type = choice.get("type").and_then(Value::as_str);
                if !matches!(choice_type, Some("none" | "auto" | "any" | "tool"))
                    || (choice_type == Some("tool")
                        && !choice
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|name| !name.is_empty()))
                    || choice
                        .get("disable_parallel_tool_use")
                        .is_some_and(|disabled| !disabled.is_boolean() && !disabled.is_null())
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
            }
            let thinking = data.get("thinking").filter(|value| !value.is_null());
            let output_config = data.get("output_config").filter(|value| !value.is_null());
            if let Some(thinking) = thinking {
                let Some(thinking) = thinking.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                };
                let Some(thinking_type) = thinking.get("type").and_then(Value::as_str) else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                };
                if !matches!(thinking_type, "adaptive" | "enabled" | "disabled") {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if thinking_type == "enabled"
                    && !thinking
                        .get("budget_tokens")
                        .and_then(Value::as_u64)
                        .is_some_and(|budget| budget > 0 && u32::try_from(budget).is_ok())
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if thinking.get("budget_tokens").is_some() && thinking_type != "enabled" {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                record_minor_reasoning_mapping(TransformPhase::RequestDecode);
                if thinking.get("display").is_some_and(|display| {
                    !display.is_null()
                        && !matches!(display.as_str(), Some("summarized" | "omitted"))
                }) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if thinking
                    .get("display")
                    .is_some_and(|display| !display.is_null())
                {
                    record_minor_reasoning_drop(TransformPhase::RequestDecode);
                }
            }
            if let Some(output_config) = output_config {
                let Some(output_config) = output_config.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                };
                let effort = output_config.get("effort").filter(|value| !value.is_null());
                if effort.is_some_and(|effort| {
                    !matches!(
                        effort.as_str(),
                        Some("low" | "medium" | "high" | "xhigh" | "max")
                    )
                }) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if effort.is_some() {
                    record_minor_reasoning_mapping(TransformPhase::RequestDecode);
                }
                if let Some(format) = output_config.get("format").filter(|value| !value.is_null()) {
                    let Some(format) = format.as_object() else {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::StructuredOutput,
                        ));
                    };
                    if format.get("type").and_then(Value::as_str) != Some("json_schema")
                        || !format.get("schema").is_some_and(Value::is_object)
                        || format
                            .keys()
                            .any(|key| !matches!(key.as_str(), "type" | "schema"))
                    {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::StructuredOutput,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    record_structured_name_synthesis();
                }
            }
            if let Some(thinking_type) = thinking
                .and_then(|thinking| thinking.get("type"))
                .and_then(Value::as_str)
                && output_config
                    .and_then(|config| config.get("effort"))
                    .is_some_and(|effort| !effort.is_null())
                && matches!(thinking_type, "disabled" | "enabled")
            {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::ReasoningContent,
                    reason_code: TransformReasonCode::UnsupportedReasoning,
                });
            }
            if let Some(blocks) = data.get("system").and_then(Value::as_array) {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) != Some("text") {
                        return Err(SourceSemanticError::unknown(
                            TransformSemanticUnit::RequestEnvelope,
                        ));
                    }
                    if block
                        .get("cache_control")
                        .is_some_and(|value| !value.is_null())
                    {
                        record_minor_drop(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::Metadata,
                        );
                    }
                }
            }
            if data.get("system").and_then(Value::as_str) == Some("") {
                record_no_semantic_output(
                    TransformPhase::RequestDecode,
                    TransformSemanticUnit::Text,
                );
            }
            for tool in object_array(data, "tools") {
                validate_portable_function_definition(tool, "name", "input_schema")?;
            }
            validate_anthropic_messages(object_array(data, "messages"), deepseek)
        }
        DownstreamProtocol::Gemini => {
            if let Some(tool_config) = data.get("toolConfig").filter(|value| !value.is_null()) {
                let Some(config) = tool_config
                    .get("functionCallingConfig")
                    .and_then(Value::as_object)
                else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                };
                let mode = config.get("mode").and_then(Value::as_str);
                if !matches!(mode, Some("AUTO" | "ANY" | "NONE" | "VALIDATED")) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
                if let Some(names) = config.get("allowedFunctionNames") {
                    if !names.as_array().is_some_and(|names| {
                        !names.is_empty()
                            && names
                                .iter()
                                .all(|name| name.as_str().is_some_and(|name| !name.is_empty()))
                    }) || !matches!(mode, Some("ANY" | "VALIDATED"))
                    {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::ToolDefinitions,
                        ));
                    }
                }
            }
            for tool in object_array(data, "tools") {
                let declarations = tool
                    .get("functionDeclarations")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        SourceSemanticError::invalid(TransformSemanticUnit::ToolDefinitions)
                    })?;
                if declarations.is_empty() {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolDefinitions,
                    ));
                }
                for definition in declarations {
                    validate_portable_function_definition(definition, "name", "parameters")?;
                }
            }
            if !object_array(data, "safetySettings").is_empty() {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::Metadata,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            }
            if let Some(system) = data.get("systemInstruction")
                && let Some(parts) = system.get("parts").and_then(Value::as_array)
                && parts.iter().any(|part| part.get("text").is_none())
            {
                return Err(SourceSemanticError::unknown(
                    TransformSemanticUnit::RequestEnvelope,
                ));
            }
            if let Some(config) = data
                .get("generationConfig")
                .filter(|value| !value.is_null())
            {
                let Some(config) = config.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::RequestEnvelope,
                    ));
                };
                let response_format = config
                    .get("responseFormat")
                    .filter(|value| !value.is_null());
                let response_mime_type = config
                    .get("responseMimeType")
                    .filter(|value| !value.is_null());
                let response_schema = config
                    .get("responseSchema")
                    .filter(|value| !value.is_null());
                let response_json_schema = config
                    .get("responseJsonSchema")
                    .filter(|value| !value.is_null());
                let legacy_schema_count = usize::from(response_schema.is_some())
                    + usize::from(response_json_schema.is_some());
                if response_format.is_some()
                    && (response_mime_type.is_some() || legacy_schema_count > 0)
                    || legacy_schema_count > 1
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::StructuredOutput,
                    ));
                }
                let schema = if let Some(response_format) = response_format {
                    let Some(response_format) = response_format.as_object() else {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::StructuredOutput,
                        ));
                    };
                    if response_format.keys().any(|key| key != "text") {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::StructuredOutput,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    let Some(text) = response_format.get("text").and_then(Value::as_object) else {
                        return Err(SourceSemanticError::invalid(
                            TransformSemanticUnit::StructuredOutput,
                        ));
                    };
                    if text.get("mimeType").and_then(Value::as_str) != Some("application/json") {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::StructuredOutput,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    text.get("schema").filter(|value| !value.is_null())
                } else if response_mime_type.is_some() || legacy_schema_count > 0 {
                    if response_mime_type.and_then(Value::as_str) != Some("application/json") {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::StructuredOutput,
                            reason_code: TransformReasonCode::UnsupportedContent,
                        });
                    }
                    response_json_schema.or(response_schema)
                } else {
                    None
                };
                if schema.is_some_and(|schema| !schema.is_object()) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::StructuredOutput,
                    ));
                }
                if let Some(schema) = schema {
                    record_structured_name_synthesis();
                    if schema_contains_property_ordering(schema) {
                        record_minor_drop_with_reason(
                            TransformPhase::RequestDecode,
                            TransformSemanticUnit::StructuredOutput,
                            TransformReasonCode::GeminiPropertyOrderingDropped,
                        );
                    }
                }
            }
            if let Some(thinking) = data
                .get("generationConfig")
                .and_then(|config| config.get("thinkingConfig"))
                .filter(|value| !value.is_null())
            {
                let Some(thinking) = thinking.as_object() else {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                };
                if thinking.keys().any(|field| {
                    !matches!(
                        field.as_str(),
                        "thinkingLevel" | "thinkingBudget" | "includeThoughts"
                    )
                }) {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::ReasoningContent,
                        reason_code: TransformReasonCode::UnsupportedReasoning,
                    });
                }
                let level = thinking
                    .get("thinkingLevel")
                    .filter(|value| !value.is_null());
                if level.is_some_and(|level| {
                    !matches!(level.as_str(), Some("minimal" | "low" | "medium" | "high"))
                }) {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                let budget = thinking
                    .get("thinkingBudget")
                    .filter(|value| !value.is_null());
                if budget.is_some_and(|budget| budget.as_i64().is_none())
                    || (level.is_some() && budget.is_some())
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if budget
                    .and_then(Value::as_i64)
                    .is_some_and(|budget| budget < 0)
                {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::ReasoningContent,
                        reason_code: TransformReasonCode::UnsupportedReasoning,
                    });
                }
                if level.is_none() && budget.is_none() {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if budget
                    .and_then(Value::as_i64)
                    .is_some_and(|budget| budget > 0)
                {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::ReasoningContent,
                        reason_code: TransformReasonCode::UnsupportedReasoning,
                    });
                }
                if level.is_some() || budget.is_some() {
                    record_minor_reasoning_mapping(TransformPhase::RequestDecode);
                }
                if thinking
                    .get("includeThoughts")
                    .is_some_and(|include| !include.is_null() && include.as_bool().is_none())
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ReasoningContent,
                    ));
                }
                if thinking.get("includeThoughts").and_then(Value::as_bool) == Some(true) {
                    record_minor_reasoning_drop(TransformPhase::RequestDecode);
                }
            }
            let mut tool_calls = std::collections::HashMap::<String, String>::new();
            let mut pending_by_name =
                std::collections::HashMap::<String, VecDeque<Option<String>>>::new();
            let mut consumed_tool_calls = std::collections::HashSet::<String>::new();
            for content in object_array(data, "contents") {
                match content.get("role").and_then(Value::as_str) {
                    Some("user" | "model") => {}
                    None => record_synthesis(
                        TransformPhase::RequestDecode,
                        TransformSemanticUnit::Role,
                        TransformReasonCode::SyntheticEnvelope,
                    ),
                    Some(_) => {
                        return Err(SourceSemanticError::unknown(TransformSemanticUnit::Role));
                    }
                }
                let parts = object_array(content, "parts");
                if parts.is_empty() {
                    record_no_semantic_output(
                        TransformPhase::RequestDecode,
                        TransformSemanticUnit::RequestEnvelope,
                    );
                }
                validate_gemini_parts(parts, TransformPhase::RequestDecode)?;
                let role = content
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("user");
                let has_function_call = parts.iter().any(|part| part.get("functionCall").is_some());
                let has_function_response = parts
                    .iter()
                    .any(|part| part.get("functionResponse").is_some());
                if (has_function_call
                    && (role != "model"
                        || parts.iter().any(|part| {
                            !matches!(
                                part.as_object()
                                    .and_then(|object| object.keys().next())
                                    .map(String::as_str),
                                Some("functionCall" | "text" | "executableCode")
                            )
                        })))
                    || (has_function_response
                        && (role != "user"
                            || parts.iter().any(|part| {
                                part.get("functionResponse").is_none() && part.get("text").is_none()
                            })))
                {
                    return Err(SourceSemanticError::invalid(
                        TransformSemanticUnit::ToolRoleMessage,
                    ));
                }
                for part in parts {
                    if let Some(call) = part.get("functionCall") {
                        let name = call
                            .get("name")
                            .and_then(Value::as_str)
                            .expect("Gemini function call name was validated")
                            .to_string();
                        let id = call
                            .get("id")
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        if let Some(id) = id.as_ref()
                            && tool_calls.insert(id.clone(), name.clone()).is_some()
                        {
                            return Err(SourceSemanticError::invalid(
                                TransformSemanticUnit::ToolCall,
                            ));
                        }
                        if id.is_none() {
                            record_minor_mapping(
                                TransformPhase::RequestDecode,
                                TransformSemanticUnit::ToolCall,
                                TransformReasonCode::SyntheticCorrelationId,
                            );
                        }
                        pending_by_name.entry(name).or_default().push_back(id);
                    }
                    if let Some(result) = part.get("functionResponse") {
                        let name = result
                            .get("name")
                            .and_then(Value::as_str)
                            .expect("Gemini function response name was validated");
                        let id = result.get("id").and_then(Value::as_str);
                        let matched = if let Some(id) = id {
                            let matched = tool_calls.get(id).map(String::as_str) == Some(name)
                                && consumed_tool_calls.insert(id.to_string());
                            if matched
                                && let Some(pending) = pending_by_name.get_mut(name)
                                && let Some(position) = pending
                                    .iter()
                                    .position(|pending_id| pending_id.as_deref() == Some(id))
                            {
                                pending.remove(position);
                            }
                            matched
                        } else {
                            pending_by_name
                                .get_mut(name)
                                .and_then(VecDeque::pop_front)
                                .is_some()
                        };
                        if !matched {
                            return Err(SourceSemanticError::invalid(
                                TransformSemanticUnit::ToolResult,
                            ));
                        }
                        if id.is_none() {
                            record_minor_mapping(
                                TransformPhase::RequestDecode,
                                TransformSemanticUnit::ToolResult,
                                TransformReasonCode::SyntheticCorrelationId,
                            );
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

pub(in crate::transform) fn validate_upstream_response(
    protocol: UpstreamProtocol,
    data: &Value,
) -> Result<(), SourceSemanticError> {
    match protocol {
        UpstreamProtocol::Openai => {
            require_non_empty_string(data, "id", TransformSemanticUnit::Metadata)?;
            require_non_empty_string(data, "model", TransformSemanticUnit::Model)?;
            if data.get("object").and_then(Value::as_str) != Some("chat.completion") {
                return Err(SourceSemanticError::unknown(
                    TransformSemanticUnit::ResponseEnvelope,
                ));
            }
            let messages = object_array(data, "choices")
                .iter()
                .filter_map(|choice| choice.get("message").cloned())
                .collect::<Vec<_>>();
            if messages
                .iter()
                .any(|message| message.get("role").and_then(Value::as_str) != Some("assistant"))
            {
                return Err(SourceSemanticError::unknown(TransformSemanticUnit::Role));
            }
            validate_openai_tool_calls(&messages, TransformPhase::ResponseDecode)
        }
        UpstreamProtocol::Responses => {
            require_non_empty_string(data, "id", TransformSemanticUnit::Metadata)?;
            require_non_empty_string(data, "model", TransformSemanticUnit::Model)?;
            if data.get("error").is_some_and(|error| !error.is_null()) {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            }
            match data.get("status").and_then(Value::as_str) {
                Some("completed") => {}
                Some("incomplete") => {
                    let reason = data
                        .get("incomplete_details")
                        .and_then(|details| details.get("reason"))
                        .and_then(Value::as_str);
                    if !matches!(
                        reason,
                        Some("max_tokens" | "max_output_tokens" | "content_filter")
                    ) {
                        return Err(SourceSemanticError {
                            semantic_unit: TransformSemanticUnit::Lifecycle,
                            reason_code: TransformReasonCode::UnknownIncompleteReason,
                        });
                    }
                }
                _ => {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: TransformReasonCode::IllegalUpstreamTerminal,
                    });
                }
            }
            if data
                .get("metadata")
                .is_some_and(|metadata| !metadata.is_object())
            {
                return Err(SourceSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            record_synthesis(
                TransformPhase::ResponseDecode,
                TransformSemanticUnit::Metadata,
                TransformReasonCode::SyntheticIndex,
            );
            validate_responses_items(object_array(data, "output"), TransformPhase::ResponseDecode)
        }
        UpstreamProtocol::Anthropic => {
            require_non_empty_string(data, "id", TransformSemanticUnit::Metadata)?;
            require_non_empty_string(data, "model", TransformSemanticUnit::Model)?;
            if data.get("type").and_then(Value::as_str) != Some("message")
                || data.get("role").and_then(Value::as_str) != Some("assistant")
            {
                return Err(SourceSemanticError::unknown(TransformSemanticUnit::Role));
            }
            record_synthesis(
                TransformPhase::ResponseDecode,
                TransformSemanticUnit::Metadata,
                TransformReasonCode::SyntheticIndex,
            );
            record_synthesis(
                TransformPhase::ResponseDecode,
                TransformSemanticUnit::ResponseEnvelope,
                TransformReasonCode::SyntheticEnvelope,
            );
            for block in object_array(data, "content") {
                if !matches!(
                    block.get("type").and_then(Value::as_str),
                    Some("text" | "thinking" | "tool_use")
                ) {
                    return Err(SourceSemanticError::unknown(
                        TransformSemanticUnit::ResponseEnvelope,
                    ));
                }
            }
            match data.get("stop_reason").and_then(Value::as_str) {
                Some(
                    "end_turn"
                    | "stop_sequence"
                    | "tool_use"
                    | "max_tokens"
                    | "model_context_window_exceeded"
                    | "refusal",
                ) => {}
                _ => {
                    return Err(SourceSemanticError::unknown(
                        TransformSemanticUnit::Lifecycle,
                    ));
                }
            }
            Ok(())
        }
        UpstreamProtocol::Gemini => {
            let terminal = classify_gemini_terminal(data);
            match terminal.kind {
                GeminiTerminalKind::ApplicationFailure => {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: TransformReasonCode::UpstreamApplicationFailed,
                    });
                }
                GeminiTerminalKind::ObservationDegraded => {
                    return Err(SourceSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: terminal
                            .reason_code
                            .unwrap_or(TransformReasonCode::IllegalUpstreamTerminal),
                    });
                }
                GeminiTerminalKind::Stop
                | GeminiTerminalKind::MaxTokens
                | GeminiTerminalKind::Safety
                | GeminiTerminalKind::PromptBlock => {}
            }
            let response_id = data
                .get("responseId")
                .filter(|value| !value.is_null())
                .map(|value| {
                    value
                        .as_str()
                        .filter(|value| !value.trim().is_empty())
                        .ok_or_else(|| {
                            SourceSemanticError::invalid(TransformSemanticUnit::Metadata)
                        })
                })
                .transpose()?;
            let candidates = object_array(data, "candidates");
            if !candidates.is_empty()
                && (candidates.len() != 1
                    || candidates[0]
                        .get("index")
                        .is_some_and(|index| index.as_u64() != Some(0)))
            {
                return Err(SourceSemanticError {
                    semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                    reason_code: TransformReasonCode::UnsupportedContent,
                });
            }
            record_synthesis(
                TransformPhase::ResponseDecode,
                TransformSemanticUnit::Metadata,
                TransformReasonCode::SyntheticCorrelationId,
            );
            record_synthesis(
                TransformPhase::ResponseDecode,
                TransformSemanticUnit::Model,
                TransformReasonCode::SyntheticEnvelope,
            );
            record_synthesis(
                TransformPhase::ResponseDecode,
                TransformSemanticUnit::ResponseEnvelope,
                TransformReasonCode::SyntheticEnvelope,
            );
            for (position, candidate) in object_array(data, "candidates").iter().enumerate() {
                if candidate.get("index").is_none() {
                    let _ = position;
                    record_synthesis(
                        TransformPhase::ResponseDecode,
                        TransformSemanticUnit::Metadata,
                        TransformReasonCode::SyntheticIndex,
                    );
                }
                if let Some(content) = candidate.get("content") {
                    if content.get("role").and_then(Value::as_str) != Some("model") {
                        return Err(SourceSemanticError::unknown(TransformSemanticUnit::Role));
                    }
                    validate_gemini_parts(
                        object_array(content, "parts"),
                        TransformPhase::ResponseDecode,
                    )?;
                    for part in object_array(content, "parts") {
                        for field in ["functionCall", "functionResponse"] {
                            if part.get(field).is_some_and(|function| {
                                function.get("id").is_none_or(Value::is_null)
                            }) && response_id.is_none()
                            {
                                return Err(SourceSemanticError {
                                    semantic_unit: if field == "functionCall" {
                                        TransformSemanticUnit::ToolCall
                                    } else {
                                        TransformSemanticUnit::ToolResult
                                    },
                                    reason_code: TransformReasonCode::ToolCorrelationSeedRequired,
                                });
                            }
                        }
                    }
                }
            }
            Ok(())
        }
    }
}
