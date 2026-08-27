use super::*;

pub(super) fn validate_openai_stream_frame(
    value: &Value,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    require_object(value, TransformSemanticUnit::StreamFrame)?;
    require_non_empty_string(value, "id", TransformSemanticUnit::Lifecycle)?;
    require_non_empty_string(value, "model", TransformSemanticUnit::Model)?;
    if value.get("object").and_then(Value::as_str) != Some("chat.completion.chunk") {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::StreamFrame,
        ));
    }

    let choices = require_array_field(value, "choices", TransformSemanticUnit::StreamFrame)?;
    if choices.len() > 1 {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }

    for choice in choices {
        if require_u32(choice, "index", TransformSemanticUnit::Lifecycle)? != 0 {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        let delta = choice.get("delta").ok_or_else(|| {
            SourceStreamSemanticError::invalid(TransformSemanticUnit::StreamFrame)
        })?;
        require_object(delta, TransformSemanticUnit::StreamFrame)?;

        let known_delta_fields = [
            "role",
            "content",
            "reasoning_content",
            "tool_calls",
            "refusal",
            "name",
        ];
        if delta.as_object().is_some_and(|object| {
            object
                .keys()
                .any(|key| !known_delta_fields.contains(&key.as_str()))
        }) {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::StreamFrame,
            ));
        }

        if let Some(role) = delta.get("role").filter(|value| !value.is_null()) {
            if role.as_str() != Some("assistant") {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Role,
                ));
            }
        }
        if !optional_string_is_valid(delta, "content")
            || !optional_string_is_valid(delta, "reasoning_content")
        {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Text,
            ));
        }
        if delta.get("refusal").is_some_and(|value| !value.is_null()) {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Refusal,
            ));
        }
        if delta.get("name").is_some_and(|value| !value.is_null()) {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Role,
            ));
        }
        if delta
            .get("reasoning_content")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty())
            && context.current_content_block_index().is_some()
        {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }

        if let Some(tool_calls) = delta.get("tool_calls").filter(|value| !value.is_null()) {
            let tool_calls = tool_calls.as_array().ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCallDelta)
            })?;
            for call in tool_calls {
                let index = require_u32(call, "index", TransformSemanticUnit::ToolCallDelta)?;
                if call
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind != "function")
                {
                    return Err(SourceStreamSemanticError::unknown(
                        TransformSemanticUnit::ToolCallDelta,
                    ));
                }
                let function = call.get("function").ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCallDelta)
                })?;
                require_object(function, TransformSemanticUnit::ToolCallDelta)?;
                if !optional_string_is_valid(call, "id")
                    || !optional_string_is_valid(function, "name")
                    || !optional_string_is_valid(function, "arguments")
                {
                    return Err(SourceStreamSemanticError::invalid(
                        TransformSemanticUnit::ToolCallDelta,
                    ));
                }

                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty());
                let name = function
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty());
                let arguments = function.get("arguments").and_then(Value::as_str);
                let state = context
                    .openai_source_tool_calls_mut()
                    .entry(index)
                    .or_default();
                if let Some(id) = id {
                    if state.id.as_deref().is_some_and(|known| known != id) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state.id = Some(id.to_string());
                }
                if let Some(name) = name {
                    if state.name.as_deref().is_some_and(|known| known != name) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state.name = Some(name.to_string());
                }
                if let Some(arguments) = arguments {
                    if !try_append_tool_arguments(&mut state.arguments, arguments) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::ToolCallDelta,
                        ));
                    }
                }
            }
        }

        if choice.get("logprobs").is_some_and(|value| !value.is_null()) {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Metadata,
            ));
        }
        let finish_reason = choice.get("finish_reason").and_then(Value::as_str);
        if finish_reason.is_some_and(|reason| {
            !matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
        }) {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        if finish_reason == Some("tool_calls") {
            if context.openai_source_tool_calls().is_empty()
                || context.openai_source_tool_calls().values().any(|state| {
                    state.id.as_deref().is_none_or(str::is_empty)
                        || state.name.as_deref().is_none_or(str::is_empty)
                        || !validate_json_object_text(&state.arguments)
                })
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
            context.openai_source_tool_calls_mut().clear();
        } else if finish_reason.is_some() && !context.openai_source_tool_calls().is_empty() {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
    }

    if let Some(usage) = value.get("usage").filter(|value| !value.is_null()) {
        require_object(usage, TransformSemanticUnit::Usage)?;
        for field in ["prompt_tokens", "completion_tokens", "total_tokens"] {
            require_u32(usage, field, TransformSemanticUnit::Usage)?;
        }
    }
    Ok(())
}

pub(in crate::transform) fn validate_openai_stream_chunk(
    chunk: &openai_wire::OpenAiChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    if chunk.id.is_empty() {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }
    if chunk.model.is_empty() {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Model,
        ));
    }
    if chunk.object != "chat.completion.chunk" {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::StreamFrame,
        ));
    }
    if chunk.choices.len() > 1 {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }

    for choice in &chunk.choices {
        if choice.index != 0 {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        if choice
            .delta
            .role
            .as_deref()
            .is_some_and(|role| role != "assistant")
        {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Role,
            ));
        }
        if choice.delta.refusal.is_some() {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Refusal,
            ));
        }
        if choice.delta.name.is_some() {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Role,
            ));
        }
        if choice
            .delta
            .reasoning_content
            .as_deref()
            .is_some_and(|text| !text.is_empty())
            && context.current_content_block_index().is_some()
        {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }

        if let Some(tool_calls) = &choice.delta.tool_calls {
            for call in tool_calls {
                if call.type_.as_deref().is_some_and(|kind| kind != "function") {
                    return Err(SourceStreamSemanticError::unknown(
                        TransformSemanticUnit::ToolCallDelta,
                    ));
                }
                let id = call.id.as_deref().filter(|value| !value.is_empty());
                let name = call
                    .function
                    .name
                    .as_deref()
                    .filter(|value| !value.is_empty());
                let state = context
                    .openai_source_tool_calls_mut()
                    .entry(call.index)
                    .or_default();
                if let Some(id) = id {
                    if state.id.as_deref().is_some_and(|known| known != id) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state.id = Some(id.to_string());
                }
                if let Some(name) = name {
                    if state.name.as_deref().is_some_and(|known| known != name) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state.name = Some(name.to_string());
                }
                if let Some(arguments) = &call.function.arguments {
                    if !try_append_tool_arguments(&mut state.arguments, arguments) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::ToolCallDelta,
                        ));
                    }
                }
            }
        }

        if choice.logprobs.is_some() {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Metadata,
            ));
        }
        if choice.finish_reason.as_deref().is_some_and(|reason| {
            !matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
        }) {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        if choice.finish_reason.as_deref() == Some("tool_calls") {
            if context.openai_source_tool_calls().is_empty()
                || context.openai_source_tool_calls().values().any(|state| {
                    state.id.as_deref().is_none_or(str::is_empty)
                        || state.name.as_deref().is_none_or(str::is_empty)
                        || !validate_json_object_text(&state.arguments)
                })
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
            context.openai_source_tool_calls_mut().clear();
        } else if choice.finish_reason.is_some() && !context.openai_source_tool_calls().is_empty() {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
    }
    Ok(())
}
