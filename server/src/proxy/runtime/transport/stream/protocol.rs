use super::*;

pub(super) struct StreamReadFailure {
    pub(super) operator_message: String,
    pub(super) response_visibility: ResponseVisibilityTracker,
}

pub(super) struct StreamWorkerCompletion(pub(super) Option<oneshot::Sender<()>>);

impl Drop for StreamWorkerCompletion {
    fn drop(&mut self) {
        if let Some(completed) = self.0.take() {
            let _ = completed.send(());
        }
    }
}

pub(super) fn validate_sse_content_encoding(
    headers: &HeaderMap,
    response_visibility: &ResponseVisibilityTracker,
) -> Result<(), ProxyError> {
    match parse_content_encoding(headers) {
        Ok(UpstreamContentEncoding::Identity) => Ok(()),
        Ok(UpstreamContentEncoding::Gzip) | Err(_) => Err(upstream_stream_error(
            ProxyErrorCode::UpstreamResponseError,
            response_visibility,
            "SSE response Content-Encoding is invalid or unsupported",
        )),
    }
}

pub(super) fn validate_stream_chunk(
    chunk: bytes::Bytes,
    buffer_limit_bytes: usize,
    response_visibility: &ResponseVisibilityTracker,
) -> Result<bytes::Bytes, StreamReadFailure> {
    if chunk.len() <= buffer_limit_bytes {
        return Ok(chunk);
    }

    Err(StreamReadFailure {
        operator_message: format!(
            "SSE response chunk exceeded {buffer_limit_bytes} bytes (observed at least {})",
            buffer_limit_bytes.saturating_add(1),
        ),
        response_visibility: response_visibility.clone(),
    })
}

pub(super) async fn sync_stream_usage_to_evidence_context(
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    transformer: &mut StreamTransformer,
    usage_required: bool,
) {
    if usage_required {
        match transformer.materialized_output_image_count() {
            Ok(Some(quantity)) => {
                let context = evidence_context.lock().await;
                match context.evidence.observe_usage_meter(
                    WireMeter::ImageOutputCount,
                    quantity,
                    WireEvidenceSource::DerivedExact,
                ) {
                    Ok(true) => {}
                    Ok(false) => crate::warn_event!(
                        "usage.materialized_stream_observation_not_applied",
                        reason = "missing_or_terminal_fact_draft",
                    ),
                    Err(_error) => {
                        crate::error_event!("usage.materialized_stream_observation_invalid",)
                    }
                }
            }
            Ok(None) => {}
            Err(_error) => crate::error_event!("usage.materialized_stream_observation_invalid",),
        }
    }

    let strict_wire_usage = transformer.observe_usage_fact(usage_required);
    if matches!(&strict_wire_usage, Ok(None)) {
        return;
    }

    let context = evidence_context.lock().await;
    match strict_wire_usage {
        Ok(Some(observation)) => match context.evidence.apply_usage_observation(&observation) {
            Ok(true) => {}
            Ok(false) => crate::warn_event!(
                "usage.stream_observation_not_applied",
                reason = "missing_or_terminal_fact_draft",
            ),
            Err(_error) => crate::error_event!("usage.stream_observation_invalid",),
        },
        Ok(None) => {}
        Err(_error) => {
            crate::error_event!("usage.stream_producer_failed")
        }
    }
}

pub(super) fn upstream_stream_error(
    code: ProxyErrorCode,
    response_visibility: &ResponseVisibilityTracker,
    operator_message: impl Into<String>,
) -> ProxyError {
    if code == ProxyErrorCode::UpstreamTimeoutError {
        ProxyError::upstream_timeout(
            TimeoutPhase::FirstByte,
            ExecutionStage::UpstreamResponse,
            response_visibility.current(),
            operator_message,
        )
    } else {
        ProxyError::gateway(
            code,
            ExecutionStage::UpstreamResponse,
            response_visibility.current(),
            None,
            operator_message,
        )
    }
}

pub(super) fn transform_failure_to_proxy_error(
    failure: &TransformFailure,
    visibility: ResponseVisibility,
) -> ProxyError {
    classify_transform_failure(failure, visibility)
}

pub(super) fn encode_guarded_transform_terminal(
    downstream_protocol: DownstreamProtocol,
    request_id: &str,
    proxy_error: &ProxyError,
) -> Result<Bytes, FatalStreamEncodeError> {
    encode_fatal_stream_error(
        downstream_protocol,
        FatalStreamErrorFact {
            request_id,
            code: proxy_error.code().as_str(),
            category: proxy_error_category(proxy_error.code(), downstream_protocol),
            public_message: proxy_error.public_message(),
            http_status: proxy_error.status_code().as_u16(),
        },
    )
    .map(|event| event.to_bytes().freeze())
}

pub(super) fn downstream_response_build_error(
    response_visibility: &ResponseVisibilityTracker,
    operator_message: impl Into<String>,
) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::DownstreamSendError,
        ExecutionStage::DownstreamSend,
        response_visibility.current(),
        None,
        operator_message,
    )
}

pub(super) fn downstream_body_limit_error(
    response_visibility: &ResponseVisibilityTracker,
    limit_bytes: usize,
) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::DownstreamSendError,
        ExecutionStage::DownstreamSend,
        response_visibility.current(),
        None,
        format!("SSE downstream application body exceeded {limit_bytes} bytes"),
    )
}

pub(super) fn is_downstream_openai_done_event(
    downstream_protocol: DownstreamProtocol,
    event: &SseEvent,
) -> bool {
    downstream_protocol == DownstreamProtocol::Openai && is_sse_done_sentinel(event)
}

pub(super) fn is_sse_done_sentinel(event: &SseEvent) -> bool {
    event.data.trim() == "[DONE]"
}

pub(super) fn is_downstream_terminal_event(
    downstream_protocol: DownstreamProtocol,
    event: &SseEvent,
) -> bool {
    if is_sse_done_sentinel(event) {
        return true;
    }
    let Ok(data) = serde_json::from_str::<serde_json::Value>(&event.data) else {
        return false;
    };
    match downstream_protocol {
        DownstreamProtocol::Openai => {
            data.get("error").is_some()
                || matches!(
                    data.get("type").and_then(serde_json::Value::as_str),
                    Some(
                        "image_generation.completed"
                            | "image_generation.done"
                            | "image_generation.failed"
                            | "image_edit.completed"
                            | "image_edit.done"
                            | "image_edit.failed"
                    )
                )
        }
        DownstreamProtocol::Responses => {
            event.event.as_deref() == Some("error")
                || matches!(
                    data.get("type").and_then(serde_json::Value::as_str),
                    Some(
                        "response.completed"
                            | "response.incomplete"
                            | "response.failed"
                            | "response.error"
                            | "error"
                    )
                )
        }
        DownstreamProtocol::Anthropic => {
            matches!(event.event.as_deref(), Some("message_stop" | "error"))
                || data.get("type").and_then(serde_json::Value::as_str) == Some("error")
        }
        DownstreamProtocol::Gemini => {
            data.get("error").is_some()
                || data
                    .get("candidates")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|candidates| {
                        candidates.iter().any(|candidate| {
                            candidate
                                .get("finishReason")
                                .is_some_and(|reason| !reason.is_null())
                        })
                    })
                || data
                    .pointer("/promptFeedback/blockReason")
                    .is_some_and(|reason| !reason.is_null())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_images_completed_event_is_terminal_without_done_event() {
        for kind in ["image_generation.completed", "image_edit.completed"] {
            assert!(is_downstream_terminal_event(
                DownstreamProtocol::Openai,
                &SseEvent {
                    data: serde_json::json!({"type": kind, "b64_json": "AA=="}).to_string(),
                    ..Default::default()
                }
            ));
        }
    }

    #[test]
    fn cliproxyapi_image_preview_is_not_terminal_but_cumulative_completion_is() {
        assert!(!is_downstream_terminal_event(
            DownstreamProtocol::Openai,
            &SseEvent {
                data: serde_json::json!({
                    "type": "image_generation.partial_image",
                    "b64_json": "preview"
                })
                .to_string(),
                ..Default::default()
            }
        ));
        assert!(is_downstream_terminal_event(
            DownstreamProtocol::Openai,
            &SseEvent {
                data: serde_json::json!({
                    "type": "image_generation.completed",
                    "data": [
                        {"id":"one","url":"https://images.invalid/one.png"},
                        {"id":"two","b64_json":"dHdv"}
                    ]
                })
                .to_string(),
                ..Default::default()
            }
        ));
    }
}
