use chrono::Utc;
use serde_json::{Value, json};

use crate::schema::enum_def::DownstreamProtocol;
use crate::service::transform::stream::StreamTransformContext;
use crate::service::transform::stream::session::try_append_tool_arguments;
use crate::service::transform::unified::*;
use crate::service::transform::{
    TransformAction, TransformDiagnosticFact, TransformOutcomeKind, TransformPhase,
    TransformProtocol, TransformReasonCode, TransformSemanticUnit, TransformValueKind,
    apply_transform_policy,
};
use crate::utils::sse::SseEvent;

use super::metadata::*;
use super::payload::*;
use super::usage::{gemini_usage_to_unified, unified_usage_to_gemini};

fn record_gemini_usage_omission(context: &mut StreamTransformContext<'_>) {
    let fact = TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::StreamEncode,
        semantic_unit: TransformSemanticUnit::Usage,
        outcome: TransformOutcomeKind::ObservationDegraded,
        action: TransformAction::Drop,
        reason_code: TransformReasonCode::UpstreamUsageMissing,
        safe_summary: None,
    };
    context.record_diagnostic(fact.clone());
    crate::service::transform::diagnostics::record_captured_transform_fact(fact);
}

impl From<UnifiedChunkResponse> for GeminiChunkResponse {
    fn from(unified_chunk: UnifiedChunkResponse) -> Self {
        let synthetic_metadata = unified_chunk.synthetic_metadata.clone();
        let gemini_metadata = unified_chunk
            .provider_session_metadata
            .clone()
            .and_then(|metadata| metadata.gemini);
        let response_id = gemini_metadata.as_ref().map(|_| unified_chunk.id.clone());
        let candidates = unified_chunk
            .choices
            .into_iter()
            .filter_map(|choice| {
                let candidate_metadata = gemini_metadata
                    .as_ref()
                    .and_then(|metadata| {
                        metadata
                            .candidates
                            .iter()
                            .find(|candidate| candidate.index == choice.index)
                    })
                    .cloned();
                let mut parts = Vec::new();
                let mut role = "model".to_string(); // Default role for Gemini assistant messages

                if let Some(r) = choice.delta.role {
                    role = match r {
                        UnifiedRole::Assistant => "model".to_string(),
                        UnifiedRole::User => "user".to_string(),
                        // System and Tool roles don't map directly to Gemini chunk roles,
                        // so we'll default to model.
                        _ => "model".to_string(),
                    };
                }

                for part in choice.delta.content {
                    match part {
                        UnifiedContentPartDelta::TextDelta { text, .. } => {
                            parts.push(GeminiPart::Text { text });
                        }
                        UnifiedContentPartDelta::ReasoningDelta { text, .. } => {
                            parts.push(GeminiPart::Thought {
                                text,
                                thought: true,
                                thought_signature: None,
                            });
                        }
                        UnifiedContentPartDelta::ImageDelta { .. } => {
                            apply_transform_policy(
                                TransformProtocol::Unified,
                                TransformProtocol::Downstream(DownstreamProtocol::Gemini),
                                TransformValueKind::ImageDelta,
                                "Dropping unsupported image delta from Gemini stream conversion.",
                            );
                        }
                        UnifiedContentPartDelta::ToolCallDelta(tc) => {
                            // Gemini doesn't stream partial tool calls in the same way,
                            // but we can try to construct a FunctionCall if we have enough info.
                            // For now, we might need to accumulate or simplify.
                            // Assuming we get a complete call or handle it simplified:
                            if let (Some(name), Some(args_str)) = (tc.name, tc.arguments) {
                                if let Ok(args) = serde_json::from_str(&args_str) {
                                    parts.push(GeminiPart::FunctionCall {
                                        function_call: GeminiFunctionCall {
                                            id: tc.id,
                                            name,
                                            args,
                                        },
                                        thought_signature: None,
                                    });
                                }
                            }
                        }
                    }
                }

                let content = if !parts.is_empty() {
                    Some(GeminiResponseContent { role, parts })
                } else {
                    None
                };

                let finish_reason = choice.finish_reason.as_ref().map(|fr| {
                    // Note: Gemini doesn't have a direct "tool_calls" finish reason,
                    // so we map it to "STOP" which is semantically closest
                    crate::service::transform::unified::map_openai_finish_reason_to_gemini(fr)
                });

                if content.is_some() || finish_reason.is_some() {
                    Some(GeminiCandidate {
                        index: Some(choice.index),
                        content,
                        finish_reason,
                        safety_ratings: candidate_metadata.as_ref().and_then(|metadata| {
                            unified_safety_ratings_to_gemini(metadata.safety_ratings.clone())
                        }),
                        token_count: candidate_metadata
                            .as_ref()
                            .and_then(|metadata| metadata.token_count),
                        citation_metadata: candidate_metadata.and_then(|metadata| {
                            unified_citation_metadata_to_gemini(metadata.citation_metadata)
                        }),
                    })
                } else {
                    None
                }
            })
            .collect();

        let usage_metadata = unified_chunk
            .usage
            .as_ref()
            .and_then(unified_usage_to_gemini);

        GeminiChunkResponse {
            response_id,
            candidates,
            prompt_feedback: gemini_metadata
                .and_then(|metadata| unified_prompt_feedback_to_gemini(metadata.prompt_feedback)),
            usage_metadata,
            synthetic_metadata,
        }
    }
}

pub(crate) fn try_transform_unified_stream_events_to_gemini_events(
    stream_events: Vec<UnifiedStreamEvent>,
    context: &mut StreamTransformContext<'_>,
) -> Result<Option<Vec<SseEvent>>, serde_json::Error> {
    let mut transformed = Vec::new();

    for event in stream_events {
        let maybe_event = match event {
            UnifiedStreamEvent::ContentBlockDelta { text, .. }
            | UnifiedStreamEvent::RefusalDelta { text, .. } => Some(GeminiChunkResponse {
                response_id: context.native_gemini_response_id_clone(),
                candidates: vec![GeminiCandidate {
                    index: Some(0),
                    content: Some(GeminiResponseContent {
                        role: "model".to_string(),
                        parts: vec![GeminiPart::Text { text }],
                    }),
                    finish_reason: None,
                    safety_ratings: None,
                    token_count: None,
                    citation_metadata: None,
                }],
                prompt_feedback: None,
                usage_metadata: None,
                synthetic_metadata: None,
            }),
            UnifiedStreamEvent::ToolCallStart { index, id, name } => {
                let state = context
                    .gemini_target_tool_calls_mut()
                    .entry(index)
                    .or_default();
                state.id = Some(id);
                state.name = Some(name);
                None
            }
            UnifiedStreamEvent::ToolCallArgumentsDelta {
                index,
                id,
                name,
                arguments,
                ..
            } => {
                let state = context
                    .gemini_target_tool_calls_mut()
                    .entry(index)
                    .or_default();
                if state.id.is_none() {
                    state.id = id;
                }
                if state.name.is_none() {
                    state.name = name;
                }
                try_append_tool_arguments(&mut state.arguments, &arguments);
                None
            }
            UnifiedStreamEvent::ToolCallStop { index, .. } => context
                .gemini_target_tool_calls_mut()
                .remove(&index)
                .and_then(|state| {
                    let name = state.name?;
                    let args = if state.arguments.trim().is_empty() {
                        Value::Object(Default::default())
                    } else {
                        match serde_json::from_str::<Value>(&state.arguments) {
                            Ok(args) => args,
                            Err(_) => return None,
                        }
                    };
                    args.is_object().then_some(GeminiChunkResponse {
                        candidates: vec![GeminiCandidate {
                            index: Some(0),
                            content: Some(GeminiResponseContent {
                                role: "model".to_string(),
                                parts: vec![GeminiPart::FunctionCall {
                                    function_call: GeminiFunctionCall {
                                        id: state.id,
                                        name,
                                        args,
                                    },
                                    thought_signature: None,
                                }],
                            }),
                            finish_reason: None,
                            safety_ratings: None,
                            token_count: None,
                            citation_metadata: None,
                        }],
                        prompt_feedback: None,
                        usage_metadata: None,
                        synthetic_metadata: None,
                        response_id: context.native_gemini_response_id_clone(),
                    })
                }),
            UnifiedStreamEvent::MessageDelta { finish_reason } => finish_reason.map(|reason| {
                let finish_reason = map_openai_finish_reason_to_gemini(&reason);
                GeminiChunkResponse {
                    response_id: context.native_gemini_response_id_clone(),
                    candidates: vec![GeminiCandidate {
                        index: Some(0),
                        content: None,
                        finish_reason: Some(finish_reason),
                        safety_ratings: None,
                        token_count: None,
                        citation_metadata: None,
                    }],
                    prompt_feedback: None,
                    usage_metadata: None,
                    synthetic_metadata: None,
                }
            }),
            UnifiedStreamEvent::Usage { usage } => {
                let usage_metadata = unified_usage_to_gemini(&usage);
                if usage_metadata.is_none() {
                    record_gemini_usage_omission(context);
                }
                usage_metadata.map(|usage_metadata| GeminiChunkResponse {
                    response_id: context.native_gemini_response_id_clone(),
                    candidates: vec![GeminiCandidate {
                        index: Some(0),
                        content: None,
                        finish_reason: None,
                        safety_ratings: None,
                        token_count: None,
                        citation_metadata: None,
                    }],
                    prompt_feedback: None,
                    usage_metadata: Some(usage_metadata),
                    synthetic_metadata: None,
                })
            }
            UnifiedStreamEvent::ReasoningStart { .. }
            | UnifiedStreamEvent::ReasoningStop { .. } => None,
            UnifiedStreamEvent::ReasoningDelta { text, .. } => Some(GeminiChunkResponse {
                response_id: context.native_gemini_response_id_clone(),
                candidates: vec![GeminiCandidate {
                    index: Some(0),
                    content: Some(GeminiResponseContent {
                        role: "model".to_string(),
                        parts: vec![GeminiPart::Thought {
                            text,
                            thought: true,
                            thought_signature: None,
                        }],
                    }),
                    finish_reason: None,
                    safety_ratings: None,
                    token_count: None,
                    citation_metadata: None,
                }],
                prompt_feedback: None,
                usage_metadata: None,
                synthetic_metadata: None,
            }),
            UnifiedStreamEvent::BlobDelta { index, data } => {
                if let Some(inline_data) = gemini_inline_data_from_blob(&data) {
                    Some(GeminiChunkResponse {
                        response_id: context.native_gemini_response_id_clone(),
                        candidates: vec![GeminiCandidate {
                            index: index.or(Some(0)),
                            content: Some(GeminiResponseContent {
                                role: "model".to_string(),
                                parts: vec![GeminiPart::InlineData { inline_data }],
                            }),
                            finish_reason: None,
                            safety_ratings: None,
                            token_count: None,
                            citation_metadata: None,
                        }],
                        prompt_feedback: None,
                        usage_metadata: None,
                        synthetic_metadata: None,
                    })
                } else {
                    build_gemini_stream_diagnostic(context, TransformValueKind::BlobDelta);
                    None
                }
            }
            UnifiedStreamEvent::ItemAdded { .. }
            | UnifiedStreamEvent::ItemDone { .. }
            | UnifiedStreamEvent::MessageStart { .. }
            | UnifiedStreamEvent::MessageStop
            | UnifiedStreamEvent::ContentPartAdded { .. }
            | UnifiedStreamEvent::ContentPartDone { .. }
            | UnifiedStreamEvent::ContentBlockStart { .. }
            | UnifiedStreamEvent::ContentBlockStop { .. }
            | UnifiedStreamEvent::ReasoningSummaryPartAdded { .. }
            | UnifiedStreamEvent::ReasoningSummaryPartDone { .. }
            | UnifiedStreamEvent::Error { .. } => None,
        };

        if let Some(chunk) = maybe_event {
            transformed.push(SseEvent {
                data: serde_json::to_string(&chunk)?,
                ..Default::default()
            });
        }
    }

    if transformed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(transformed))
    }
}

pub(crate) fn try_transform_unified_chunk_to_gemini_events(
    mut unified_chunk: UnifiedChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> Result<Option<Vec<SseEvent>>, serde_json::Error> {
    let mut events = Vec::new();

    for choice in &mut unified_chunk.choices {
        let mut filtered = Vec::new();
        for part in std::mem::take(&mut choice.delta.content) {
            match part {
                UnifiedContentPartDelta::ImageDelta { .. } => {
                    build_gemini_stream_diagnostic(context, TransformValueKind::ImageDelta);
                }
                other => filtered.push(other),
            }
        }
        choice.delta.content = filtered;
    }

    let has_chunk_payload = unified_chunk.usage.is_some()
        || unified_chunk.choices.iter().any(|choice| {
            choice.delta.role.is_some()
                || !choice.delta.content.is_empty()
                || choice.finish_reason.is_some()
        });

    if has_chunk_payload {
        let value = serde_json::to_value(GeminiChunkResponse::from(unified_chunk))?;
        if value
            .get("candidates")
            .and_then(|c| c.as_array())
            .is_some_and(|candidates| !candidates.is_empty())
        {
            events.push(SseEvent {
                data: serde_json::to_string(&value)?,
                ..Default::default()
            });
        }
    }

    Ok((!events.is_empty()).then_some(events))
}

#[cfg(test)]
pub(crate) fn transform_unified_stream_events_to_gemini_events(
    stream_events: Vec<UnifiedStreamEvent>,
    context: &mut StreamTransformContext<'_>,
) -> Option<Vec<SseEvent>> {
    try_transform_unified_stream_events_to_gemini_events(stream_events, context)
        .expect("Gemini test stream payloads must serialize")
}

#[cfg(test)]
pub(crate) fn transform_unified_chunk_to_gemini_events(
    unified_chunk: UnifiedChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> Option<Vec<SseEvent>> {
    try_transform_unified_chunk_to_gemini_events(unified_chunk, context)
        .expect("Gemini test stream payloads must serialize")
}

impl From<GeminiChunkResponse> for UnifiedChunkResponse {
    fn from(gemini_chunk: GeminiChunkResponse) -> Self {
        let GeminiChunkResponse {
            response_id,
            candidates,
            prompt_feedback,
            usage_metadata,
            synthetic_metadata,
        } = gemini_chunk;

        let prompt_blocked = candidates.is_empty()
            && prompt_feedback
                .as_ref()
                .and_then(|feedback| feedback.block_reason.as_deref())
                .is_some_and(is_known_gemini_prompt_block_reason);

        let provider_session_metadata =
            build_gemini_session_metadata(prompt_feedback, &candidates, response_id.as_deref());

        let mut choices = candidates
            .into_iter()
            .enumerate()
            .map(|(candidate_position, candidate)| {
                let mut delta = UnifiedMessageDelta::default();
                let mut has_function_call = false;

                if let Some(content) = candidate.content {
                    delta.role = Some(match content.role.as_str() {
                        "model" => UnifiedRole::Assistant,
                        "user" => UnifiedRole::User,
                        _ => UnifiedRole::User,
                    });

                    // Track indices separately for different content types
                    let mut text_index = 0;
                    let mut tool_call_index = 0;
                    let mut image_index = 0;

                    for (part_index, part) in content.parts.into_iter().enumerate() {
                        match part {
                            GeminiPart::Thought { text, thought, .. } => {
                                let part = if thought {
                                    UnifiedContentPartDelta::ReasoningDelta {
                                        index: text_index,
                                        text,
                                    }
                                } else {
                                    UnifiedContentPartDelta::TextDelta {
                                        index: text_index,
                                        text,
                                    }
                                };
                                delta.content.push(part);
                                text_index += 1;
                            }
                            GeminiPart::Text { text } => {
                                delta.content.push(UnifiedContentPartDelta::TextDelta {
                                    index: text_index,
                                    text,
                                });
                                text_index += 1;
                            }
                            GeminiPart::InlineData { inline_data } => {
                                delta.content.push(UnifiedContentPartDelta::ImageDelta {
                                    index: image_index,
                                    url: None,
                                    data: Some(inline_data.data),
                                });
                                image_index += 1;
                            }
                            GeminiPart::FileData { .. } => {
                                // File data doesn't map well to delta, skip for now
                            }
                            GeminiPart::ExecutableCode { executable_code } => {
                                has_function_call = true;
                                delta.content.push(UnifiedContentPartDelta::ToolCallDelta(
                                    UnifiedToolCallDelta {
                                        index: tool_call_index,
                                        id: response_id.as_deref().map(|response_id| {
                                            build_gemini_synthetic_tool_call_id(
                                                response_id,
                                                candidate.index.unwrap_or_else(|| {
                                                    u32::try_from(candidate_position)
                                                        .unwrap_or(u32::MAX)
                                                }),
                                                u32::try_from(part_index).unwrap_or(u32::MAX),
                                                "code_interpreter",
                                            )
                                        }),
                                        name: Some("code_interpreter".to_string()),
                                        arguments: Some(
                                            json!({
                                                "language": executable_code.language,
                                                "code": executable_code.code,
                                            })
                                            .to_string(),
                                        ),
                                    },
                                ));
                                tool_call_index += 1;
                            }
                            GeminiPart::FunctionCall {
                                function_call,
                                thought_signature: _,
                            } => {
                                has_function_call = true;
                                let candidate_index = candidate.index.unwrap_or_else(|| {
                                    u32::try_from(candidate_position).unwrap_or(u32::MAX)
                                });
                                let id = function_call.id.clone().or_else(|| {
                                    response_id.as_deref().map(|response_id| {
                                        build_gemini_synthetic_tool_call_id(
                                            response_id,
                                            candidate_index,
                                            u32::try_from(part_index).unwrap_or(u32::MAX),
                                            &function_call.name,
                                        )
                                    })
                                });
                                delta.content.push(UnifiedContentPartDelta::ToolCallDelta(
                                    UnifiedToolCallDelta {
                                        index: tool_call_index,
                                        id,
                                        name: Some(function_call.name),
                                        arguments: Some(function_call.args.to_string()),
                                    },
                                ));
                                tool_call_index += 1;
                            }
                            _ => {}
                        }
                    }
                }

                let finish_reason = candidate.finish_reason.map(|fr| {
                    crate::service::transform::unified::map_gemini_finish_reason_to_openai(
                        &fr,
                        has_function_call,
                    )
                });

                UnifiedChunkChoice {
                    index: candidate.index.unwrap_or_else(|| {
                        u32::try_from(candidate_position)
                            .expect("Gemini candidate position must fit the stream index contract")
                    }),
                    delta,
                    finish_reason,
                }
            })
            .collect::<Vec<_>>();
        if prompt_blocked {
            choices.push(UnifiedChunkChoice {
                index: 0,
                delta: UnifiedMessageDelta::default(),
                finish_reason: Some("content_filter".to_string()),
            });
        }

        let usage = usage_metadata.and_then(|usage| gemini_usage_to_unified(&usage).ok());

        let synthetic_id = response_id.is_none();
        let synthetic_model = true;

        UnifiedChunkResponse {
            // Gemini chunks don't carry top-level id/model fields.
            id: response_id.unwrap_or_else(|| build_gemini_synthetic_response_id("chunk")),
            model: Some("gemini".to_string()),
            choices,
            usage,
            created: Some(Utc::now().timestamp()),
            object: Some("chat.completion.chunk".to_string()),
            provider_session_metadata,
            synthetic_metadata: merge_gemini_synthetic_metadata(
                synthetic_metadata,
                build_gemini_synthetic_metadata(synthetic_id, synthetic_model, false),
            ),
        }
    }
}
