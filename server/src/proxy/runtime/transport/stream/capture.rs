use super::*;

pub(super) struct StreamingResponseArtifactSessions {
    pub(super) upstream_response: ArtifactStreamSession,
    pub(super) downstream_response: ArtifactStreamSession,
}

impl StreamingResponseArtifactSessions {
    pub(super) fn abort(self) {
        self.upstream_response.abort();
        self.downstream_response.abort();
    }
}

pub(super) struct PendingStreamingResponseCaptures {
    sessions: StreamingResponseArtifactSessions,
    upstream_response_handle: crate::service::artifact::ArtifactCaptureHandle,
    downstream_response_handle: crate::service::artifact::ArtifactCaptureHandle,
}

impl PendingStreamingResponseCaptures {
    pub(super) fn abort(self) {
        self.sessions.abort();
    }
}

pub(super) struct StreamResponseArtifactCapture {
    session: Option<ArtifactStreamSession>,
    accepting_units: bool,
}

impl StreamResponseArtifactCapture {
    pub(super) fn new(session: ArtifactStreamSession) -> Self {
        Self {
            session: Some(session),
            accepting_units: true,
        }
    }

    pub(super) fn try_append(&mut self, unit: Bytes) {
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

    pub(super) fn finish_complete(&mut self) {
        self.finish(ArtifactStreamFinalOutcomeV4::Complete);
    }

    pub(super) fn finish_partial(&mut self, reason: ArtifactPartialReasonV4) {
        self.finish(ArtifactStreamFinalOutcomeV4::Partial(reason));
    }

    pub(super) fn finish(&mut self, outcome: ArtifactStreamFinalOutcomeV4) {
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

pub(super) struct DownstreamResponseArtifactCapture {
    capture: StreamResponseArtifactCapture,
    body_limit: SseBodyLimitCounter,
}

impl DownstreamResponseArtifactCapture {
    pub(super) fn new(session: ArtifactStreamSession, body_limit_bytes: usize) -> Self {
        Self {
            capture: StreamResponseArtifactCapture::new(session),
            body_limit: SseBodyLimitCounter::new(body_limit_bytes),
        }
    }

    pub(super) fn try_append_event(&mut self, bytes: &Bytes, terminal: bool) -> bool {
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

    pub(super) fn finish_complete(&mut self) {
        self.capture.finish_complete();
    }

    pub(super) fn finish_partial(&mut self, reason: ArtifactPartialReasonV4) {
        self.capture.finish_partial(reason);
    }
}

pub(super) fn partial_reason_for_proxy_error(error: &ProxyError) -> ArtifactPartialReasonV4 {
    match error.code() {
        ProxyErrorCode::ClientCancelledError => ArtifactPartialReasonV4::ClientCancelled,
        ProxyErrorCode::GatewayShutdownError => ArtifactPartialReasonV4::ShutdownInterrupted,
        ProxyErrorCode::UpstreamTimeoutError => ArtifactPartialReasonV4::Timeout,
        _ => ArtifactPartialReasonV4::ExecutionInterrupted,
    }
}

pub(super) fn partial_reason_for_delivery_error(
    error: FrameDeliveryError,
) -> ArtifactPartialReasonV4 {
    match error {
        FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped => {
            ArtifactPartialReasonV4::ClientCancelled
        }
        FrameDeliveryError::GatewayShutdown => ArtifactPartialReasonV4::ShutdownInterrupted,
        FrameDeliveryError::Timeout { .. } => ArtifactPartialReasonV4::Timeout,
    }
}

pub(super) fn partial_reason_for_termination(
    cause: ProxyTerminationCause,
) -> ArtifactPartialReasonV4 {
    match cause {
        ProxyTerminationCause::ClientCancelled => ArtifactPartialReasonV4::ClientCancelled,
        ProxyTerminationCause::GatewayShutdown => ArtifactPartialReasonV4::ShutdownInterrupted,
        ProxyTerminationCause::Timeout { .. } => ArtifactPartialReasonV4::Timeout,
        ProxyTerminationCause::UpstreamError
        | ProxyTerminationCause::DownstreamError
        | ProxyTerminationCause::Success => ArtifactPartialReasonV4::ExecutionInterrupted,
    }
}

pub(super) fn start_streaming_response_captures(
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

pub(super) fn commit_streaming_response_headers(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_terminal_causes_map_to_closed_artifact_reasons() {
        let client_error = ProxyError::gateway(
            ProxyErrorCode::ClientCancelledError,
            ExecutionStage::DownstreamSend,
            ResponseVisibility::BodyStarted,
            None,
            "client disconnected",
        );
        let shutdown_error = ProxyError::gateway_shutdown(
            ExecutionStage::DownstreamSend,
            ResponseVisibility::BodyStarted,
        );
        let timeout_error = ProxyError::upstream_timeout(
            TimeoutPhase::Total,
            ExecutionStage::DownstreamSend,
            ResponseVisibility::BodyStarted,
            "total timeout",
        );
        assert_eq!(
            partial_reason_for_proxy_error(&client_error),
            ArtifactPartialReasonV4::ClientCancelled
        );
        assert_eq!(
            partial_reason_for_proxy_error(&shutdown_error),
            ArtifactPartialReasonV4::ShutdownInterrupted
        );
        assert_eq!(
            partial_reason_for_proxy_error(&timeout_error),
            ArtifactPartialReasonV4::Timeout
        );

        for (error, expected) in [
            (
                FrameDeliveryError::ClientCancelled,
                ArtifactPartialReasonV4::ClientCancelled,
            ),
            (
                FrameDeliveryError::GatewayShutdown,
                ArtifactPartialReasonV4::ShutdownInterrupted,
            ),
            (
                FrameDeliveryError::Timeout {
                    phase: TimeoutPhase::Total,
                },
                ArtifactPartialReasonV4::Timeout,
            ),
            (
                FrameDeliveryError::DownstreamDropped,
                ArtifactPartialReasonV4::ClientCancelled,
            ),
        ] {
            assert_eq!(partial_reason_for_delivery_error(error), expected);
        }

        for (cause, expected) in [
            (
                ProxyTerminationCause::ClientCancelled,
                ArtifactPartialReasonV4::ClientCancelled,
            ),
            (
                ProxyTerminationCause::GatewayShutdown,
                ArtifactPartialReasonV4::ShutdownInterrupted,
            ),
            (
                ProxyTerminationCause::Timeout {
                    phase: TimeoutPhase::Total,
                },
                ArtifactPartialReasonV4::Timeout,
            ),
            (
                ProxyTerminationCause::DownstreamError,
                ArtifactPartialReasonV4::ExecutionInterrupted,
            ),
        ] {
            assert_eq!(partial_reason_for_termination(cause), expected);
        }
    }
}
