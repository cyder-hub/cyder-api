use std::sync::Arc;

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use chrono::Utc;
use futures::StreamExt;
use tokio::{
    sync::{Mutex as TokioMutex, mpsc, oneshot},
    time::{Instant, timeout_at},
};

use super::{
    body::{
        BODY_FRAME_CHANNEL_CAPACITY, BodyFrame, FrameDeliveryError, GuardedBodyStream,
        guarded_body, send_body_frame, send_terminal_body_event,
    },
    lifecycle::{
        ProxyTerminationCause, ProxyTerminationCoordinator, TotalWatchdogResult,
        await_cleanup_with_total_watchdog,
    },
    response::build_response_builder,
};
use crate::{
    config::{ProxyTimeoutConfig, SseResponseConfig},
    proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
        TimeoutPhase,
        cancellation::ProxyCancellationContext,
        classify_transform_failure,
        logging::{
            RequestEvidenceContext, RequestEvidenceStatus, log_transform_failure,
            log_transform_summary,
        },
        proxy_error_category,
        request_context::RequestId,
        runtime::{
            api_key_lease::ApiKeyRequestLeaseFinalizer,
            log_writer::{finalize_streaming_evidence_context, record_streaming_completion},
        },
    },
    schema::enum_def::{DownstreamProtocol, ReportedCostProfile, UpstreamProtocol},
    service::{
        app_state::AppState,
        artifact::{
            ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactKindV4,
            ArtifactPartialReasonV4, ArtifactStore, ArtifactStreamCaptureRequestV4,
            ArtifactStreamFinalOutcomeV4, ArtifactStreamSession,
        },
        request_evidence::{
            RequestEvidenceHandle, RequestEvidenceStreamingResponseCommit, TransformSegmentV3,
        },
        transform::{
            FatalStreamEncodeError, FatalStreamErrorFact, SourceStreamTermination,
            StreamTransformer, TransformAction, TransformFailure, TransformOutcomeKind,
            TransformOutcomeSummary, TransformSemanticUnit, encode_fatal_stream_error,
            merge_transform_summaries, protocols_share_wire_format,
        },
        upstream_response::{UpstreamContentEncoding, parse_content_encoding},
    },
    usage::{UsageEvidenceSource, UsageMeter},
    utils::sse::{
        SseBodyLimitCounter, SseEvent, SseFrame, SseNormalFinishItem, SseParser, SseRawRecord,
    },
};

struct StreamingResponseArtifactSessions {
    upstream_response: ArtifactStreamSession,
    downstream_response: ArtifactStreamSession,
}

impl StreamingResponseArtifactSessions {
    fn abort(self) {
        self.upstream_response.abort();
        self.downstream_response.abort();
    }
}

struct PendingStreamingResponseCaptures {
    sessions: StreamingResponseArtifactSessions,
    upstream_response_handle: crate::service::artifact::ArtifactCaptureHandle,
    downstream_response_handle: crate::service::artifact::ArtifactCaptureHandle,
}

impl PendingStreamingResponseCaptures {
    fn abort(self) {
        self.sessions.abort();
    }
}

struct StreamResponseArtifactCapture {
    session: Option<ArtifactStreamSession>,
    accepting_units: bool,
}

impl StreamResponseArtifactCapture {
    fn new(session: ArtifactStreamSession) -> Self {
        Self {
            session: Some(session),
            accepting_units: true,
        }
    }

    fn try_append(&mut self, unit: Bytes) {
        if !self.accepting_units {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if session.try_append(unit).is_err() {
            // The session retains the first capture-local reason and can still
            // finalize the already accepted atomic prefix. Proxy execution and
            // the independent hard-limit counter continue.
            self.accepting_units = false;
        }
    }

    fn finish_complete(&mut self) {
        self.finish(ArtifactStreamFinalOutcomeV4::Complete);
    }

    fn finish_partial(&mut self, reason: ArtifactPartialReasonV4) {
        self.finish(ArtifactStreamFinalOutcomeV4::Partial(reason));
    }

    fn finish(&mut self, outcome: ArtifactStreamFinalOutcomeV4) {
        if let Some(session) = self.session.take() {
            session.finish(outcome);
        }
    }
}

impl Drop for StreamResponseArtifactCapture {
    fn drop(&mut self) {
        self.finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
    }
}

struct DownstreamResponseArtifactCapture {
    capture: StreamResponseArtifactCapture,
    body_limit: SseBodyLimitCounter,
}

impl DownstreamResponseArtifactCapture {
    fn new(session: ArtifactStreamSession, body_limit_bytes: usize) -> Self {
        Self {
            capture: StreamResponseArtifactCapture::new(session),
            body_limit: SseBodyLimitCounter::new(body_limit_bytes),
        }
    }

    fn try_append_event(&mut self, bytes: &Bytes, terminal: bool) -> bool {
        if !self.body_limit.try_accept_unit(bytes.len()) {
            self.capture
                .finish_partial(ArtifactPartialReasonV4::BodyLimitExceeded);
            return false;
        }
        self.capture.try_append(bytes.clone());
        if terminal {
            self.capture.finish_complete();
        }
        true
    }

    fn finish_complete(&mut self) {
        self.capture.finish_complete();
    }

    fn finish_partial(&mut self, reason: ArtifactPartialReasonV4) {
        self.capture.finish_partial(reason);
    }
}

fn partial_reason_for_proxy_error(error: &ProxyError) -> ArtifactPartialReasonV4 {
    match error.code() {
        ProxyErrorCode::ClientCancelledError => ArtifactPartialReasonV4::ClientCancelled,
        ProxyErrorCode::UpstreamTimeoutError => ArtifactPartialReasonV4::Timeout,
        _ => ArtifactPartialReasonV4::ExecutionInterrupted,
    }
}

fn partial_reason_for_delivery_error(error: FrameDeliveryError) -> ArtifactPartialReasonV4 {
    match error {
        FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped => {
            ArtifactPartialReasonV4::ClientCancelled
        }
        FrameDeliveryError::Timeout { .. } => ArtifactPartialReasonV4::Timeout,
    }
}

fn partial_reason_for_termination(cause: ProxyTerminationCause) -> ArtifactPartialReasonV4 {
    match cause {
        ProxyTerminationCause::ClientCancelled => ArtifactPartialReasonV4::ClientCancelled,
        ProxyTerminationCause::Timeout { .. } => ArtifactPartialReasonV4::Timeout,
        ProxyTerminationCause::UpstreamError
        | ProxyTerminationCause::DownstreamError
        | ProxyTerminationCause::Success => ArtifactPartialReasonV4::ExecutionInterrupted,
    }
}

fn start_streaming_response_captures(
    artifact_store: &dyn ArtifactStore,
    request_id: &RequestId,
    captured_at: i64,
) -> PendingStreamingResponseCaptures {
    let upstream_request = ArtifactStreamCaptureRequestV4::try_new(
        request_id.as_str(),
        ArtifactKindV4::UpstreamResponse,
        ArtifactContentTypeV4::Text,
        ArtifactContentEncodingV4::Identity,
        captured_at,
    )
    .expect("authenticated proxy request id and stream Artifact metadata must be valid");
    let downstream_request = ArtifactStreamCaptureRequestV4::try_new(
        request_id.as_str(),
        ArtifactKindV4::DownstreamResponse,
        ArtifactContentTypeV4::Text,
        ArtifactContentEncodingV4::Identity,
        captured_at,
    )
    .expect("authenticated proxy request id and stream Artifact metadata must be valid");
    let (upstream_response, upstream_response_handle) =
        artifact_store.start_stream(upstream_request).into_parts();
    let (downstream_response, downstream_response_handle) =
        artifact_store.start_stream(downstream_request).into_parts();

    PendingStreamingResponseCaptures {
        sessions: StreamingResponseArtifactSessions {
            upstream_response,
            downstream_response,
        },
        upstream_response_handle,
        downstream_response_handle,
    }
}

fn commit_streaming_response_headers(
    evidence: &RequestEvidenceHandle,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    pending_captures: PendingStreamingResponseCaptures,
    release_worker: impl FnOnce(StreamingResponseArtifactSessions),
) -> bool {
    let PendingStreamingResponseCaptures {
        sessions,
        upstream_response_handle,
        downstream_response_handle,
    } = pending_captures;
    if evidence.commit_streaming_response(
        status_code.as_u16(),
        upstream_response_handle,
        downstream_response_handle,
    ) != RequestEvidenceStreamingResponseCommit::Committed
    {
        crate::error_event!(
            "persistence.actual_response_not_recorded",
            actual_response_mode = "STREAMING",
            reason = "duplicate_conflict_or_terminal",
        );
        sessions.abort();
        return false;
    }
    response_visibility.advance_to(ResponseVisibility::HeadersCommitted);
    release_worker(sessions);
    true
}

struct StreamReadFailure {
    operator_message: String,
    response_visibility: ResponseVisibilityTracker,
}

struct StreamWorkerCompletion(Option<oneshot::Sender<()>>);

impl Drop for StreamWorkerCompletion {
    fn drop(&mut self) {
        if let Some(completed) = self.0.take() {
            let _ = completed.send(());
        }
    }
}

fn validate_sse_content_encoding(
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

fn validate_stream_chunk(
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
    if let Some(observation) = transformer
        .take_reported_cost_observation(usage_required, Utc::now().timestamp_millis().max(0))
    {
        let context = evidence_context.lock().await;
        if !context
            .evidence
            .apply_reported_cost_observation(&observation)
        {
            crate::warn_event!(
                "cost.reported_stream_observation_not_applied",
                reason = "profile_mismatch_duplicate_or_terminal",
            );
        }
    }

    if usage_required {
        match transformer.materialized_output_image_count() {
            Ok(Some(quantity)) => {
                let context = evidence_context.lock().await;
                match context.evidence.observe_usage_meter(
                    UsageMeter::ImageOutputCount,
                    quantity,
                    UsageEvidenceSource::DerivedExact,
                ) {
                    Ok(true) => {}
                    Ok(false) => crate::warn_event!(
                        "usage.materialized_stream_observation_not_applied",
                        reason = "missing_or_terminal_fact_draft",
                    ),
                    Err(error) => crate::error_event!(
                        "usage.materialized_stream_observation_invalid",
                        error = error.to_string(),
                    ),
                }
            }
            Ok(None) => {}
            Err(error) => crate::error_event!(
                "usage.materialized_stream_observation_invalid",
                error = error.to_string(),
            ),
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
            Err(error) => crate::error_event!(
                "usage.stream_observation_invalid",
                error = error.to_string(),
            ),
        },
        Ok(None) => {}
        Err(error) => {
            crate::error_event!("usage.stream_producer_failed", error = error.to_string(),)
        }
    }
}

fn upstream_stream_error(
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

fn transform_failure_to_proxy_error(
    failure: &TransformFailure,
    visibility: ResponseVisibility,
) -> ProxyError {
    classify_transform_failure(failure, visibility)
}

fn encode_guarded_transform_terminal(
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

fn downstream_response_build_error(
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

fn downstream_body_limit_error(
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

fn is_downstream_openai_done_event(
    downstream_protocol: DownstreamProtocol,
    event: &SseEvent,
) -> bool {
    downstream_protocol == DownstreamProtocol::Openai && is_sse_done_sentinel(event)
}

fn is_sse_done_sentinel(event: &SseEvent) -> bool {
    event.data.trim() == "[DONE]"
}

fn is_downstream_terminal_event(downstream_protocol: DownstreamProtocol, event: &SseEvent) -> bool {
    if is_sse_done_sentinel(event) {
        return true;
    }
    let Ok(data) = serde_json::from_str::<serde_json::Value>(&event.data) else {
        return false;
    };
    match downstream_protocol {
        DownstreamProtocol::Openai => false,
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

async fn finalize_streaming_error(
    app_state: &Arc<AppState>,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    proxy_error: &ProxyError,
) {
    let mut context = evidence_context.lock().await;
    finalize_streaming_evidence_context(
        &mut context,
        url,
        status_code,
        Utc::now().timestamp_millis(),
        RequestEvidenceStatus::Error,
        Some(proxy_error),
    );
    crate::logging::log_proxy_error_event(
        "proxy.stream_terminal_error",
        Some(context.request_id.as_str()),
        Some(context.id),
        proxy_error,
    );
    record_streaming_completion(app_state, &context).await;
}

async fn finalize_streaming_error_and_release(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    api_key_request_lease: &mut ApiKeyRequestLeaseFinalizer,
    proxy_error: &ProxyError,
) {
    await_cleanup_with_total_watchdog(cancellation, coordinator, async {
        finalize_streaming_error(app_state, evidence_context, url, status_code, proxy_error).await;
        api_key_request_lease.release().await;
    })
    .await;
}

fn stream_io_error(proxy_error: &ProxyError) -> std::io::Error {
    let kind = if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
        std::io::ErrorKind::ConnectionAborted
    } else if proxy_error.code() == ProxyErrorCode::UpstreamTimeoutError {
        std::io::ErrorKind::TimedOut
    } else {
        std::io::ErrorKind::Other
    };
    std::io::Error::new(kind, proxy_error.operator_message().to_string())
}

fn watchdog_timeout_phase(
    result: TotalWatchdogResult,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
) -> Option<TimeoutPhase> {
    match result {
        TotalWatchdogResult::Expired => Some(TimeoutPhase::Total),
        TotalWatchdogResult::Cancelled => {
            if cancellation.is_cancelled() {
                None
            } else {
                match coordinator.terminal() {
                    Some(ProxyTerminationCause::Timeout { phase }) => Some(phase),
                    Some(ProxyTerminationCause::ClientCancelled) => None,
                    _ => Some(TimeoutPhase::Total),
                }
            }
        }
    }
}

async fn finalize_guarded_stream_failure(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    sender: &mpsc::Sender<BodyFrame>,
    downstream_capture: &mut DownstreamResponseArtifactCapture,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    api_key_request_lease: &mut ApiKeyRequestLeaseFinalizer,
    proxy_error: &ProxyError,
) {
    finalize_guarded_stream_failure_delivery(
        app_state,
        cancellation,
        coordinator,
        sender,
        downstream_capture,
        evidence_context,
        url,
        status_code,
        response_visibility,
        api_key_request_lease,
        proxy_error,
        None,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn finalize_guarded_transform_failure(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    sender: &mpsc::Sender<BodyFrame>,
    downstream_capture: &mut DownstreamResponseArtifactCapture,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    api_key_request_lease: &mut ApiKeyRequestLeaseFinalizer,
    downstream_protocol: DownstreamProtocol,
    request_id: &RequestId,
    proxy_error: &ProxyError,
) {
    let terminal_event =
        encode_guarded_transform_terminal(downstream_protocol, request_id.as_str(), proxy_error);
    let terminal_bytes = match terminal_event {
        Ok(bytes) => Some(bytes),
        Err(error) => {
            crate::warn_event!(
                "proxy.stream_terminal_encode_failed",
                request_id = request_id.as_str(),
                error_code = proxy_error.code().as_str(),
                downstream_protocol = format!("{downstream_protocol:?}"),
                encoder_error = error.to_string(),
            );
            None
        }
    };

    finalize_guarded_stream_failure_delivery(
        app_state,
        cancellation,
        coordinator,
        sender,
        downstream_capture,
        evidence_context,
        url,
        status_code,
        response_visibility,
        api_key_request_lease,
        proxy_error,
        terminal_bytes,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn finalize_guarded_stream_failure_delivery(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    sender: &mpsc::Sender<BodyFrame>,
    downstream_capture: &mut DownstreamResponseArtifactCapture,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    api_key_request_lease: &mut ApiKeyRequestLeaseFinalizer,
    proxy_error: &ProxyError,
    terminal_bytes: Option<Bytes>,
) {
    if let Some(cause) = coordinator.terminal() {
        downstream_capture.finish_partial(partial_reason_for_termination(cause));
        return;
    }

    let terminal_bytes =
        terminal_bytes.filter(|bytes| downstream_capture.try_append_event(bytes, true));
    if terminal_bytes.is_none() {
        downstream_capture.finish_partial(partial_reason_for_proxy_error(proxy_error));
    }

    let delivery = match terminal_bytes {
        Some(bytes) => send_terminal_body_event(sender, bytes, cancellation, coordinator).await,
        None => {
            send_body_frame(
                sender,
                Err(stream_io_error(proxy_error)),
                cancellation,
                coordinator,
            )
            .await
        }
    };
    match delivery {
        Ok(()) => {
            coordinator.try_terminate_error(proxy_error);
            finalize_streaming_error_and_release(
                app_state,
                cancellation,
                coordinator,
                evidence_context,
                url,
                status_code,
                api_key_request_lease,
                proxy_error,
            )
            .await;
        }
        Err(FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped) => {
            cancellation.cancel_now("downstream stopped consuming the guarded response body");
        }
        Err(FrameDeliveryError::Timeout { phase }) => {
            let terminal_error = if proxy_error.timeout_phase() == Some(phase) {
                proxy_error.clone()
            } else {
                ProxyError::upstream_timeout(
                    phase,
                    ExecutionStage::DownstreamSend,
                    response_visibility.current(),
                    format!("guarded response body exceeded the {phase:?} timeout"),
                )
            };
            coordinator.try_terminate_error(&terminal_error);
            finalize_streaming_error_and_release(
                app_state,
                cancellation,
                coordinator,
                evidence_context,
                url,
                status_code,
                api_key_request_lease,
                &terminal_error,
            )
            .await;
        }
    }
}

fn record_stream_transform_diagnostics(
    context: &RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
    failure: Option<&TransformFailure>,
) -> bool {
    match context.evidence.record_transform_diagnostics(
        TransformSegmentV3::StreamResponse,
        protocols_share_wire_format(context.downstream_protocol, context.upstream_protocol),
        summary,
        failure,
    ) {
        Ok(true) => true,
        Ok(false) => {
            crate::warn_event!(
                "persistence.stream_response_transform_diagnostic_not_recorded",
                segment = "STREAM_RESPONSE",
                reason = "duplicate_or_terminal",
            );
            false
        }
        Err(error) => {
            crate::error_event!(
                "persistence.stream_response_transform_diagnostic_invalid",
                segment = "STREAM_RESPONSE",
                error = error.to_string(),
            );
            false
        }
    }
}

async fn snapshot_and_record_stream_transform_summary_once(
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    transformer: &StreamTransformer,
) {
    let summary = transformer.diagnostics_snapshot();
    let context = evidence_context.lock().await;
    record_stream_transform_diagnostics(&context, &summary, None);
    log_transform_summary(TransformSegmentV3::StreamResponse, &context, &summary);
}

fn aggregate_stream_transform_failure(
    transformer: &StreamTransformer,
    failure: &TransformFailure,
) -> TransformFailure {
    let stream_summary = transformer.diagnostics_snapshot();
    let matching_control_is_already_aggregated =
        stream_summary.control_fact().is_some_and(|fact| {
            let (outcome, action) = match failure.origin {
                crate::service::transform::TransformFailureOrigin::DownstreamInput
                | crate::service::transform::TransformFailureOrigin::TargetCapability => (
                    TransformOutcomeKind::ExplicitReject,
                    TransformAction::Reject,
                ),
                crate::service::transform::TransformFailureOrigin::UpstreamPayload
                | crate::service::transform::TransformFailureOrigin::TargetEncoding
                | crate::service::transform::TransformFailureOrigin::InternalInvariant => {
                    (TransformOutcomeKind::FatalError, TransformAction::Terminate)
                }
            };
            fact.phase == failure.phase
                && fact.semantic_unit == failure.semantic_unit
                && fact.outcome == outcome
                && fact.action == action
                && fact.reason_code == failure.reason_code
        });
    let mut aggregate_failure = failure.clone();
    aggregate_failure.summary = if matching_control_is_already_aggregated {
        stream_summary
    } else {
        merge_transform_summaries([stream_summary, failure.summary.clone()])
    };
    aggregate_failure
}

async fn snapshot_and_record_stream_transform_failure_once(
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    transformer: &StreamTransformer,
    failure: &TransformFailure,
) {
    let aggregate_failure = aggregate_stream_transform_failure(transformer, failure);
    let context = evidence_context.lock().await;
    record_stream_transform_diagnostics(
        &context,
        &aggregate_failure.summary,
        Some(&aggregate_failure),
    );
    log_transform_failure(
        TransformSegmentV3::StreamResponse,
        &context,
        &aggregate_failure,
    );
}

async fn finalize_guarded_stream_success(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    mut transformer: StreamTransformer,
    url: &str,
    status_code: StatusCode,
    model_str: &str,
    api_key_request_lease: &mut ApiKeyRequestLeaseFinalizer,
) {
    await_cleanup_with_total_watchdog(cancellation, coordinator, async {
        let completed_at = Utc::now().timestamp_millis();
        sync_stream_usage_to_evidence_context(evidence_context, &mut transformer, true).await;
        let transform_summary = transformer.diagnostics_snapshot();
        let context_snapshot = {
            let mut context = evidence_context.lock().await;
            context
                .evidence
                .record_upstream_outcome(crate::schema::enum_def::UpstreamOutcome::Succeeded);
            finalize_streaming_evidence_context(
                &mut context,
                url,
                status_code,
                completed_at,
                RequestEvidenceStatus::Success,
                None,
            );
            record_stream_transform_diagnostics(&context, &transform_summary, None);
            log_transform_summary(
                TransformSegmentV3::StreamResponse,
                &context,
                &transform_summary,
            );
            crate::debug_event!(
                "proxy.request_succeeded_debug",
                request_id = &context.request_id,
                log_id = context.id,
                model = model_str,
                status_code = status_code.as_u16(),
                is_stream = true,
                latency_ms = completed_at.saturating_sub(context.request_received_at),
            );
            context.clone()
        };
        record_streaming_completion(app_state, &context_snapshot).await;
        api_key_request_lease.release().await;
    })
    .await;
    coordinator.try_terminate(ProxyTerminationCause::Success);
}

#[allow(clippy::too_many_arguments)]
async fn run_guarded_stream_worker(
    app_state: Arc<AppState>,
    cancellation: ProxyCancellationContext,
    coordinator: ProxyTerminationCoordinator,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    model_str: String,
    response: reqwest::Response,
    url: String,
    status_code: StatusCode,
    mut api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    reported_cost_profile: ReportedCostProfile,
    proxy_timeouts: ProxyTimeoutConfig,
    sse_response_limits: SseResponseConfig,
    response_visibility: ResponseVisibilityTracker,
    response_committed: oneshot::Receiver<StreamingResponseArtifactSessions>,
    sender: mpsc::Sender<BodyFrame>,
    request_id: RequestId,
    log_id: i64,
    worker_completed: oneshot::Sender<()>,
) {
    let _worker_completion = StreamWorkerCompletion(Some(worker_completed));
    let stream_artifact_sessions = match response_committed.await {
        Ok(sessions) => sessions,
        Err(_) => {
            api_key_request_lease.release().await;
            return;
        }
    };
    let StreamingResponseArtifactSessions {
        upstream_response,
        downstream_response,
    } = stream_artifact_sessions;
    let mut upstream_capture = StreamResponseArtifactCapture::new(upstream_response);
    let mut downstream_capture = DownstreamResponseArtifactCapture::new(
        downstream_response,
        sse_response_limits.downstream_body_limit_bytes,
    );
    debug_assert!(
        response_visibility.current() >= ResponseVisibility::HeadersCommitted,
        "guarded stream worker must not consume upstream bytes before downstream headers commit"
    );

    let mut stream = response.bytes_stream();
    let mut transformer = StreamTransformer::new(upstream_protocol, downstream_protocol);
    if !transformer.enable_reported_cost_observation(reported_cost_profile) {
        crate::warn_event!(
            "cost.reported_stream_observer_not_enabled",
            reason = "duplicate_or_incompatible_upstream_protocol",
        );
    }
    let mut parser = SseParser::new(sse_response_limits.clone());
    let mut upstream_body_limit =
        SseBodyLimitCounter::new(sse_response_limits.upstream_body_limit_bytes);
    let mut saw_nonempty_raw_body = false;
    let mut downstream_terminal_observed = false;
    let mut active_read_deadline = None;

    loop {
        let wait_started_at = Instant::now();
        let (read_timeout, read_phase) = if saw_nonempty_raw_body {
            (proxy_timeouts.response_idle(), TimeoutPhase::ResponseIdle)
        } else {
            (proxy_timeouts.first_byte(), TimeoutPhase::FirstByte)
        };
        let read_deadline =
            *active_read_deadline.get_or_insert_with(|| wait_started_at + read_timeout);
        let watchdog = coordinator.arm_total_watchdog(
            cancellation
                .total_deadline()
                .expect("proxy total deadline must be initialized before guarded Body"),
        );
        let read_result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                upstream_capture.finish_partial(ArtifactPartialReasonV4::ClientCancelled);
                downstream_capture.finish_partial(ArtifactPartialReasonV4::ClientCancelled);
                sync_stream_usage_to_evidence_context(
                    &evidence_context,
                    &mut transformer,
                    false,
                )
                .await;
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
                return;
            },
            result = timeout_at(read_deadline, stream.next()) => match result {
                Ok(Some(Ok(chunk))) => Ok(Some(chunk)),
                Ok(Some(Err(error))) => {
                    if error.is_timeout() {
                        Err(ProxyError::upstream_timeout(
                            read_phase,
                            ExecutionStage::UpstreamResponse,
                            response_visibility.current(),
                            format!("LLM stream transport failed during {read_phase:?}"),
                        ))
                    } else {
                        Err(ProxyError::gateway(
                            ProxyErrorCode::UpstreamResponseError,
                            ExecutionStage::UpstreamResponse,
                            response_visibility.current(),
                            None,
                            format!("LLM stream transport failed: {error}"),
                        ))
                    }
                }
                Ok(None) => Ok(None),
                Err(_) => Err(ProxyError::upstream_timeout(
                    read_phase,
                    ExecutionStage::UpstreamResponse,
                    response_visibility.current(),
                    format!("LLM stream timed out during the {read_phase:?} phase"),
                )),
            },
            watchdog_result = watchdog.wait() => match watchdog_timeout_phase(
                watchdog_result,
                &cancellation,
                &coordinator,
            ) {
                Some(phase) => Err(ProxyError::upstream_timeout(
                    phase,
                    ExecutionStage::UpstreamResponse,
                    response_visibility.current(),
                    format!("LLM stream exceeded the {phase:?} timeout"),
                )),
                None => {
                    let partial_reason = if cancellation.is_cancelled() {
                        ArtifactPartialReasonV4::ClientCancelled
                    } else {
                        ArtifactPartialReasonV4::ExecutionInterrupted
                    };
                    upstream_capture.finish_partial(partial_reason);
                    downstream_capture.finish_partial(partial_reason);
                    snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
                    return;
                }
            },
        };

        let at_eof = matches!(read_result, Ok(None));
        let mut upstream_limit_exceeded = false;
        let mut next_item = match read_result {
            Ok(Some(chunk)) => {
                let received_at = Instant::now();
                cancellation.timing().observe_upstream_raw_chunk(
                    &chunk,
                    Utc::now().timestamp_millis(),
                    wait_started_at,
                    received_at,
                );
                if !chunk.is_empty() {
                    saw_nonempty_raw_body = true;
                    active_read_deadline = None;
                }

                let decision = upstream_body_limit.take_prefix(chunk.len());
                upstream_limit_exceeded = decision.limit_exceeded;
                let allowed_chunk = chunk.slice(..decision.accepted_prefix_bytes);
                let allowed_chunk = match validate_stream_chunk(
                    allowed_chunk,
                    sse_response_limits.buffer_limit_bytes,
                    &response_visibility,
                ) {
                    Ok(chunk) => chunk,
                    Err(failure) => {
                        let proxy_error = ProxyError::gateway(
                            ProxyErrorCode::UpstreamResponseError,
                            ExecutionStage::UpstreamResponse,
                            failure.response_visibility.current(),
                            None,
                            failure.operator_message,
                        );
                        parser.finish_abnormally();
                        upstream_capture
                            .finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                        finalize_guarded_stream_failure(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &sender,
                            &mut downstream_capture,
                            &evidence_context,
                            &url,
                            status_code,
                            &response_visibility,
                            &mut api_key_request_lease,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                };
                parser
                    .feed_raw(&allowed_chunk)
                    .map(|record| record.map(SseNormalFinishItem::Record))
            }
            Ok(None) => parser.finish_raw(),
            Err(proxy_error) => {
                parser.finish_abnormally();
                upstream_capture.finish_partial(partial_reason_for_proxy_error(&proxy_error));
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                    .await;
                finalize_guarded_stream_failure(
                    &app_state,
                    &cancellation,
                    &coordinator,
                    &sender,
                    &mut downstream_capture,
                    &evidence_context,
                    &url,
                    status_code,
                    &response_visibility,
                    &mut api_key_request_lease,
                    &proxy_error,
                )
                .await;
                return;
            }
        };

        loop {
            let item = match next_item {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(parse_error) => {
                    parser.finish_abnormally();
                    upstream_capture.finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
                    let proxy_error = upstream_stream_error(
                        ProxyErrorCode::UpstreamResponseError,
                        &response_visibility,
                        format!("SSE response parsing failed: {parse_error}"),
                    );
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    finalize_guarded_stream_failure(
                        &app_state,
                        &cancellation,
                        &coordinator,
                        &sender,
                        &mut downstream_capture,
                        &evidence_context,
                        &url,
                        status_code,
                        &response_visibility,
                        &mut api_key_request_lease,
                        &proxy_error,
                    )
                    .await;
                    return;
                }
            };

            let frame = match item {
                SseNormalFinishItem::Record(SseRawRecord { raw, frame }) => {
                    upstream_capture.try_append(raw);
                    frame
                }
                SseNormalFinishItem::Tail(tail) => {
                    debug_assert!(at_eof, "SSE tail is only available at normal EOF");
                    upstream_capture.try_append(tail);
                    next_item = parser.finish_raw();
                    continue;
                }
            };

            if let SseFrame::Event(event) = frame {
                let transform_output = match transformer.transform_event_with_observation(event) {
                    Ok(output) => output,
                    Err(failure) => {
                        parser.finish_abnormally();
                        if transformer.source_termination().is_some()
                            || failure.semantic_unit == TransformSemanticUnit::StreamError
                        {
                            upstream_capture.finish_complete();
                        } else {
                            upstream_capture
                                .finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
                        }
                        let proxy_error = transform_failure_to_proxy_error(
                            &failure,
                            response_visibility.current(),
                        );
                        snapshot_and_record_stream_transform_failure_once(
                            &evidence_context,
                            &transformer,
                            &failure,
                        )
                        .await;
                        sync_stream_usage_to_evidence_context(
                            &evidence_context,
                            &mut transformer,
                            false,
                        )
                        .await;
                        if matches!(
                            transformer.source_termination(),
                            Some(SourceStreamTermination::Failed)
                        ) || failure.semantic_unit == TransformSemanticUnit::StreamError
                        {
                            sync_stream_usage_to_evidence_context(
                                &evidence_context,
                                &mut transformer,
                                true,
                            )
                            .await;
                            evidence_context
                                .lock()
                                .await
                                .evidence
                                .record_upstream_outcome(
                                    crate::schema::enum_def::UpstreamOutcome::Failed,
                                );
                        }
                        finalize_guarded_transform_failure(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &sender,
                            &mut downstream_capture,
                            &evidence_context,
                            &url,
                            status_code,
                            &response_visibility,
                            &mut api_key_request_lease,
                            downstream_protocol,
                            &request_id,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                };
                let meaningful_output_observed = transform_output.value.meaningful_output_observed;
                let transformed_events = transform_output.value.events;
                sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, false)
                    .await;
                let source_termination = transformer.source_termination();
                if let Some(source_termination) = source_termination {
                    sync_stream_usage_to_evidence_context(
                        &evidence_context,
                        &mut transformer,
                        true,
                    )
                    .await;
                    evidence_context
                        .lock()
                        .await
                        .evidence
                        .record_upstream_outcome(match source_termination {
                            SourceStreamTermination::Succeeded => {
                                crate::schema::enum_def::UpstreamOutcome::Succeeded
                            }
                            SourceStreamTermination::Failed => {
                                crate::schema::enum_def::UpstreamOutcome::Failed
                            }
                        });
                }
                if source_termination.is_some() && !upstream_limit_exceeded {
                    upstream_capture.finish_complete();
                }
                let transformed_event_count = transformed_events.len();
                let produced_terminal_event_index = source_termination
                    .is_some()
                    .then(|| transformed_event_count.checked_sub(1))
                    .flatten();
                for (event_index, transformed_event) in transformed_events.into_iter().enumerate() {
                    let downstream_openai_done =
                        is_downstream_openai_done_event(downstream_protocol, &transformed_event);
                    let downstream_event_terminal =
                        is_downstream_terminal_event(downstream_protocol, &transformed_event);
                    downstream_terminal_observed |= downstream_event_terminal;
                    let downstream_done_sentinel = is_sse_done_sentinel(&transformed_event);
                    let transformed_chunk = transformed_event.to_bytes().freeze();
                    let chunk_is_nonempty = !transformed_chunk.is_empty();
                    let downstream_terminal = produced_terminal_event_index == Some(event_index)
                        || downstream_done_sentinel;
                    if !downstream_capture.try_append_event(&transformed_chunk, downstream_terminal)
                    {
                        parser.finish_abnormally();
                        upstream_capture
                            .finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
                        let proxy_error = downstream_body_limit_error(
                            &response_visibility,
                            sse_response_limits.downstream_body_limit_bytes,
                        );
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                        finalize_guarded_stream_failure(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &sender,
                            &mut downstream_capture,
                            &evidence_context,
                            &url,
                            status_code,
                            &response_visibility,
                            &mut api_key_request_lease,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                    let delivery = if downstream_terminal {
                        send_terminal_body_event(
                            &sender,
                            transformed_chunk,
                            &cancellation,
                            &coordinator,
                        )
                        .await
                    } else {
                        send_body_frame(&sender, Ok(transformed_chunk), &cancellation, &coordinator)
                            .await
                    };
                    if let Err(delivery_error) = delivery {
                        let partial_reason = partial_reason_for_delivery_error(delivery_error);
                        upstream_capture.finish_partial(partial_reason);
                        downstream_capture.finish_partial(partial_reason);
                        let proxy_error = match delivery_error {
                            FrameDeliveryError::ClientCancelled
                            | FrameDeliveryError::DownstreamDropped => {
                                snapshot_and_record_stream_transform_summary_once(
                                    &evidence_context,
                                    &transformer,
                                )
                                .await;
                                cancellation.cancel_now(
                                    "downstream stopped consuming the guarded stream body",
                                );
                                return;
                            }
                            FrameDeliveryError::Timeout { phase } => ProxyError::upstream_timeout(
                                phase,
                                ExecutionStage::DownstreamSend,
                                response_visibility.current(),
                                format!("guarded stream body exceeded the {phase:?} timeout"),
                            ),
                        };
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                        coordinator.try_terminate_error(&proxy_error);
                        finalize_streaming_error_and_release(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &evidence_context,
                            &url,
                            status_code,
                            &mut api_key_request_lease,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                    if chunk_is_nonempty {
                        let delivered_at = tokio::time::Instant::now();
                        let delivered_wall_clock_ms = Utc::now().timestamp_millis();
                        cancellation
                            .timing()
                            .mark_first_response_body(delivered_wall_clock_ms, delivered_at);
                        if meaningful_output_observed {
                            cancellation
                                .timing()
                                .mark_first_token(delivered_wall_clock_ms, delivered_at);
                        }
                    }
                    if downstream_openai_done && !upstream_limit_exceeded {
                        upstream_capture.finish_complete();
                        downstream_capture.finish_complete();
                        finalize_guarded_stream_success(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &evidence_context,
                            transformer,
                            &url,
                            status_code,
                            &model_str,
                            &mut api_key_request_lease,
                        )
                        .await;
                        return;
                    }
                }
                if !upstream_limit_exceeded {
                    match source_termination {
                        Some(SourceStreamTermination::Succeeded) => {
                            if downstream_terminal_observed {
                                downstream_capture.finish_complete();
                            } else {
                                downstream_capture
                                    .finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
                            }
                            finalize_guarded_stream_success(
                                &app_state,
                                &cancellation,
                                &coordinator,
                                &evidence_context,
                                transformer,
                                &url,
                                status_code,
                                &model_str,
                                &mut api_key_request_lease,
                            )
                            .await;
                            return;
                        }
                        Some(SourceStreamTermination::Failed) => {
                            if downstream_terminal_observed {
                                downstream_capture.finish_complete();
                            } else {
                                downstream_capture
                                    .finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
                            }
                            let proxy_error = upstream_stream_error(
                                ProxyErrorCode::UpstreamResponseError,
                                &response_visibility,
                                "Upstream stream reported an application failure",
                            );
                            snapshot_and_record_stream_transform_summary_once(
                                &evidence_context,
                                &transformer,
                            )
                            .await;
                            sync_stream_usage_to_evidence_context(
                                &evidence_context,
                                &mut transformer,
                                true,
                            )
                            .await;
                            evidence_context
                                .lock()
                                .await
                                .evidence
                                .record_upstream_outcome(
                                    crate::schema::enum_def::UpstreamOutcome::Failed,
                                );
                            coordinator.try_terminate_error(&proxy_error);
                            finalize_streaming_error_and_release(
                                &app_state,
                                &cancellation,
                                &coordinator,
                                &evidence_context,
                                &url,
                                status_code,
                                &mut api_key_request_lease,
                                &proxy_error,
                            )
                            .await;
                            return;
                        }
                        None => {}
                    }
                }
            }

            next_item = if at_eof {
                parser.finish_raw()
            } else {
                parser
                    .feed_raw(&[])
                    .map(|record| record.map(SseNormalFinishItem::Record))
            };
        }
        if upstream_limit_exceeded {
            parser.finish_abnormally();
            upstream_capture.finish_partial(ArtifactPartialReasonV4::BodyLimitExceeded);
            let proxy_error = upstream_stream_error(
                ProxyErrorCode::UpstreamResponseError,
                &response_visibility,
                format!(
                    "SSE upstream application body exceeded {} bytes",
                    sse_response_limits.upstream_body_limit_bytes
                ),
            );
            snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                .await;
            finalize_guarded_stream_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                &mut api_key_request_lease,
                &proxy_error,
            )
            .await;
            return;
        }
        if at_eof {
            upstream_capture.finish_complete();
            break;
        }
    }

    if cancellation.is_cancelled() {
        downstream_capture.finish_partial(ArtifactPartialReasonV4::ClientCancelled);
        snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
        return;
    }
    if let Err(failure) = transformer.validate_source_termination() {
        sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, false).await;
        let proxy_error = transform_failure_to_proxy_error(&failure, response_visibility.current());
        snapshot_and_record_stream_transform_failure_once(
            &evidence_context,
            &transformer,
            &failure,
        )
        .await;
        finalize_guarded_transform_failure(
            &app_state,
            &cancellation,
            &coordinator,
            &sender,
            &mut downstream_capture,
            &evidence_context,
            &url,
            status_code,
            &response_visibility,
            &mut api_key_request_lease,
            downstream_protocol,
            &request_id,
            &proxy_error,
        )
        .await;
        return;
    }
    sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, true).await;
    evidence_context
        .lock()
        .await
        .evidence
        .record_upstream_outcome(crate::schema::enum_def::UpstreamOutcome::Succeeded);
    let eof_events = match transformer.finalize_source_eof_events() {
        Ok(success) => success.value,
        Err(failure) => {
            let proxy_error =
                transform_failure_to_proxy_error(&failure, response_visibility.current());
            snapshot_and_record_stream_transform_failure_once(
                &evidence_context,
                &transformer,
                &failure,
            )
            .await;
            finalize_guarded_transform_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                &mut api_key_request_lease,
                downstream_protocol,
                &request_id,
                &proxy_error,
            )
            .await;
            return;
        }
    };
    let eof_emitted_openai_done = eof_events
        .iter()
        .any(|event| is_downstream_openai_done_event(downstream_protocol, event));
    for event in eof_events {
        downstream_terminal_observed |= is_downstream_terminal_event(downstream_protocol, &event);
        let downstream_terminal = is_sse_done_sentinel(&event);
        let event_bytes = event.to_bytes().freeze();
        if !downstream_capture.try_append_event(&event_bytes, downstream_terminal) {
            let proxy_error = downstream_body_limit_error(
                &response_visibility,
                sse_response_limits.downstream_body_limit_bytes,
            );
            snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                .await;
            finalize_guarded_stream_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                &mut api_key_request_lease,
                &proxy_error,
            )
            .await;
            return;
        }
        let delivery = if downstream_terminal {
            send_terminal_body_event(&sender, event_bytes, &cancellation, &coordinator).await
        } else {
            send_body_frame(&sender, Ok(event_bytes), &cancellation, &coordinator).await
        };
        if let Err(delivery_error) = delivery {
            downstream_capture.finish_partial(partial_reason_for_delivery_error(delivery_error));
            match delivery_error {
                FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped => {
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    cancellation.cancel_now("downstream stopped consuming the guarded stream body");
                }
                FrameDeliveryError::Timeout { phase } => {
                    let proxy_error = ProxyError::upstream_timeout(
                        phase,
                        ExecutionStage::DownstreamSend,
                        response_visibility.current(),
                        format!("guarded stream body exceeded the {phase:?} timeout"),
                    );
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    coordinator.try_terminate_error(&proxy_error);
                    finalize_streaming_error_and_release(
                        &app_state,
                        &cancellation,
                        &coordinator,
                        &evidence_context,
                        &url,
                        status_code,
                        &mut api_key_request_lease,
                        &proxy_error,
                    )
                    .await;
                }
            }
            return;
        }
    }
    if downstream_protocol == DownstreamProtocol::Openai
        && upstream_protocol == UpstreamProtocol::Gemini
        && !eof_emitted_openai_done
    {
        crate::debug_event!(
            "proxy.stream_done_synthesized",
            request_id = &request_id,
            log_id = log_id,
            downstream_protocol = format!("{downstream_protocol:?}"),
            upstream_protocol = format!("{upstream_protocol:?}"),
        );
        let done = Bytes::from_static(b"data: [DONE]\n\n");
        downstream_terminal_observed = true;
        if !downstream_capture.try_append_event(&done, true) {
            let proxy_error = downstream_body_limit_error(
                &response_visibility,
                sse_response_limits.downstream_body_limit_bytes,
            );
            snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                .await;
            finalize_guarded_stream_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                &mut api_key_request_lease,
                &proxy_error,
            )
            .await;
            return;
        }
        let delivery = send_terminal_body_event(&sender, done, &cancellation, &coordinator).await;
        if let Err(delivery_error) = delivery {
            downstream_capture.finish_partial(partial_reason_for_delivery_error(delivery_error));
            match delivery_error {
                FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped => {
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    cancellation.cancel_now("downstream stopped consuming the guarded stream body");
                }
                FrameDeliveryError::Timeout { phase } => {
                    let proxy_error = ProxyError::upstream_timeout(
                        phase,
                        ExecutionStage::DownstreamSend,
                        response_visibility.current(),
                        format!("guarded stream body exceeded the {phase:?} timeout"),
                    );
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    coordinator.try_terminate_error(&proxy_error);
                    finalize_streaming_error_and_release(
                        &app_state,
                        &cancellation,
                        &coordinator,
                        &evidence_context,
                        &url,
                        status_code,
                        &mut api_key_request_lease,
                        &proxy_error,
                    )
                    .await;
                }
            }
            return;
        }
    }
    if downstream_terminal_observed {
        downstream_capture.finish_complete();
    } else {
        downstream_capture.finish_partial(ArtifactPartialReasonV4::ExecutionInterrupted);
    }
    finalize_guarded_stream_success(
        &app_state,
        &cancellation,
        &coordinator,
        &evidence_context,
        transformer,
        &url,
        status_code,
        &model_str,
        &mut api_key_request_lease,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_streaming_response_guarded(
    app_state: &Arc<AppState>,
    cancellation: ProxyCancellationContext,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    model_str: String,
    response: reqwest::Response,
    url: &str,
    api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    reported_cost_profile: ReportedCostProfile,
    proxy_timeouts: ProxyTimeoutConfig,
    sse_response_limits: SseResponseConfig,
    response_visibility: ResponseVisibilityTracker,
) -> Result<Response<Body>, ProxyError> {
    let status_code = response.status();
    let response_headers = response.headers().clone();
    let (request_id, log_id) = {
        let context = evidence_context.lock().await;
        (context.request_id.clone(), context.id)
    };
    if let Err(proxy_error) = validate_sse_content_encoding(&response_headers, &response_visibility)
    {
        cancellation.try_terminate_error(&proxy_error);
        crate::logging::log_proxy_error_event(
            "proxy.stream_header_rejected",
            Some(request_id.as_str()),
            Some(log_id),
            &proxy_error,
        );
        let mut context = evidence_context.lock().await;
        finalize_streaming_evidence_context(
            &mut context,
            url,
            status_code,
            Utc::now().timestamp_millis(),
            RequestEvidenceStatus::Error,
            None,
        );
        drop(context);
        let mut lease = api_key_request_lease;
        lease.release().await;
        return Err(proxy_error);
    }

    let pending_captures = start_streaming_response_captures(
        app_state.artifact_writer.as_ref(),
        &request_id,
        Utc::now().timestamp_millis().max(0),
    );

    let coordinator = cancellation.coordinator();
    let (sender, receiver) = mpsc::channel(BODY_FRAME_CHANNEL_CAPACITY);
    let (response_committed_sender, response_committed_receiver) = oneshot::channel();
    let (worker_completed_sender, worker_completed_receiver) = oneshot::channel();
    let worker = app_state
        .infra
        .spawn_background_task(run_guarded_stream_worker(
            Arc::clone(app_state),
            cancellation.clone(),
            coordinator.clone(),
            evidence_context.clone(),
            model_str,
            response,
            url.to_string(),
            status_code,
            api_key_request_lease.with_coordinator(coordinator.clone()),
            downstream_protocol,
            upstream_protocol,
            reported_cost_profile,
            proxy_timeouts,
            sse_response_limits,
            response_visibility.clone(),
            response_committed_receiver,
            sender,
            request_id,
            log_id,
            worker_completed_sender,
        ));
    let body = guarded_body(GuardedBodyStream::new(
        Arc::clone(app_state),
        cancellation,
        coordinator,
        receiver,
        worker,
        Arc::clone(&evidence_context),
        url.to_string(),
        status_code,
        response_visibility.clone(),
        format!("Client disconnected while receiving streaming response for log_id {log_id}."),
        worker_completed_receiver,
    ));
    match build_response_builder(status_code, &response_headers).body(body) {
        Ok(response) => {
            let evidence = evidence_context.lock().await.evidence.clone();
            if !commit_streaming_response_headers(
                &evidence,
                response.status(),
                &response_visibility,
                pending_captures,
                |sessions| {
                    if let Err(sessions) = response_committed_sender.send(sessions) {
                        sessions.abort();
                    }
                },
            ) {
                return Err(downstream_response_build_error(
                    &response_visibility,
                    format!(
                        "Failed to commit streaming response evidence before releasing worker for log_id {log_id}"
                    ),
                ));
            }
            Ok(response)
        }
        Err(error) => {
            pending_captures.abort();
            Err(downstream_response_build_error(
                &response_visibility,
                format!("Failed to build client response for log_id {log_id}: {error}"),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, sync::Arc, time::Duration};

    use axum::body::Bytes;
    use axum::http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_ENCODING};

    use super::{
        aggregate_stream_transform_failure, commit_streaming_response_headers,
        downstream_response_build_error, encode_guarded_transform_terminal,
        start_streaming_response_captures, upstream_stream_error, validate_sse_content_encoding,
        validate_stream_chunk,
    };
    use crate::config::RequestArtifactConfig;
    use crate::database::{TestDatabase, request_record::RequestRecordRepository};
    use crate::proxy::request_context::RequestId;
    use crate::proxy::{
        ExecutionStage, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
    };
    use crate::schema::enum_def::{
        ActualResponseMode, DownstreamProtocol, RequestOperation, RequestStreamMode,
        UpstreamProtocol,
    };
    use crate::service::{
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactFailureCodeV4,
            ArtifactPlaintextReservation, ArtifactStore, ArtifactWriter,
            local::{LocalArtifactRoot, LocalArtifactRootPolicy},
        },
        request_evidence::{
            ApiKeySnapshot, DiagnosticDetailV3, EvidenceWriter, RequestEvidenceFinish,
            RequestEvidenceHandle, RequestEvidenceStart, TransformSegmentV3, normalize_url,
            project_transform_segment,
        },
        transform::{
            FatalStreamEncodeError, StreamTransformer, TransformOutcomeKind, TransformReasonCode,
        },
    };
    use crate::utils::sse::SseEvent;
    use tokio::time::Instant;

    struct DefaultStreamArtifactStore;

    impl ArtifactStore for DefaultStreamArtifactStore {
        fn try_reserve_plaintext(
            &self,
            _plaintext_bytes: usize,
        ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV4> {
            Err(ArtifactFailureCodeV4::WriterUnavailable)
        }

        fn capture(&self, _request: ArtifactCaptureRequestV4) -> ArtifactCaptureHandle {
            unreachable!("stream commit test does not use finite capture")
        }

        fn capture_with_plaintext_reservation(
            &self,
            _request: ArtifactCaptureRequestV4,
            _reservation: ArtifactPlaintextReservation,
        ) -> ArtifactCaptureHandle {
            unreachable!("stream commit test does not use finite capture")
        }
    }

    #[tokio::test]
    async fn streaming_facts_are_committed_before_the_worker_is_released() {
        let database =
            TestDatabase::new_sqlite_default("stream-response-commit-order.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = RequestId::new();
        let evidence = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            RequestEvidenceStart {
                request_id: request_id.as_str().to_string(),
                client_request_id: None,
                api_key: ApiKeySnapshot {
                    id: 1,
                    name: "test key".to_string(),
                    key_prefix: "cyde".to_string(),
                    key_last4: "last".to_string(),
                },
                client_ip: Some("127.0.0.1".to_string()),
                operation: RequestOperation::ModelsList,
                downstream_protocol: DownstreamProtocol::Openai,
                stream_mode: RequestStreamMode::NonStreaming,
                downstream_method: "GET".to_string(),
                downstream_request_url: normalize_url("/ai/openai/v1/models"),
                received_at: 1_700_000_000_000,
                received_instant: std::time::Instant::now(),
            },
        )
        .expect("stream evidence should construct");
        let visibility = ResponseVisibilityTracker::new();
        let conflicting_release_write = Cell::new(None);
        let pending =
            start_streaming_response_captures(&DefaultStreamArtifactStore, &request_id, 1);

        assert!(commit_streaming_response_headers(
            &evidence,
            StatusCode::OK,
            &visibility,
            pending,
            |sessions| {
                assert!(evidence.has_artifact_capture_for_test(
                    crate::service::artifact::ArtifactKindV4::UpstreamResponse
                ));
                assert!(evidence.has_artifact_capture_for_test(
                    crate::service::artifact::ArtifactKindV4::DownstreamResponse
                ));
                conflicting_release_write.set(Some(
                    evidence.record_actual_response(ActualResponseMode::NotFormed, None),
                ));
                sessions.abort();
            },
        ));

        assert_eq!(conflicting_release_write.get(), Some(false));
        assert!(evidence.record_actual_response(ActualResponseMode::Streaming, Some(200)));
        assert_eq!(visibility.current(), ResponseVisibility::HeadersCommitted);
        assert_eq!(
            evidence
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        writer.flush().await.unwrap();
        let record = RequestRecordRepository::get_by_request_id(&database, request_id.as_str())
            .await
            .expect("atomic streaming response facts should persist");
        assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
        assert_eq!(record.downstream_http_status, Some(200));
        let artifacts =
            RequestRecordRepository::get_artifacts_by_request_id(&database, request_id.as_str())
                .await
                .unwrap();
        assert_eq!(artifacts.len(), 2);
        for (artifact, kind) in artifacts.into_iter().zip([
            crate::service::artifact::ArtifactKindV4::UpstreamResponse,
            crate::service::artifact::ArtifactKindV4::DownstreamResponse,
        ]) {
            assert_eq!(artifact.initial_manifest.artifact_kind(), kind);
            assert_eq!(
                artifact.initial_manifest.failure_code(),
                Some(ArtifactFailureCodeV4::WriterUnavailable)
            );
        }
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn builder_and_atomic_commit_failures_abort_unregistered_stream_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let root = Arc::new(
            LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
                temp.path().join("artifacts"),
                temp.path().join("data"),
                temp.path().join("config"),
                temp.path().join("db"),
                temp.path().join("repo"),
                None,
            ))
            .unwrap(),
        );
        let artifact_writer = Arc::new(
            ArtifactWriter::start(
                root,
                RequestArtifactConfig {
                    backend: crate::config::RequestArtifactBackendConfig::Local(
                        crate::config::RequestArtifactLocalBackendConfig {
                            min_free_bytes: 1,
                            min_free_percent: 1,
                            ..Default::default()
                        },
                    ),
                    queue_capacity: 8,
                    worker_concurrency: 1,
                    completion_timeout_seconds: 30,
                    shutdown_drain_timeout_seconds: 30,
                    ..RequestArtifactConfig::default()
                },
            )
            .await,
        );

        let builder_failure_id = RequestId::new();
        start_streaming_response_captures(artifact_writer.as_ref(), &builder_failure_id, 1).abort();

        let database =
            TestDatabase::new_sqlite_default("stream-response-commit-reject-cleanup.sqlite").await;
        let evidence_writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let commit_failure_id = RequestId::new();
        let evidence = RequestEvidenceHandle::try_new(
            Arc::clone(&evidence_writer),
            RequestEvidenceStart {
                request_id: commit_failure_id.as_str().to_string(),
                client_request_id: None,
                api_key: ApiKeySnapshot {
                    id: 1,
                    name: "test key".to_string(),
                    key_prefix: "cyde".to_string(),
                    key_last4: "last".to_string(),
                },
                client_ip: Some("127.0.0.1".to_string()),
                operation: RequestOperation::Generation,
                downstream_protocol: DownstreamProtocol::Openai,
                stream_mode: RequestStreamMode::Streaming,
                downstream_method: "POST".to_string(),
                downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
                received_at: 1_700_000_000_000,
                received_instant: std::time::Instant::now(),
            },
        )
        .unwrap();
        assert!(evidence.record_actual_response(ActualResponseMode::NotFormed, None));
        let visibility = ResponseVisibilityTracker::new();
        let released = Cell::new(false);
        let pending =
            start_streaming_response_captures(artifact_writer.as_ref(), &commit_failure_id, 2);
        assert!(!commit_streaming_response_headers(
            &evidence,
            StatusCode::OK,
            &visibility,
            pending,
            |sessions| {
                released.set(true);
                sessions.abort();
            },
        ));
        assert!(!released.get());
        assert_eq!(visibility.current(), ResponseVisibility::NotVisible);
        assert!(!evidence.has_artifact_capture_for_test(
            crate::service::artifact::ArtifactKindV4::UpstreamResponse
        ));
        assert!(!evidence.has_artifact_capture_for_test(
            crate::service::artifact::ArtifactKindV4::DownstreamResponse
        ));

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let snapshot = artifact_writer.runtime_snapshot();
                if snapshot.active_stream_sessions == 0
                    && snapshot.queue_depth == 0
                    && snapshot.stream_disk_reserved_bytes == 0
                {
                    assert_eq!(snapshot.stream_failed_total, 4);
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("aborted unregistered stream sessions must release all resources");

        artifact_writer.close_and_drain().await;
        evidence_writer.close_and_drain().await;
    }

    #[test]
    fn terminal_encoder_failure_remains_an_explicit_body_error_fallback_signal() {
        let error = crate::proxy::ProxyError::gateway(
            ProxyErrorCode::ProtocolTransformError,
            ExecutionStage::Transform,
            ResponseVisibility::HeadersCommitted,
            None,
            "private transform detail",
        );
        let result = encode_guarded_transform_terminal(
            DownstreamProtocol::Responses,
            "invalid\nrequest-id",
            &error,
        );
        assert_eq!(
            result.unwrap_err(),
            FatalStreamEncodeError::InvalidRequestIdentity
        );
    }

    #[test]
    fn upstream_stream_facts_capture_visibility_before_and_after_first_body_chunk() {
        let tracker = ResponseVisibilityTracker::new();
        tracker.advance_to(ResponseVisibility::HeadersCommitted);

        let before_first_chunk = upstream_stream_error(
            ProxyErrorCode::UpstreamTimeoutError,
            &tracker,
            "first chunk timeout",
        );
        assert_eq!(before_first_chunk.stage(), ExecutionStage::UpstreamResponse);
        assert_eq!(
            before_first_chunk.status_code(),
            StatusCode::GATEWAY_TIMEOUT
        );
        assert_eq!(
            before_first_chunk.response_visibility(),
            ResponseVisibility::HeadersCommitted
        );

        tracker.advance_to(ResponseVisibility::BodyStarted);
        let after_first_chunk = upstream_stream_error(
            ProxyErrorCode::UpstreamResponseError,
            &tracker,
            "stream interrupted",
        );
        assert_eq!(after_first_chunk.stage(), ExecutionStage::UpstreamResponse);
        assert_eq!(after_first_chunk.status_code(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            after_first_chunk.response_visibility(),
            ResponseVisibility::BodyStarted
        );
    }

    #[test]
    fn response_builder_failure_remains_not_visible() {
        let tracker = ResponseVisibilityTracker::new();
        let error = downstream_response_build_error(&tracker, "response builder failed");

        assert_eq!(error.code(), ProxyErrorCode::DownstreamSendError);
        assert_eq!(error.stage(), ExecutionStage::DownstreamSend);
        assert_eq!(error.response_visibility(), ResponseVisibility::NotVisible);
        assert!(error.upstream_error().is_none());
    }

    #[test]
    fn source_meaningful_fact_sets_transport_ttft_once_before_downstream_encoding() {
        let mut transformer =
            StreamTransformer::new(UpstreamProtocol::Openai, DownstreamProtocol::Anthropic);
        let timing = crate::proxy::runtime::transport::timing::TransportTimingState::default();
        let base = Instant::now();
        assert!(timing.mark_upstream_request_sent(1_000, base));

        let role = transformer
            .transform_event_with_observation(SseEvent {
                data:
                    "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"}}]}"
                        .to_string(),
                ..Default::default()
            })
            .expect("role observation transform must succeed");
        assert!(!role.value.meaningful_output_observed);
        let content = transformer.transform_event_with_observation(SseEvent {
            data: "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}".to_string(),
            ..Default::default()
        }).expect("content observation transform must succeed");
        assert!(content.value.meaningful_output_observed);
        assert!(timing.mark_first_token(1_120, base + std::time::Duration::from_millis(120)));
        assert!(!timing.mark_first_token(1_130, base + std::time::Duration::from_millis(130)));
        assert_eq!(timing.snapshot().first_token_at, Some(1_120));
        assert_eq!(timing.time_to_first_token_ms(), Some(120));
    }

    #[test]
    fn terminal_failure_snapshot_adds_missing_control_once_and_never_double_counts_absorbed_control()
     {
        let empty = StreamTransformer::new(UpstreamProtocol::Responses, DownstreamProtocol::Openai);
        let validation_failure = empty
            .validate_source_termination()
            .expect_err("empty Responses stream must fail terminal validation");
        let aggregate = aggregate_stream_transform_failure(&empty, &validation_failure);
        assert_eq!(aggregate.summary.total_fact_count, 1);
        assert_eq!(
            aggregate
                .summary
                .outcome_counts
                .get(&TransformOutcomeKind::FatalError),
            Some(&1)
        );
        assert_eq!(
            aggregate.reason_code,
            TransformReasonCode::IllegalUpstreamTerminal
        );
        assert!(
            project_transform_segment(
                TransformSegmentV3::StreamResponse,
                false,
                &aggregate.summary,
                Some(&aggregate),
            )
            .expect("generated terminal failure should project")
            .iter()
            .any(|detail| matches!(detail, DiagnosticDetailV3::TransformIssueGrouped(_)))
        );

        let mut absorbed =
            StreamTransformer::new(UpstreamProtocol::Openai, DownstreamProtocol::Anthropic);
        let failure = absorbed
            .transform_event(SseEvent {
                data: "{not-json}".to_string(),
                ..Default::default()
            })
            .expect_err("malformed cross-wire frame must fail");
        let before = absorbed.diagnostics_snapshot();
        let aggregate = aggregate_stream_transform_failure(&absorbed, &failure);
        assert_eq!(aggregate.summary.total_fact_count, before.total_fact_count);
        assert_eq!(
            aggregate
                .summary
                .outcome_counts
                .get(&TransformOutcomeKind::FatalError),
            Some(&1)
        );
    }

    #[test]
    fn late_stream_control_fact_survives_internal_fact_limit_without_recount() {
        let mut transformer =
            StreamTransformer::new(UpstreamProtocol::Openai, DownstreamProtocol::Anthropic);
        for _ in 0..40 {
            transformer
                .transform_event(SseEvent::default())
                .expect("empty frames should remain benign");
        }
        let failure = transformer
            .transform_event(SseEvent {
                data: "{late-control-not-json}".to_string(),
                ..Default::default()
            })
            .expect_err("late malformed frame must fail");
        let before = transformer.diagnostics_snapshot();
        assert_eq!(before.total_fact_count, 41);
        assert_eq!(before.facts.len(), 32);

        let aggregate = aggregate_stream_transform_failure(&transformer, &failure);
        assert_eq!(aggregate.summary.total_fact_count, 41);
        assert_eq!(
            aggregate
                .summary
                .outcome_counts
                .get(&TransformOutcomeKind::FatalError),
            Some(&1)
        );
        let details = project_transform_segment(
            TransformSegmentV3::StreamResponse,
            false,
            &aggregate.summary,
            Some(&aggregate),
        )
        .expect("late control fact should remain projectable");
        assert_eq!(details.len(), 2, "frame count must not determine row count");
        assert!(details.iter().any(|detail| matches!(
            detail,
            DiagnosticDetailV3::TransformIssueGrouped(issue)
                if issue.failure_origin == Some(aggregate.origin)
        )));
    }

    #[test]
    fn sse_content_encoding_accepts_only_absent_or_identity_before_commit() {
        let tracker = ResponseVisibilityTracker::new();
        let absent = HeaderMap::new();
        assert!(validate_sse_content_encoding(&absent, &tracker).is_ok());

        let mut identity = HeaderMap::new();
        identity.insert(CONTENT_ENCODING, HeaderValue::from_static("IDENTITY"));
        assert!(validate_sse_content_encoding(&identity, &tracker).is_ok());

        for value in ["gzip", "br", "gzip, identity", ""] {
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_ENCODING, HeaderValue::from_str(value).unwrap());
            let error = validate_sse_content_encoding(&headers, &tracker).unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::UpstreamResponseError);
            assert_eq!(error.stage(), ExecutionStage::UpstreamResponse);
            assert_eq!(error.response_visibility(), ResponseVisibility::NotVisible);
            assert!(error.upstream_error().is_none());
        }
    }

    #[test]
    fn stream_chunk_limit_is_checked_before_channel_enqueue() {
        let tracker = ResponseVisibilityTracker::new();
        tracker.advance_to(ResponseVisibility::HeadersCommitted);

        let Ok(exact) = validate_stream_chunk(Bytes::from(vec![b'x'; 1_024]), 1_024, &tracker)
        else {
            panic!("exact chunk limit should pass");
        };
        assert_eq!(exact.len(), 1_024);

        let error = validate_stream_chunk(Bytes::from(vec![b'x'; 1_025]), 1_024, &tracker)
            .expect_err("chunk over the retained-buffer limit should fail before enqueue");
        assert_eq!(
            error.operator_message,
            "SSE response chunk exceeded 1024 bytes (observed at least 1025)"
        );
        assert_eq!(
            error.response_visibility.current(),
            ResponseVisibility::HeadersCommitted
        );
    }
}
