use super::*;

pub(super) fn validate_gemini_part(
    part: &Value,
    has_response_id: bool,
) -> Result<(), SourceStreamSemanticError> {
    require_object(part, TransformSemanticUnit::StreamFrame)?;
    let known = [
        "text",
        "functionCall",
        "inlineData",
        "executableCode",
        "functionResponse",
        "fileData",
    ];
    let present = known
        .iter()
        .filter(|field| part.get(**field).is_some())
        .copied()
        .collect::<Vec<_>>();
    if present.len() != 1 {
        return Err(if present.is_empty() {
            SourceStreamSemanticError::unknown(TransformSemanticUnit::StreamFrame)
        } else {
            SourceStreamSemanticError::invalid(TransformSemanticUnit::StreamFrame)
        });
    }
    if part
        .get("thought")
        .is_some_and(|thought| !thought.is_null() && !thought.is_boolean())
    {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::ReasoningContent,
        ));
    }
    if part.get("thoughtSignature").is_some_and(|signature| {
        !signature.is_null()
            && !signature
                .as_str()
                .is_some_and(|signature| !signature.is_empty())
    }) {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Metadata,
        ));
    }
    match present[0] {
        "text" => {
            if !part.get("text").is_some_and(Value::is_string) {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Text,
                ));
            }
        }
        "functionCall" => {
            let call = &part["functionCall"];
            require_non_empty_string(call, "name", TransformSemanticUnit::ToolCall)?;
            match call.get("id").filter(|value| !value.is_null()) {
                Some(id) if !id.as_str().is_some_and(|id| !id.trim().is_empty()) => {
                    return Err(SourceStreamSemanticError::invalid(
                        TransformSemanticUnit::ToolCall,
                    ));
                }
                None if !has_response_id => {
                    return Err(SourceStreamSemanticError {
                        semantic_unit: TransformSemanticUnit::ToolCall,
                        reason_code: TransformReasonCode::ToolCorrelationSeedRequired,
                    });
                }
                None => record_source_synthesis(
                    TransformSemanticUnit::ToolCall,
                    TransformReasonCode::SyntheticCorrelationId,
                ),
                Some(_) => {}
            }
            require_object(
                call.get("args").ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::ToolCallDelta)
                })?,
                TransformSemanticUnit::ToolCallDelta,
            )?;
        }
        "inlineData" => {
            let data = &part["inlineData"];
            require_non_empty_string(data, "mimeType", TransformSemanticUnit::ImageDelta)?;
            require_non_empty_string(data, "data", TransformSemanticUnit::ImageDelta)?;
        }
        "executableCode" => {
            let code = &part["executableCode"];
            require_non_empty_string(code, "language", TransformSemanticUnit::ToolCall)?;
            require_non_empty_string(code, "code", TransformSemanticUnit::ToolCall)?;
            record_source_synthesis(
                TransformSemanticUnit::ToolCall,
                TransformReasonCode::SyntheticCorrelationId,
            );
        }
        "functionResponse" | "fileData" => {
            return Err(SourceStreamSemanticError::unknown(
                TransformSemanticUnit::StreamFrame,
            ));
        }
        _ => unreachable!("Gemini part discriminator was checked above"),
    }
    Ok(())
}

const MAX_GEMINI_STREAM_CANDIDATES: usize = 32;

pub(super) fn validate_gemini_stream_frame(
    value: &Value,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    require_object(value, TransformSemanticUnit::StreamFrame)?;
    let response_id = match value.get("responseId").filter(|value| !value.is_null()) {
        Some(response_id)
            if !response_id
                .as_str()
                .is_some_and(|response_id| !response_id.trim().is_empty()) =>
        {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Metadata,
            ));
        }
        Some(response_id) => response_id.as_str(),
        None => None,
    };
    if let (Some(expected), Some(actual)) =
        (context.gemini().source_response_id.as_deref(), response_id)
        && expected != actual
    {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }

    if let Some(error) = value.get("error") {
        require_object(error, TransformSemanticUnit::StreamError)?;
        let state = context.gemini();
        let success_terminal_complete = state.source_prompt_block_seen
            || (!state.source_candidate_indices.is_empty()
                && state.source_candidate_indices == state.source_terminal_candidate_indices);
        if state.source_terminal_failed || success_terminal_complete {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        if value.get("candidates").is_some()
            || value.get("promptFeedback").is_some()
            || value.get("usageMetadata").is_some()
        {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::StreamError,
            ));
        }
        let state = context.gemini_mut();
        if state.source_response_id.is_none() {
            state.source_response_id = response_id.map(str::to_string);
        }
        state.source_terminal_failed = true;
        return Ok(());
    }

    let candidates: &[Value] = match value.get("candidates") {
        Some(candidates) => candidates.as_array().map(Vec::as_slice).ok_or_else(|| {
            SourceStreamSemanticError::invalid(TransformSemanticUnit::StreamFrame)
        })?,
        None if value.get("usageMetadata").is_some() || value.get("promptFeedback").is_some() => {
            &[]
        }
        None => {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::StreamFrame,
            ));
        }
    };
    if candidates.len() > MAX_GEMINI_STREAM_CANDIDATES {
        return Err(SourceStreamSemanticError {
            semantic_unit: TransformSemanticUnit::Lifecycle,
            reason_code: TransformReasonCode::UnsupportedContent,
        });
    }
    let mut frame_indices = HashSet::new();
    let mut candidate_frames = Vec::with_capacity(candidates.len());
    for (position, candidate) in candidates.iter().enumerate() {
        require_object(candidate, TransformSemanticUnit::StreamFrame)?;
        let index = match candidate.get("index") {
            Some(value) => value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?,
            None => {
                record_source_synthesis(
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::SyntheticIndex,
                );
                u32::try_from(position).map_err(|_| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?
            }
        };
        if !frame_indices.insert(index) {
            return Err(SourceStreamSemanticError::invalid(
                TransformSemanticUnit::Lifecycle,
            ));
        }
        candidate_frames.push((index, candidate));
    }
    let new_candidate_count = frame_indices
        .iter()
        .filter(|index| !context.gemini().source_candidate_indices.contains(index))
        .count();
    if context
        .gemini()
        .source_candidate_indices
        .len()
        .saturating_add(new_candidate_count)
        > MAX_GEMINI_STREAM_CANDIDATES
    {
        return Err(SourceStreamSemanticError {
            semantic_unit: TransformSemanticUnit::Lifecycle,
            reason_code: TransformReasonCode::UnsupportedContent,
        });
    }
    if !context.is_same_wire()
        && (candidate_frames.len() > 1
            || candidate_frames
                .first()
                .is_some_and(|(index, _)| *index != 0))
    {
        return Err(SourceStreamSemanticError {
            semantic_unit: TransformSemanticUnit::Lifecycle,
            reason_code: TransformReasonCode::UnsupportedContent,
        });
    }

    if !candidate_frames.is_empty()
        && (context.gemini().source_prompt_block_seen || context.gemini().source_terminal_failed)
    {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::Lifecycle,
        ));
    }

    let has_response_id = response_id.is_some() || context.gemini().source_response_id.is_some();
    let mut terminal_indices = HashSet::new();
    let mut application_failed = false;
    for (index, candidate) in &candidate_frames {
        let candidate_already_terminal = context
            .gemini()
            .source_terminal_candidate_indices
            .contains(index);
        if let Some(content) = candidate.get("content").filter(|value| !value.is_null()) {
            if candidate_already_terminal {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            if content.get("role").and_then(Value::as_str) != Some("model") {
                return Err(SourceStreamSemanticError::unknown(
                    TransformSemanticUnit::Role,
                ));
            }
            let parts = require_array_field(content, "parts", TransformSemanticUnit::StreamFrame)?;
            if parts.is_empty() {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::StreamFrame,
                ));
            }
            for part in parts {
                validate_gemini_part(part, has_response_id)?;
            }
        }
        if let Some(reason) = candidate.get("finishReason") {
            if candidate_already_terminal {
                return Err(SourceStreamSemanticError::invalid(
                    TransformSemanticUnit::Lifecycle,
                ));
            }
            let reason = reason
                .as_str()
                .filter(|reason| !reason.is_empty())
                .ok_or_else(|| {
                    SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle)
                })?;
            let classification = gemini_wire::classify_gemini_finish_reason(Some(reason));
            if classification.kind == gemini_wire::GeminiTerminalKind::ObservationDegraded {
                return Err(SourceStreamSemanticError {
                    semantic_unit: TransformSemanticUnit::Lifecycle,
                    reason_code: classification
                        .reason_code
                        .unwrap_or(TransformReasonCode::IllegalUpstreamTerminal),
                });
            }
            terminal_indices.insert(*index);
            application_failed |=
                classification.kind == gemini_wire::GeminiTerminalKind::ApplicationFailure;
        }
    }

    let block_reason = value
        .get("promptFeedback")
        .and_then(|feedback| feedback.get("blockReason"))
        .filter(|reason| !reason.is_null())
        .map(|reason| {
            reason
                .as_str()
                .filter(|reason| !reason.is_empty())
                .ok_or_else(|| SourceStreamSemanticError::invalid(TransformSemanticUnit::Lifecycle))
        })
        .transpose()?;
    let prompt_blocked = if block_reason.is_some() {
        if !candidate_frames.is_empty()
            || !context.gemini().source_candidate_indices.is_empty()
            || context.gemini().source_prompt_block_seen
            || context.gemini().source_terminal_failed
        {
            return Err(SourceStreamSemanticError {
                semantic_unit: TransformSemanticUnit::Lifecycle,
                reason_code: TransformReasonCode::UnsupportedContent,
            });
        }
        let classification = gemini_wire::classify_gemini_terminal(value);
        if classification.kind == gemini_wire::GeminiTerminalKind::ObservationDegraded {
            return Err(SourceStreamSemanticError {
                semantic_unit: TransformSemanticUnit::Lifecycle,
                reason_code: classification
                    .reason_code
                    .unwrap_or(TransformReasonCode::IllegalUpstreamTerminal),
            });
        }
        true
    } else {
        false
    };

    if candidates.is_empty()
        && value.get("usageMetadata").is_none()
        && value.get("promptFeedback").is_none()
    {
        return Err(SourceStreamSemanticError::invalid(
            TransformSemanticUnit::StreamFrame,
        ));
    }

    // Commit the independently validated Gemini lifecycle core before observing usage.
    // Same-wire streams may preserve a valid terminal frame even when usage observation
    // degrades; cross-wire failures remain transactional at the transformer boundary.
    let state = context.gemini_mut();
    if state.source_response_id.is_none() {
        state.source_response_id = response_id.map(str::to_string);
    }
    state
        .source_candidate_indices
        .extend(candidate_frames.iter().map(|(index, _)| *index));
    state
        .source_terminal_candidate_indices
        .extend(terminal_indices);
    state.source_prompt_block_seen |= prompt_blocked;
    state.source_terminal_failed |= application_failed;

    record_source_synthesis(
        TransformSemanticUnit::Lifecycle,
        TransformReasonCode::SyntheticCorrelationId,
    );
    record_source_synthesis(
        TransformSemanticUnit::Model,
        TransformReasonCode::SyntheticEnvelope,
    );
    Ok(())
}
