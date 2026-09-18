use super::*;

pub(super) fn validate_anthropic_content_block(
    block: &Value,
) -> Result<AnthropicActiveBlockKind, SourceStreamSemanticError> {
    require_object(block, TransformSemanticUnit::StreamFrame)?;
    match require_non_empty_string(block, "type", TransformSemanticUnit::StreamFrame)? {
        "text" => {
            if block.get("text").and_then(Value::as_str).is_none() {
                Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Text,
                ))
            } else {
                Ok(AnthropicActiveBlockKind::Text)
            }
        }
        "thinking" => {
            if block.get("thinking").and_then(Value::as_str).is_none()
                || !optional_string_is_valid(block, "signature")
            {
                Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ReasoningDelta,
                ))
            } else {
                Ok(AnthropicActiveBlockKind::Thinking)
            }
        }
        "tool_use" => {
            require_non_empty_string(block, "id", TransformSemanticUnit::ToolCall)?;
            require_non_empty_string(block, "name", TransformSemanticUnit::ToolCall)?;
            require_object(
                block.get("input").ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCall)
                })?,
                TransformSemanticUnit::ToolCall,
            )?;
            Ok(AnthropicActiveBlockKind::ToolUse)
        }
        _ => Err(SourceStreamSemanticError::unknown(
            TransformSemanticUnit::StreamFrame,
        )),
    }
}

pub(super) fn validate_anthropic_stream_frame(
    value: &Value,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    require_object(value, TransformSemanticUnit::StreamFrame)?;
    let event_type = require_non_empty_string(value, "type", TransformSemanticUnit::Lifecycle)?;
    if context.anthropic_session_mut().source_message_stopped
        || context.anthropic_session_mut().source_error_seen
    {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }
    match event_type {
        "message_start" => {
            if context.anthropic_session_mut().source_message_started {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let message = value.get("message").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ResponseEnvelope)
            })?;
            require_non_empty_string(message, "id", TransformSemanticUnit::Lifecycle)?;
            require_non_empty_string(message, "model", TransformSemanticUnit::Model)?;
            if message.get("type").and_then(Value::as_str) != Some("message")
                || message.get("role").and_then(Value::as_str) != Some("assistant")
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Role,
                ));
            }
            if let Some(blocks) = message.get("content").filter(|value| !value.is_null()) {
                for block in blocks.as_array().ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::StreamFrame)
                })? {
                    validate_anthropic_content_block(block)?;
                }
            }
            context.anthropic_session_mut().source_message_started = true;
        }
        "content_block_start" => {
            if !context.anthropic_session_mut().source_message_started {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let index = require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            if context.anthropic_active_blocks().contains_key(&index) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let content_block = value.get("content_block").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::StreamFrame)
            })?;
            validate_anthropic_content_block(content_block)?;
            if content_block.get("type").and_then(Value::as_str) == Some("tool_use")
                && content_block
                    .get("input")
                    .and_then(Value::as_object)
                    .is_some_and(|input| !input.is_empty())
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
        }
        "content_block_delta" => {
            let index = require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            let active_kind = context
                .anthropic_active_blocks()
                .get(&index)
                .map(|block| block.kind)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?;
            let delta = value.get("delta").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::StreamFrame)
            })?;
            let delta_type =
                require_non_empty_string(delta, "type", TransformSemanticUnit::StreamFrame)?;
            let valid = match delta_type {
                "text_delta" => {
                    active_kind == AnthropicActiveBlockKind::Text
                        && delta.get("text").and_then(Value::as_str).is_some()
                }
                "input_json_delta" => {
                    active_kind == AnthropicActiveBlockKind::ToolUse
                        && delta.get("partial_json").and_then(Value::as_str).is_some()
                }
                "thinking_delta" => {
                    active_kind == AnthropicActiveBlockKind::Thinking
                        && delta.get("thinking").and_then(Value::as_str).is_some()
                }
                "signature_delta" => {
                    active_kind == AnthropicActiveBlockKind::Thinking
                        && delta.get("signature").and_then(Value::as_str).is_some()
                }
                _ => {
                    return Err(SourceStreamSemanticError::unknown(
                        TransformSemanticUnit::StreamFrame,
                    ));
                }
            };
            if !valid {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
        }
        "content_block_stop" => {
            let index = require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            let block = context
                .anthropic_active_blocks()
                .get(&index)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?;
            if block.kind == AnthropicActiveBlockKind::ToolUse
                && !validate_json_object_text(&block.text)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
        }
        "message_delta" => {
            if !context.anthropic_session_mut().source_message_started {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let delta = value.get("delta").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
            })?;
            if let Some(reason) = delta.get("stop_reason").and_then(Value::as_str) {
                if !matches!(
                    reason,
                    "end_turn" | "stop_sequence" | "tool_use" | "max_tokens"
                ) {
                    return Err(SourceStreamSemanticError::unknown(
                        TransformSemanticUnit::Lifecycle,
                    ));
                }
            }
            if let Some(usage) = value
                .get("usage")
                .or_else(|| delta.get("usage"))
                .filter(|value| !value.is_null())
            {
                require_u32(usage, "input_tokens", TransformSemanticUnit::Usage)?;
                require_u32(usage, "output_tokens", TransformSemanticUnit::Usage)?;
            }
        }
        "message_stop" => {
            if !context.anthropic_session_mut().source_message_started
                || !context.anthropic_active_blocks().is_empty()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            context.anthropic_session_mut().source_message_stopped = true;
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        "ping" => record_source_no_output(TransformSemanticUnit::Lifecycle),
        "error" => {
            if value.get("error").is_none_or(Value::is_null) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::StreamError,
                ));
            }
        }
        _ => {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::StreamFrame,
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_typed_anthropic_content_block(
    block: &anthropic_wire::AnthropicContentBlock,
) -> Result<AnthropicActiveBlockKind, SourceStreamSemanticError> {
    match block {
        anthropic_wire::AnthropicContentBlock::Text { .. } => Ok(AnthropicActiveBlockKind::Text),
        anthropic_wire::AnthropicContentBlock::Thinking { .. } => {
            Ok(AnthropicActiveBlockKind::Thinking)
        }
        anthropic_wire::AnthropicContentBlock::ToolUse { id, name, input } => {
            if id.is_empty() || name.is_empty() || !input.is_object() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCall,
                ));
            }
            Ok(AnthropicActiveBlockKind::ToolUse)
        }
    }
}

pub(in crate::transform) fn validate_anthropic_stream_event(
    event: &anthropic_wire::AnthropicEvent,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    if context.anthropic_session_mut().source_message_stopped
        || context.anthropic_session_mut().source_error_seen
    {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }
    match event {
        anthropic_wire::AnthropicEvent::MessageStart { message } => {
            if context.anthropic_session_mut().source_message_started
                || context.anthropic_session_mut().source_message_delta_seen
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if message.id.is_empty() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if message.model.is_empty() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Model,
                ));
            }
            if message.type_ != "message" || message.role != "assistant" {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Role,
                ));
            }
            if message
                .content
                .as_ref()
                .is_some_and(|blocks| !blocks.is_empty())
                || message.stop_reason.is_some()
                || message.stop_sequence.is_some()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            context.anthropic_session_mut().source_message_started = true;
        }
        anthropic_wire::AnthropicEvent::ContentBlockStart {
            index,
            content_block,
        } => {
            if !context.anthropic_session_mut().source_message_started
                || context.anthropic_session_mut().source_message_delta_seen
                || !context.anthropic_active_blocks().is_empty()
                || context.anthropic_active_blocks().contains_key(index)
                || *index != context.anthropic_session_mut().source_next_block_index
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let kind = validate_typed_anthropic_content_block(content_block)?;
            if kind == AnthropicActiveBlockKind::ToolUse
                && matches!(
                    content_block,
                    anthropic_wire::AnthropicContentBlock::ToolUse { input, .. }
                        if input.as_object().is_some_and(|input| !input.is_empty())
                )
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            context.anthropic_session_mut().source_next_block_index = context
                .anthropic_session_mut()
                .source_next_block_index
                .checked_add(1)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?;
        }
        anthropic_wire::AnthropicEvent::ContentBlockDelta { index, delta } => {
            if context.anthropic_session_mut().source_message_delta_seen {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let active_kind = context
                .anthropic_active_blocks()
                .get(index)
                .map(|block| block.kind)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?;
            let valid = match (active_kind, delta) {
                (
                    AnthropicActiveBlockKind::Text,
                    anthropic_wire::AnthropicContentDelta::TextDelta { .. },
                )
                | (
                    AnthropicActiveBlockKind::ToolUse,
                    anthropic_wire::AnthropicContentDelta::InputJsonDelta { .. },
                ) => true,
                (
                    AnthropicActiveBlockKind::Thinking,
                    anthropic_wire::AnthropicContentDelta::ThinkingDelta { .. },
                ) => !context
                    .anthropic_active_blocks()
                    .get(index)
                    .is_some_and(|block| block.signature_seen),
                (
                    AnthropicActiveBlockKind::Thinking,
                    anthropic_wire::AnthropicContentDelta::SignatureDelta { signature },
                ) => {
                    !signature.is_empty()
                        && !context
                            .anthropic_active_blocks()
                            .get(index)
                            .is_some_and(|block| block.signature_seen)
                }
                _ => false,
            };
            if !valid {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if matches!(
                delta,
                anthropic_wire::AnthropicContentDelta::SignatureDelta { .. }
            ) && let Some(block) = context.anthropic_active_blocks_mut().get_mut(index)
            {
                block.signature_seen = true;
            }
        }
        anthropic_wire::AnthropicEvent::ContentBlockStop { index } => {
            if context.anthropic_session_mut().source_message_delta_seen {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let block = context
                .anthropic_active_blocks()
                .get(index)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?;
            if block.kind == AnthropicActiveBlockKind::ToolUse
                && !validate_json_object_text(&block.text)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
            if block.kind == AnthropicActiveBlockKind::Thinking
                && !block.signature_seen
                && !context.is_deepseek_messages_source()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ReasoningDelta,
                ));
            }
        }
        anthropic_wire::AnthropicEvent::MessageDelta { delta, usage: _ } => {
            if !context.anthropic_session_mut().source_message_started
                || context.anthropic_session_mut().source_message_delta_seen
                || !context.anthropic_active_blocks().is_empty()
                || delta.stop_reason.is_none()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if delta.stop_reason.as_deref().is_some_and(|reason| {
                !matches!(
                    reason,
                    "end_turn"
                        | "stop_sequence"
                        | "tool_use"
                        | "max_tokens"
                        | "model_context_window_exceeded"
                        | "refusal"
                )
            }) {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            context.anthropic_session_mut().source_message_delta_seen = true;
        }
        anthropic_wire::AnthropicEvent::MessageStop => {
            if !context.anthropic_session_mut().source_message_started
                || !context.anthropic_session_mut().source_message_delta_seen
                || !context.anthropic_active_blocks().is_empty()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            context.anthropic_session_mut().source_message_stopped = true;
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        anthropic_wire::AnthropicEvent::Ping => {
            if !context.anthropic_session_mut().source_message_started {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle)
        }
        anthropic_wire::AnthropicEvent::Error { error } => {
            if error.is_null() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::StreamError,
                ));
            }
            context.anthropic_session_mut().source_error_seen = true;
        }
        anthropic_wire::AnthropicEvent::Unknown => {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::StreamFrame,
            ));
        }
    }
    Ok(())
}
