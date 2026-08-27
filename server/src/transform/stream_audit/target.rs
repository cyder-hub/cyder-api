use super::*;

fn item_has_semantic_content(item: &UnifiedItem) -> bool {
    match item {
        UnifiedItem::Message(message) => {
            message.content.iter().any(|part| !part.is_empty()) || !message.annotations.is_empty()
        }
        UnifiedItem::FunctionCall(call) => {
            !call.id.is_empty() || !call.name.is_empty() || !call.arguments.is_null()
        }
        UnifiedItem::FunctionCallOutput(_) => true,
        UnifiedItem::Reasoning(reasoning) => {
            reasoning.content.iter().any(|part| !part.is_empty())
                || !reasoning.annotations.is_empty()
        }
        UnifiedItem::FileReference(_) => true,
    }
}

fn audit_target_finish_reason(target: DownstreamProtocol, reason: &str) {
    let supported = match target {
        DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
            matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
        }
        DownstreamProtocol::Gemini => {
            matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
        }
        DownstreamProtocol::Anthropic => {
            matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
        }
    };
    if !supported {
        record_rejection(
            TransformSemanticUnit::Lifecycle,
            TransformReasonCode::UnknownSemanticUnit,
        );
    }
}

pub(in crate::transform) fn audit_target_stream_events(
    target: DownstreamProtocol,
    events: &[UnifiedStreamEvent],
    context: &mut StreamTransformContext<'_>,
) {
    let target_protocol = TransformProtocol::Downstream(target);
    for (event_position, event) in events.iter().enumerate() {
        let UnifiedStreamEvent::ToolCallArgumentsDelta {
            index, arguments, ..
        } = event
        else {
            continue;
        };
        let existing_len = match target {
            DownstreamProtocol::Anthropic => context
                .anthropic_active_blocks()
                .get(index)
                .map_or(0, |state| state.text.len()),
            DownstreamProtocol::Responses => context
                .responses()
                .active_tool_calls
                .get(index)
                .map_or(0, |call| call.arguments.len()),
            DownstreamProtocol::Gemini => context
                .gemini_target_tool_calls()
                .get(index)
                .map_or(0, |state| state.arguments.len()),
            DownstreamProtocol::Openai => 0,
        };
        let prior_batch_len = events[..event_position]
            .iter()
            .filter_map(|prior| match prior {
                UnifiedStreamEvent::ToolCallArgumentsDelta {
                    index: prior_index,
                    arguments,
                    ..
                } if prior_index == index => Some(arguments.len()),
                _ => None,
            })
            .sum::<usize>();
        if target != DownstreamProtocol::Openai
            && existing_len
                .saturating_add(prior_batch_len)
                .saturating_add(arguments.len())
                > MAX_STREAM_TOOL_ARGUMENT_BYTES
        {
            record_rejection(
                TransformSemanticUnit::ToolCallDelta,
                TransformReasonCode::InvalidProtocolShape,
            );
        }
    }
    if target == DownstreamProtocol::Gemini {
        let mut tool_calls = context.gemini_target_tool_calls().clone();
        for event in events {
            match event {
                UnifiedStreamEvent::ToolCallStart { index, id, name } => {
                    let state = tool_calls.entry(*index).or_default();
                    if state.id.as_ref().is_some_and(|known| known != id)
                        || state.name.as_ref().is_some_and(|known| known != name)
                    {
                        record_rejection(
                            TransformSemanticUnit::Lifecycle,
                            TransformReasonCode::InvalidProtocolShape,
                        );
                    }
                    state.id = Some(id.clone());
                    state.name = Some(name.clone());
                }
                UnifiedStreamEvent::ToolCallArgumentsDelta {
                    index,
                    id,
                    name,
                    arguments,
                    ..
                } => {
                    let state = tool_calls.entry(*index).or_default();
                    if let Some(id) = id {
                        if state.id.as_ref().is_some_and(|known| known != id) {
                            record_rejection(
                                TransformSemanticUnit::Lifecycle,
                                TransformReasonCode::InvalidProtocolShape,
                            );
                        }
                        state.id = Some(id.clone());
                    }
                    if let Some(name) = name {
                        if state.name.as_ref().is_some_and(|known| known != name) {
                            record_rejection(
                                TransformSemanticUnit::Lifecycle,
                                TransformReasonCode::InvalidProtocolShape,
                            );
                        }
                        state.name = Some(name.clone());
                    }
                    if !try_append_tool_arguments(&mut state.arguments, arguments) {
                        record_rejection(
                            TransformSemanticUnit::ToolCallDelta,
                            TransformReasonCode::InvalidProtocolShape,
                        );
                    }
                }
                UnifiedStreamEvent::ToolCallStop { index, .. } => {
                    let Some(state) = tool_calls.remove(index) else {
                        record_rejection(
                            TransformSemanticUnit::Lifecycle,
                            TransformReasonCode::InvalidProtocolShape,
                        );
                        continue;
                    };
                    if state.name.as_deref().is_none_or(str::is_empty) {
                        record_rejection(
                            TransformSemanticUnit::ToolCallDelta,
                            TransformReasonCode::InvalidProtocolShape,
                        );
                    }
                    if state.arguments.trim().is_empty() {
                        record_synthesis(
                            TransformSemanticUnit::ToolCallDelta,
                            TransformReasonCode::SyntheticEnvelope,
                        );
                    } else if !validate_json_object_text(&state.arguments) {
                        record_rejection(
                            TransformSemanticUnit::ToolCallDelta,
                            TransformReasonCode::InvalidProtocolShape,
                        );
                    }
                }
                _ => {}
            }
        }
    }
    let mut tool_starts = HashSet::new();
    for event in events {
        if let UnifiedStreamEvent::ToolCallStart { index, .. } = event {
            tool_starts.insert(*index);
        }
    }

    for event in events {
        match event {
            UnifiedStreamEvent::MessageStart { id, model, role } => {
                if *role != UnifiedRole::Assistant {
                    record_rejection(
                        TransformSemanticUnit::Role,
                        TransformReasonCode::UnknownSemanticUnit,
                    );
                }
                if id.as_deref().is_none_or(str::is_empty) {
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                }
                if model.as_deref().is_none_or(str::is_empty)
                    && context
                        .stream_model_clone()
                        .as_deref()
                        .is_none_or(str::is_empty)
                {
                    record_synthesis(
                        TransformSemanticUnit::Model,
                        TransformReasonCode::SyntheticEnvelope,
                    );
                }
            }
            UnifiedStreamEvent::ItemAdded { item, .. } => {
                if target != DownstreamProtocol::Responses && item_has_semantic_content(item) {
                    let redundant_tool_start = matches!(
                        item,
                        UnifiedItem::FunctionCall(call)
                            if events.iter().any(|event| matches!(event, UnifiedStreamEvent::ToolCallStart { id, name, .. } if id == &call.id && name == &call.name))
                    );
                    if !redundant_tool_start {
                        record_rejection(
                            TransformSemanticUnit::Lifecycle,
                            TransformReasonCode::UnsupportedContent,
                        );
                    } else {
                        record_no_output(TransformSemanticUnit::Lifecycle);
                    }
                }
                if matches!(item, UnifiedItem::FileReference(_)) {
                    record_rejection(
                        TransformSemanticUnit::FileData,
                        TransformReasonCode::UnsupportedContent,
                    );
                }
            }
            UnifiedStreamEvent::ItemDone { item, .. } => {
                if matches!(item, UnifiedItem::FileReference(_)) {
                    record_rejection(
                        TransformSemanticUnit::FileData,
                        TransformReasonCode::UnsupportedContent,
                    );
                } else if target != DownstreamProtocol::Responses {
                    record_no_output(TransformSemanticUnit::Lifecycle);
                }
            }
            UnifiedStreamEvent::ContentPartAdded { part, .. } => {
                if target != DownstreamProtocol::Responses
                    && part.as_ref().is_some_and(|part| !part.is_empty())
                {
                    record_rejection(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::UnsupportedContent,
                    );
                } else if part.is_none() {
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticEnvelope,
                    );
                }
            }
            UnifiedStreamEvent::ContentPartDone { .. }
            | UnifiedStreamEvent::ContentBlockStart { .. }
            | UnifiedStreamEvent::ContentBlockStop { .. }
            | UnifiedStreamEvent::ToolCallStop { .. }
            | UnifiedStreamEvent::MessageStop => {
                if matches!(
                    target,
                    DownstreamProtocol::Openai | DownstreamProtocol::Gemini
                ) {
                    record_no_output(TransformSemanticUnit::Lifecycle);
                }
            }
            UnifiedStreamEvent::ContentBlockDelta {
                item_index,
                item_id,
                ..
            } => {
                if target == DownstreamProtocol::Responses
                    && item_index.is_none()
                    && item_id.is_none()
                    && context.responses().current_item_id.is_none()
                {
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticIndex,
                    );
                }
            }
            UnifiedStreamEvent::RefusalDelta {
                item_index,
                item_id,
                ..
            } => {
                apply_transform_policy(
                    TransformProtocol::Unified,
                    target_protocol,
                    TransformValueKind::Refusal,
                    "Auditing target stream refusal capability.",
                );
                if target == DownstreamProtocol::Responses
                    && item_index.is_none()
                    && item_id.is_none()
                    && context.responses().current_item_id.is_none()
                {
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticIndex,
                    );
                }
            }
            UnifiedStreamEvent::Usage { .. } => {}
            UnifiedStreamEvent::MessageDelta { finish_reason } => {
                if let Some(reason) = finish_reason {
                    audit_target_finish_reason(target, reason);
                }
            }
            UnifiedStreamEvent::ToolCallStart { id, name, .. } => {
                if id.is_empty() || name.is_empty() {
                    record_rejection(
                        TransformSemanticUnit::ToolCallDelta,
                        TransformReasonCode::InvalidProtocolShape,
                    );
                }
                apply_transform_policy(
                    TransformProtocol::Unified,
                    target_protocol,
                    TransformValueKind::ToolCallDelta,
                    "Auditing target stream tool-call capability.",
                );
            }
            UnifiedStreamEvent::ToolCallArgumentsDelta {
                index, id, name, ..
            } => {
                apply_transform_policy(
                    TransformProtocol::Unified,
                    target_protocol,
                    TransformValueKind::ToolCallDelta,
                    "Auditing target stream tool-argument capability.",
                );
                if target == DownstreamProtocol::Anthropic
                    && !context.anthropic_active_blocks().contains_key(index)
                    && !tool_starts.contains(index)
                    && (id.as_deref().is_none_or(str::is_empty)
                        || name.as_deref().is_none_or(str::is_empty))
                {
                    record_rejection(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::InvalidProtocolShape,
                    );
                }
                if target == DownstreamProtocol::Responses
                    && !context.responses().active_tool_calls.contains_key(index)
                {
                    if id.as_deref().is_some_and(|id| !id.is_empty())
                        && name.as_deref().is_some_and(|name| !name.is_empty())
                    {
                        record_synthesis(
                            TransformSemanticUnit::Lifecycle,
                            TransformReasonCode::SyntheticEnvelope,
                        );
                    } else {
                        record_rejection(
                            TransformSemanticUnit::Lifecycle,
                            TransformReasonCode::InvalidProtocolShape,
                        );
                    }
                }
            }
            UnifiedStreamEvent::ReasoningDelta {
                index,
                item_index,
                item_id,
                ..
            } => {
                apply_transform_policy(
                    TransformProtocol::Unified,
                    target_protocol,
                    TransformValueKind::ReasoningDelta,
                    "Auditing target stream reasoning capability.",
                );
                let output_index = item_index.unwrap_or(*index);
                if target == DownstreamProtocol::Responses
                    && item_id.is_none()
                    && !context
                        .responses()
                        .reasoning_item_ids
                        .contains_key(&output_index)
                    && !events.iter().any(|event| matches!(event, UnifiedStreamEvent::ReasoningStart { index } if *index == output_index))
                {
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticCorrelationId,
                    );
                }
            }
            UnifiedStreamEvent::ReasoningStart { .. }
            | UnifiedStreamEvent::ReasoningStop { .. } => {
                apply_transform_policy(
                    TransformProtocol::Unified,
                    target_protocol,
                    TransformValueKind::ReasoningDelta,
                    "Auditing target stream reasoning capability.",
                );
            }
            UnifiedStreamEvent::ReasoningSummaryPartAdded {
                item_index,
                item_id,
                ..
            }
            | UnifiedStreamEvent::ReasoningSummaryPartDone {
                item_index,
                item_id,
                ..
            } => {
                apply_transform_policy(
                    TransformProtocol::Unified,
                    target_protocol,
                    TransformValueKind::ReasoningDelta,
                    "Auditing target stream reasoning summary capability.",
                );
                if target == DownstreamProtocol::Responses
                    && item_index.is_none()
                    && item_id.is_none()
                {
                    record_rejection(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::InvalidProtocolShape,
                    );
                }
            }
            UnifiedStreamEvent::BlobDelta { data, .. } => {
                let native_anthropic_signature = target == DownstreamProtocol::Anthropic
                    && data.get("provider").and_then(Value::as_str) == Some("anthropic")
                    && data.get("type").and_then(Value::as_str) == Some("signature_delta")
                    && data.get("signature").is_some_and(Value::is_string);
                let native_gemini_inline = target == DownstreamProtocol::Gemini
                    && data.get("type").and_then(Value::as_str) == Some("inline_data")
                    && data.get("data").is_some_and(Value::is_string);
                if !native_anthropic_signature && !native_gemini_inline {
                    apply_transform_policy(
                        TransformProtocol::Unified,
                        target_protocol,
                        TransformValueKind::BlobDelta,
                        "Auditing target stream blob capability.",
                    );
                }
                if target == DownstreamProtocol::Responses
                    && matches!(event, UnifiedStreamEvent::BlobDelta { index: None, .. })
                {
                    record_synthesis(
                        TransformSemanticUnit::Lifecycle,
                        TransformReasonCode::SyntheticIndex,
                    );
                }
            }
            UnifiedStreamEvent::Error { .. } => {
                record_rejection(
                    TransformSemanticUnit::StreamError,
                    TransformReasonCode::UnsupportedStructuredError,
                );
            }
        }
    }
}

pub(in crate::transform) fn audit_target_legacy_chunk(
    target: DownstreamProtocol,
    chunk: &UnifiedChunkResponse,
) {
    if target == DownstreamProtocol::Anthropic && chunk.choices.len() > 1 {
        record_rejection(
            TransformSemanticUnit::Lifecycle,
            TransformReasonCode::UnsupportedContent,
        );
    }
    if chunk.model.as_deref().is_none_or(str::is_empty) {
        record_synthesis(
            TransformSemanticUnit::Model,
            TransformReasonCode::SyntheticEnvelope,
        );
    }
    for choice in &chunk.choices {
        if choice
            .delta
            .role
            .as_ref()
            .is_some_and(|role| *role != UnifiedRole::Assistant)
        {
            record_rejection(
                TransformSemanticUnit::Role,
                TransformReasonCode::UnknownSemanticUnit,
            );
        }
        if let Some(reason) = &choice.finish_reason {
            audit_target_finish_reason(target, reason);
        }
        for part in &choice.delta.content {
            match part {
                UnifiedContentPartDelta::TextDelta { .. } => {}
                UnifiedContentPartDelta::ReasoningDelta { .. } => {
                    apply_transform_policy(
                        TransformProtocol::Unified,
                        TransformProtocol::Downstream(target),
                        TransformValueKind::ReasoningDelta,
                        "Auditing target legacy reasoning delta capability.",
                    );
                }
                UnifiedContentPartDelta::ImageDelta { .. } => {
                    if target == DownstreamProtocol::Responses {
                        record_fact(
                            TransformSemanticUnit::ImageDelta,
                            TransformOutcomeKind::Lossless,
                            TransformAction::Send,
                            TransformReasonCode::LosslessConversion,
                        );
                    } else {
                        apply_transform_policy(
                            TransformProtocol::Unified,
                            TransformProtocol::Downstream(target),
                            TransformValueKind::ImageDelta,
                            "Auditing target legacy image delta capability.",
                        );
                    }
                }
                UnifiedContentPartDelta::ToolCallDelta(tool_call) => {
                    apply_transform_policy(
                        TransformProtocol::Unified,
                        TransformProtocol::Downstream(target),
                        TransformValueKind::ToolCallDelta,
                        "Auditing target legacy tool-call delta capability.",
                    );
                    if target == DownstreamProtocol::Gemini {
                        match (&tool_call.name, &tool_call.arguments) {
                            (Some(name), Some(arguments))
                                if !name.is_empty() && validate_json_object_text(arguments) => {}
                            _ => record_rejection(
                                TransformSemanticUnit::ToolCallDelta,
                                TransformReasonCode::InvalidProtocolShape,
                            ),
                        }
                    }
                }
            }
        }
    }
    if target != DownstreamProtocol::Gemini
        && let Some(metadata) = chunk.provider_session_metadata.as_ref()
    {
        if let Some(gemini) = metadata.gemini.as_ref() {
            if gemini.candidates.iter().any(|candidate| {
                candidate.thought_signature_present
                    || candidate
                        .tool_associations
                        .iter()
                        .any(|association| association.thought_signature.is_some())
            }) {
                record_fact(
                    TransformSemanticUnit::Metadata,
                    TransformOutcomeKind::ControlledLossMinor,
                    TransformAction::Drop,
                    TransformReasonCode::ThoughtSignatureNotPortable,
                );
            }
            if gemini.prompt_feedback.is_some()
                || gemini.candidates.iter().any(|candidate| {
                    !candidate.safety_ratings.is_empty() || candidate.token_count.is_some()
                })
            {
                record_fact(
                    TransformSemanticUnit::Metadata,
                    TransformOutcomeKind::ControlledLossMinor,
                    TransformAction::Drop,
                    TransformReasonCode::UnsupportedContent,
                );
            }
            if gemini
                .candidates
                .iter()
                .any(|candidate| candidate.citation_metadata.is_some())
            {
                record_rejection(
                    TransformSemanticUnit::Metadata,
                    TransformReasonCode::UnsupportedContent,
                );
            }
        }
        if metadata.responses.is_some() || metadata.anthropic.is_some() {
            record_rejection(
                TransformSemanticUnit::Metadata,
                TransformReasonCode::UnsupportedContent,
            );
        }
    }
}
