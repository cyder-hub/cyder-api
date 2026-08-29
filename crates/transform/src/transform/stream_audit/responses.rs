use super::*;

pub(super) fn responses_item_identity(
    item: &Value,
) -> Result<(&str, &str), SourceStreamSemanticError> {
    let kind = require_non_empty_string(item, "type", TransformSemanticUnit::ResponsesUnknownItem)?;
    if !matches!(
        kind,
        "message" | "function_call" | "function_call_output" | "reasoning"
    ) {
        return Err(SourceStreamSemanticError::unknown(
            TransformSemanticUnit::ResponsesUnknownItem,
        ));
    }
    let id = require_non_empty_string(item, "id", TransformSemanticUnit::Lifecycle)?;
    Ok((kind, id))
}

pub(super) fn responses_message_text(item: &Value) -> Result<String, SourceStreamSemanticError> {
    let mut text = String::new();
    for part in require_array_field(item, "content", TransformSemanticUnit::Text)? {
        let kind =
            require_non_empty_string(part, "type", TransformSemanticUnit::ResponsesUnknownItem)?;
        match kind {
            "output_text" | "text" | "summary_text" | "reasoning_text" => {
                text.push_str(part.get("text").and_then(Value::as_str).ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Text)
                })?);
                if part
                    .get("annotations")
                    .and_then(Value::as_array)
                    .is_some_and(|annotations| !annotations.is_empty())
                    || part
                        .get("logprobs")
                        .and_then(Value::as_array)
                        .is_some_and(|logprobs| !logprobs.is_empty())
                {
                    return Err(SourceStreamSemanticError::unknown(
                        TransformSemanticUnit::Metadata,
                    ));
                }
            }
            "refusal" => {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Refusal,
                ));
            }
            _ => {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::ResponsesUnknownItem,
                ));
            }
        }
    }
    Ok(text)
}

pub(super) fn validate_responses_stream_frame(
    value: &Value,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    require_object(value, TransformSemanticUnit::StreamFrame)?;
    if value.get("type").is_none() {
        require_non_empty_string(value, "id", TransformSemanticUnit::Lifecycle)?;
        require_non_empty_string(value, "model", TransformSemanticUnit::Model)?;
        let item = value.get("delta").ok_or_else(|| {
            SourceStreamSemanticError::invalid(TransformSemanticUnit::ResponsesUnknownItem)
        })?;
        let (kind, _) = responses_item_identity(item)?;
        if kind == "function_call" {
            let arguments = item
                .get("arguments")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCallDelta)
                })?;
            if !validate_json_object_text(arguments) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
        }
        record_source_synthesis(
            TransformSemanticUnit::Lifecycle,
            TransformReasonCode::SyntheticEnvelope,
        );
        record_source_synthesis(
            TransformSemanticUnit::Lifecycle,
            TransformReasonCode::SyntheticIndex,
        );
        return Ok(());
    }
    let event_type = require_non_empty_string(value, "type", TransformSemanticUnit::Lifecycle)?;
    let state = context.responses_mut();
    if state.source_terminal_seen {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }

    match event_type {
        "response.created" => {
            if state.source_created_seen {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let response = value.get("response").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ResponseEnvelope)
            })?;
            let response_id =
                require_non_empty_string(response, "id", TransformSemanticUnit::Lifecycle)?;
            let response_model =
                require_non_empty_string(response, "model", TransformSemanticUnit::Model)?;
            if response.get("status").and_then(Value::as_str) != Some("in_progress") {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state.source_created_seen = true;
            state.source_response_id = Some(response_id.to_string());
            state.source_response_model = Some(response_model.to_string());
        }
        "response.output_item.added" => {
            if !state.source_created_seen {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let output_index =
                require_u32(value, "output_index", TransformSemanticUnit::Lifecycle)?;
            let item = value.get("item").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ResponsesUnknownItem)
            })?;
            let (kind, id) = responses_item_identity(item)?;
            if state
                .source_output_item_ids
                .insert(output_index, id.to_string())
                .is_some()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            match kind {
                "message" => {
                    if !responses_message_text(item)?.is_empty() {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state
                        .source_output_text
                        .insert(id.to_string(), String::new());
                }
                "function_call" => {
                    require_non_empty_string(item, "call_id", TransformSemanticUnit::ToolCall)?;
                    require_non_empty_string(item, "name", TransformSemanticUnit::ToolCall)?;
                    let arguments =
                        item.get("arguments")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                SourceStreamSemanticError::invalid(
                                    TransformSemanticUnit::ToolCallDelta,
                                )
                            })?;
                    if !arguments.is_empty() {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state
                        .source_tool_arguments
                        .insert(id.to_string(), String::new());
                }
                "function_call_output" | "reasoning" => {}
                _ => unreachable!("responses item kind was checked above"),
            }
        }
        "response.output_text.delta" => {
            let item_id =
                require_non_empty_string(value, "item_id", TransformSemanticUnit::Lifecycle)?;
            require_u32(value, "output_index", TransformSemanticUnit::Lifecycle)?;
            require_u32(value, "content_index", TransformSemanticUnit::Lifecycle)?;
            let delta = value
                .get("delta")
                .and_then(Value::as_str)
                .ok_or_else(|| SourceStreamSemanticError::invalid(TransformSemanticUnit::Text))?;
            state
                .source_output_text
                .get_mut(item_id)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?
                .push_str(delta);
        }
        "response.function_call_arguments.delta" => {
            let item_id =
                require_non_empty_string(value, "item_id", TransformSemanticUnit::Lifecycle)?;
            require_u32(value, "output_index", TransformSemanticUnit::Lifecycle)?;
            let delta = value.get("delta").and_then(Value::as_str).ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCallDelta)
            })?;
            let arguments_buffer =
                state
                    .source_tool_arguments
                    .get_mut(item_id)
                    .ok_or_else(|| {
                        SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                    })?;
            if !try_append_tool_arguments(arguments_buffer, delta) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
        }
        "response.function_call_arguments.done" => {
            let item_id =
                require_non_empty_string(value, "item_id", TransformSemanticUnit::Lifecycle)?;
            require_u32(value, "output_index", TransformSemanticUnit::Lifecycle)?;
            let arguments = value
                .get("arguments")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCallDelta)
                })?;
            if state.source_tool_arguments.get(item_id).map(String::as_str) != Some(arguments)
                || !validate_json_object_text(arguments)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        "response.output_item.done" => {
            let output_index =
                require_u32(value, "output_index", TransformSemanticUnit::Lifecycle)?;
            let item = value.get("item").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ResponsesUnknownItem)
            })?;
            let (kind, id) = responses_item_identity(item)?;
            if state
                .source_output_item_ids
                .get(&output_index)
                .map(String::as_str)
                != Some(id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            match kind {
                "message" => {
                    if state.source_output_text.get(id) != Some(&responses_message_text(item)?) {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                }
                "function_call" => {
                    let arguments =
                        item.get("arguments")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                SourceStreamSemanticError::invalid(
                                    TransformSemanticUnit::ToolCallDelta,
                                )
                            })?;
                    if state.source_tool_arguments.get(id).map(String::as_str) != Some(arguments)
                        || !validate_json_object_text(arguments)
                    {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::ToolCallDelta,
                        ));
                    }
                }
                "function_call_output" | "reasoning" => {}
                _ => unreachable!("responses item kind was checked above"),
            }
        }
        "response.content_part.added" | "response.content_part.done" => {
            require_non_empty_string(value, "item_id", TransformSemanticUnit::Lifecycle)?;
            require_u32(value, "content_index", TransformSemanticUnit::Lifecycle)?;
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        "response.reasoning_summary_part.added" | "response.reasoning_summary_part.done" => {
            require_non_empty_string(value, "item_id", TransformSemanticUnit::Lifecycle)?;
            require_u32(value, "summary_index", TransformSemanticUnit::Lifecycle)?;
        }
        "response.completed" | "response.incomplete" => {
            if !state.source_created_seen {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let response = value.get("response").ok_or_else(|| {
                SourceStreamSemanticError::invalid(TransformSemanticUnit::ResponseEnvelope)
            })?;
            let response_id =
                require_non_empty_string(response, "id", TransformSemanticUnit::Lifecycle)?;
            let response_model =
                require_non_empty_string(response, "model", TransformSemanticUnit::Model)?;
            if state.source_response_id.as_deref() != Some(response_id)
                || state.source_response_model.as_deref() != Some(response_model)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let expected_status = if event_type == "response.completed" {
                "completed"
            } else {
                "incomplete"
            };
            if response.get("status").and_then(Value::as_str) != Some(expected_status)
                || response.get("error").is_some_and(|error| !error.is_null())
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if response
                .get("metadata")
                .and_then(Value::as_object)
                .is_some_and(|metadata| !metadata.is_empty())
            {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Metadata,
                ));
            }
            state.source_terminal_seen = true;
        }
        "response.message.start" => {
            if let Some(id) = value.get("id").filter(|value| !value.is_null()) {
                if id.as_str().is_none_or(str::is_empty) {
                    return Err(SourceStreamSemanticError::invalid(
                        TransformSemanticUnit::Lifecycle,
                    ));
                }
            } else {
                record_source_synthesis(
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::SyntheticCorrelationId,
                );
            }
            let role = require_non_empty_string(value, "role", TransformSemanticUnit::Role)?;
            if role != "assistant" {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Role,
                ));
            }
        }
        "response.message.delta" => {
            if !optional_string_is_valid(value, "finish_reason") {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
        }
        "response.message.stop" => record_source_no_output(TransformSemanticUnit::Lifecycle),
        "response.content_block.start" | "response.content_block.stop" => {
            require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        "response.content_block.delta" => {
            require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            if value.get("text").and_then(Value::as_str).is_none() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Text,
                ));
            }
        }
        "response.tool_call.start" => {
            require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            require_non_empty_string(value, "id", TransformSemanticUnit::ToolCall)?;
            require_non_empty_string(value, "name", TransformSemanticUnit::ToolCall)?;
        }
        "response.tool_call.arguments.delta" => {
            require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            if value.get("arguments").and_then(Value::as_str).is_none() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
        }
        "response.tool_call.stop" | "response.reasoning.start" | "response.reasoning.stop" => {
            require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        "response.reasoning.delta" => {
            require_u32(value, "index", TransformSemanticUnit::Lifecycle)?;
            if value.get("text").and_then(Value::as_str).is_none() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ReasoningDelta,
                ));
            }
        }
        "response.usage" => {
            require_object(
                value.get("usage").ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Usage)
                })?,
                TransformSemanticUnit::Usage,
            )?;
        }
        "response.blob" => {
            if value.get("data").is_none() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::BlobDelta,
                ));
            }
        }
        "response.error" => {
            if value.get("error").is_none_or(Value::is_null) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::StreamError,
                ));
            }
        }
        _ => {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::ResponsesUnknownItem,
            ));
        }
    }
    Ok(())
}

pub(super) fn typed_responses_item_id(
    item: &responses_wire::ItemField,
) -> Result<&str, SourceStreamSemanticError> {
    let id = match item {
        responses_wire::ItemField::Message(item) if item._type == "message" => &item.id,
        responses_wire::ItemField::FunctionCall(item) if item._type == "function_call" => &item.id,
        responses_wire::ItemField::FunctionCallOutput(item)
            if item._type == "function_call_output" =>
        {
            &item.id
        }
        responses_wire::ItemField::Reasoning(item) if item._type == "reasoning" => &item.id,
        responses_wire::ItemField::Unknown(_) => {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::ResponsesUnknownItem,
            ));
        }
        _ => {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::ResponsesUnknownItem,
            ));
        }
    };
    if id.is_empty() {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }
    Ok(id)
}

pub(super) fn typed_responses_message_content(
    item: &responses_wire::Message,
) -> Result<(String, String), SourceStreamSemanticError> {
    let mut text = String::new();
    let mut refusal = String::new();
    for part in &item.content {
        match part {
            responses_wire::ItemContentPart::OutputText {
                text: part_text,
                annotations,
                logprobs,
            } => {
                text.push_str(part_text);
                if !annotations.is_empty() {
                    record_source_drop(TransformSemanticUnit::Metadata);
                }
                if logprobs
                    .as_ref()
                    .is_some_and(|logprobs| !logprobs.is_empty())
                {
                    return Err(SourceStreamSemanticError::unknown(
                        TransformSemanticUnit::Metadata,
                    ));
                }
            }
            responses_wire::ItemContentPart::Text { text: part_text }
            | responses_wire::ItemContentPart::SummaryText { text: part_text }
            | responses_wire::ItemContentPart::ReasoningText { text: part_text } => {
                text.push_str(part_text);
            }
            responses_wire::ItemContentPart::Refusal {
                refusal: part_refusal,
            } => {
                refusal.push_str(part_refusal);
            }
            responses_wire::ItemContentPart::InputText { .. }
            | responses_wire::ItemContentPart::InputImage { .. }
            | responses_wire::ItemContentPart::InputAudio { .. }
            | responses_wire::ItemContentPart::InputFile { .. } => {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::ResponsesUnknownItem,
                ));
            }
        }
    }
    Ok((text, refusal))
}

pub(in crate::transform) fn validate_responses_stream_chunk(
    chunk: &responses_wire::ResponsesChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    use responses_wire::{ItemField, ResponseStatus, ResponsesStreamEvent};

    let state = context.responses_mut();
    if state.source_terminal_seen {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }
    if let Some(sequence_number) = chunk.sequence_number {
        if state
            .source_last_sequence_number
            .is_some_and(|previous| sequence_number <= previous)
        {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        state.source_last_sequence_number = Some(sequence_number);
    }
    match &chunk.event {
        ResponsesStreamEvent::Item(item) => {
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
            typed_responses_item_id(item)?;
            if let ItemField::FunctionCall(call) = item {
                if !validate_json_object_text(&call.arguments) {
                    return Err(SourceStreamSemanticError::invalid(
                        TransformSemanticUnit::ToolCallDelta,
                    ));
                }
            }
            record_source_synthesis(
                TransformSemanticUnit::Lifecycle,
                TransformReasonCode::SyntheticEnvelope,
            );
            record_source_synthesis(
                TransformSemanticUnit::Lifecycle,
                TransformReasonCode::SyntheticIndex,
            );
        }
        ResponsesStreamEvent::ResponseCreated { response } => {
            if state.source_created_seen || response.id.is_empty() || response.model.is_empty() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if response.status != ResponseStatus::InProgress {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state.source_created_seen = true;
            state.source_response_id = Some(response.id.clone());
            state.source_response_model = Some(response.model.clone());
        }
        ResponsesStreamEvent::ResponseQueued { response }
        | ResponsesStreamEvent::ResponseInProgress { response } => {
            if !state.source_created_seen
                || response.id.is_empty()
                || response.model.is_empty()
                || state.source_response_id.as_deref() != Some(response.id.as_str())
                || state.source_response_model.as_deref() != Some(response.model.as_str())
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let (expected_status, already_seen) =
                if matches!(&chunk.event, ResponsesStreamEvent::ResponseQueued { .. }) {
                    (ResponseStatus::Queued, &mut state.source_queued_seen)
                } else {
                    (
                        ResponseStatus::InProgress,
                        &mut state.source_in_progress_seen,
                    )
                };
            if *already_seen || response.status != expected_status || response.error.is_some() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            *already_seen = true;
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::OutputItemAdded { output_index, item } => {
            if !state.source_created_seen {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let id = typed_responses_item_id(item)?;
            if state
                .source_output_item_ids
                .insert(*output_index, id.to_string())
                .is_some()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            match item {
                ItemField::Message(message) => {
                    let (text, refusal) = typed_responses_message_content(message)?;
                    if !text.is_empty() || !refusal.is_empty() {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                    state
                        .source_output_text
                        .insert(id.to_string(), String::new());
                    state
                        .source_refusal_text
                        .insert(id.to_string(), String::new());
                }
                ItemField::FunctionCall(call) => {
                    if call.call_id.is_empty() || call.name.is_empty() || !call.arguments.is_empty()
                    {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::ToolCall,
                        ));
                    }
                    state
                        .source_tool_arguments
                        .insert(id.to_string(), String::new());
                }
                ItemField::FunctionCallOutput(_) | ItemField::Reasoning(_) => {}
                ItemField::Unknown(_) => unreachable!("item identity rejected unknown item"),
            }
        }
        ResponsesStreamEvent::ContentBlockDelta {
            item_index,
            item_id,
            part_index,
            text,
            ..
        } if item_id.is_some() => {
            let Some(output_index) = item_index else {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            };
            let item_id = item_id.as_deref().expect("guarded item id");
            if part_index.is_none()
                || state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state
                .source_output_text
                .get_mut(item_id)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?
                .push_str(text);
        }
        ResponsesStreamEvent::ToolCallArgumentsDelta {
            item_index,
            item_id,
            arguments,
            ..
        } if item_id.is_some() => {
            let Some(output_index) = item_index else {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            };
            let item_id = item_id.as_deref().expect("guarded item id");
            if state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let arguments_buffer =
                state
                    .source_tool_arguments
                    .get_mut(item_id)
                    .ok_or_else(|| {
                        SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                    })?;
            if !try_append_tool_arguments(arguments_buffer, arguments) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
        }
        ResponsesStreamEvent::ToolCallArgumentsDone {
            item_index,
            item_id,
            arguments,
            ..
        } => {
            let Some(output_index) = item_index else {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            };
            let Some(item_id) = item_id.as_deref() else {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            };
            if state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if state.source_tool_arguments.get(item_id).map(String::as_str) != Some(arguments)
                || !validate_json_object_text(arguments)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCallDelta,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::OutputItemDone { output_index, item } => {
            let id = typed_responses_item_id(item)?;
            if state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            match item {
                ItemField::Message(message) => {
                    let (text, refusal) = typed_responses_message_content(message)?;
                    if state.source_output_text.get(id) != Some(&text)
                        || state.source_refusal_text.get(id) != Some(&refusal)
                    {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::Lifecycle,
                        ));
                    }
                }
                ItemField::FunctionCall(call) => {
                    if state.source_tool_arguments.get(id).map(String::as_str)
                        != Some(call.arguments.as_str())
                        || !validate_json_object_text(&call.arguments)
                    {
                        return Err(SourceStreamSemanticError::invalid(
                            TransformSemanticUnit::ToolCallDelta,
                        ));
                    }
                }
                ItemField::FunctionCallOutput(_) | ItemField::Reasoning(_) => {}
                ItemField::Unknown(_) => unreachable!("item identity rejected unknown item"),
            }
            state.source_output_items_done.insert(*output_index);
        }
        ResponsesStreamEvent::ContentPartAdded {
            item_id,
            content_index,
        } => {
            if item_id.is_empty()
                || !state
                    .source_output_item_ids
                    .values()
                    .any(|known_id| known_id == item_id)
                || !state
                    .source_content_parts
                    .insert((item_id.clone(), *content_index))
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::ContentPartDone {
            item_id,
            content_index,
        } => {
            if !state
                .source_content_parts
                .remove(&(item_id.clone(), *content_index))
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::OutputTextDone {
            item_id,
            output_index,
            content_index: _,
            text,
        } => {
            if state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
                || state.source_output_text.get(item_id) != Some(text)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::RefusalDelta {
            item_id,
            output_index,
            delta,
            ..
        } => {
            if state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state
                .source_refusal_text
                .get_mut(item_id)
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?
                .push_str(delta);
        }
        ResponsesStreamEvent::RefusalDone {
            item_id,
            output_index,
            refusal,
            ..
        } => {
            if state.source_output_items_done.contains(output_index)
                || state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
                || state.source_refusal_text.get(item_id) != Some(refusal)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::AnnotationAdded {
            item_id,
            output_index,
            annotation,
            ..
        } => {
            if state
                .source_output_item_ids
                .get(output_index)
                .map(String::as_str)
                != Some(item_id)
                || !annotation.is_object()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Metadata,
                ));
            }
            record_source_drop(TransformSemanticUnit::Metadata);
        }
        ResponsesStreamEvent::ReasoningSummaryPartAdded {
            item_id,
            summary_index,
        } => {
            if item_id.is_empty()
                || !state
                    .source_output_item_ids
                    .values()
                    .any(|known_id| known_id == item_id)
                || !state
                    .source_reasoning_parts
                    .insert((item_id.clone(), *summary_index))
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state
                .source_reasoning_text
                .insert((item_id.clone(), *summary_index), String::new());
        }
        ResponsesStreamEvent::ReasoningSummaryPartDone {
            item_id,
            summary_index,
        } => {
            if !state
                .source_reasoning_parts
                .remove(&(item_id.clone(), *summary_index))
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
        }
        ResponsesStreamEvent::ReasoningDelta {
            item_index,
            item_id: Some(item_id),
            part_index: Some(part_index),
            text,
            ..
        } => {
            if let Some(output_index) = item_index {
                if state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
                {
                    return Err(SourceStreamSemanticError::invalid(
                        TransformSemanticUnit::Lifecycle,
                    ));
                }
                state
                    .source_reasoning_text
                    .entry((item_id.clone(), *part_index))
                    .or_default()
                    .push_str(text);
            } else {
                state
                    .source_reasoning_text
                    .get_mut(&(item_id.clone(), *part_index))
                    .ok_or_else(|| {
                        SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                    })?
                    .push_str(text);
            }
        }
        ResponsesStreamEvent::ReasoningDone {
            item_id,
            item_index,
            part_index,
            text,
            ..
        } => {
            if let Some(output_index) = item_index
                && state
                    .source_output_item_ids
                    .get(output_index)
                    .map(String::as_str)
                    != Some(item_id)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if state
                .source_reasoning_text
                .get(&(item_id.clone(), *part_index))
                != Some(text)
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            record_source_no_output(TransformSemanticUnit::Lifecycle);
        }
        ResponsesStreamEvent::ResponseCompleted { response }
        | ResponsesStreamEvent::ResponseIncomplete { response } => {
            if !state.source_created_seen
                || response.id.is_empty()
                || response.model.is_empty()
                || state.source_response_id.as_deref() != Some(response.id.as_str())
                || state.source_response_model.as_deref() != Some(response.model.as_str())
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let expected = if matches!(&chunk.event, ResponsesStreamEvent::ResponseCompleted { .. })
            {
                ResponseStatus::Completed
            } else {
                ResponseStatus::Incomplete
            };
            if response.status != expected
                || response.error.is_some()
                || response
                    .metadata
                    .as_object()
                    .is_some_and(|metadata| !metadata.is_empty())
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if response.status == ResponseStatus::Incomplete {
                let reason = response
                    .incomplete_details
                    .as_ref()
                    .map(|details| details.reason.as_str());
                if !matches!(
                    reason,
                    Some("max_tokens" | "max_output_tokens" | "content_filter")
                ) {
                    return Err(SourceStreamSemanticError {
                        semantic_unit: TransformSemanticUnit::Lifecycle,
                        reason_code: TransformReasonCode::UnknownIncompleteReason,
                    });
                }
            }
            if !state.source_content_parts.is_empty()
                || !state.source_reasoning_parts.is_empty()
                || state.source_output_items_done.len() != state.source_output_item_ids.len()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state.source_terminal_seen = true;
        }
        ResponsesStreamEvent::ResponseFailed { response } => {
            if !state.source_created_seen
                || response.id.is_empty()
                || response.model.is_empty()
                || state.source_response_id.as_deref() != Some(response.id.as_str())
                || state.source_response_model.as_deref() != Some(response.model.as_str())
                || response.status != ResponseStatus::Failed
                || response.error.is_none()
            {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            state.source_terminal_seen = true;
        }
        ResponsesStreamEvent::MessageStart { id, role } => {
            if id.as_deref().is_some_and(str::is_empty) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if id.is_none() {
                record_source_synthesis(
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::SyntheticCorrelationId,
                );
            }
            if !matches!(role, UnifiedRole::Assistant) {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Role,
                ));
            }
        }
        ResponsesStreamEvent::MessageDelta { .. } => {}
        ResponsesStreamEvent::ToolCallStart { id, name, .. } => {
            if id.is_empty() || name.is_empty() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::ToolCall,
                ));
            }
        }
        ResponsesStreamEvent::MessageStop
        | ResponsesStreamEvent::ContentBlockStart { .. }
        | ResponsesStreamEvent::ContentBlockStop { .. }
        | ResponsesStreamEvent::ToolCallStop { .. }
        | ResponsesStreamEvent::ReasoningStart { .. }
        | ResponsesStreamEvent::ReasoningStop { .. } => {
            record_source_no_output(TransformSemanticUnit::Lifecycle)
        }
        ResponsesStreamEvent::ContentBlockDelta { .. }
        | ResponsesStreamEvent::ToolCallArgumentsDelta { .. }
        | ResponsesStreamEvent::ReasoningDelta { .. }
        | ResponsesStreamEvent::Usage { .. }
        | ResponsesStreamEvent::Blob { .. } => {}
        ResponsesStreamEvent::Error { error } => {
            if error.is_null() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::StreamError,
                ));
            }
            state.source_terminal_seen = true;
        }
        ResponsesStreamEvent::Unknown(_) => {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::ResponsesUnknownItem,
            ));
        }
    }
    Ok(())
}
