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

    pub(super) async fn append_when_available(
        &mut self,
        unit: Bytes,
        cancellation: &ProxyCancellationContext,
        visibility: &ResponseVisibilityTracker,
    ) -> Result<(), ProxyError> {
        if !self.accepting_units {
            return Ok(());
        }
        let Some(session) = self.session.as_mut() else {
            return Ok(());
        };
        let deadline = cancellation
            .total_deadline()
            .expect("stream capture requires the request total deadline");
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(cancellation.cancellation_error_now(
                ExecutionStage::UpstreamResponse,
                visibility.current(),
            )),
            () = tokio::time::sleep_until(deadline) => Err(ProxyError::upstream_timeout(
                TimeoutPhase::Total,
                ExecutionStage::UpstreamResponse,
                visibility.current(),
                "stream artifact admission exceeded the request total timeout",
            )),
            result = session.append_when_available(unit) => Ok(result),
        };
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                // Dropping an unadmitted append leaves the accepted sequence
                // intact. Its terminal command keeps ownership through drain.
                self.finish_partial(partial_reason_for_proxy_error(&error));
                return Err(error);
            }
        };
        if result.is_err() {
            // The session retains the first capture-local reason and can still
            // finalize the already accepted atomic prefix. Proxy execution and
            // the independent hard-limit counter continue.
            self.accepting_units = false;
        }
        Ok(())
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

    pub(super) async fn append_event_when_available(
        &mut self,
        bytes: &Bytes,
        terminal: bool,
        cancellation: &ProxyCancellationContext,
        visibility: &ResponseVisibilityTracker,
    ) -> Result<(), ProxyError> {
        if !self.body_limit.try_accept_unit(bytes.len()) {
            self.capture
                .finish_partial(ArtifactPartialReasonV4::BodyLimitExceeded);
            return Err(downstream_body_limit_error(
                visibility,
                self.body_limit.limit_bytes(),
            ));
        }
        self.capture
            .append_when_available(bytes.clone(), cancellation, visibility)
            .await?;
        if terminal {
            self.capture.finish_complete();
        }
        Ok(())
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

pub(super) async fn start_streaming_response_captures(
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
    let (upstream_response, upstream_response_handle) = artifact_store
        .start_stream_when_available(upstream_request)
        .await
        .into_parts();
    let (downstream_response, downstream_response_handle) = artifact_store
        .start_stream_when_available(downstream_request)
        .await
        .into_parts();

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

    #[tokio::test]
    async fn saturated_append_cancellation_and_deadline_preserve_the_accepted_prefix() {
        use crate::service::artifact::{ArtifactWriter, local::test_object_store};
        use crate::service::lifecycle::RequestCancellation;
        use cyder_domain::request_evidence::ArtifactCaptureOutcomeV4;
        use std::time::Duration;

        for downstream in [false, true] {
            for reason in [
                ArtifactPartialReasonV4::ClientCancelled,
                ArtifactPartialReasonV4::ShutdownInterrupted,
                ArtifactPartialReasonV4::Timeout,
            ] {
                let temp = tempfile::tempdir().unwrap();
                let writer = ArtifactWriter::start(
                    test_object_store(&temp, temp.path().join("artifacts")),
                    crate::config::RequestArtifactConfig {
                        backend: crate::config::RequestArtifactBackendConfig::Local(
                            crate::config::RequestArtifactLocalBackendConfig {
                                min_free_bytes: 1,
                                min_free_percent: 1,
                                ..Default::default()
                            },
                        ),
                        queue_capacity: 4,
                        ..Default::default()
                    },
                )
                .await;
                let request = ArtifactStreamCaptureRequestV4::try_new(
                    RequestId::new().as_str(),
                    if downstream {
                        ArtifactKindV4::DownstreamResponse
                    } else {
                        ArtifactKindV4::UpstreamResponse
                    },
                    ArtifactContentTypeV4::Text,
                    ArtifactContentEncodingV4::Identity,
                    1,
                )
                .unwrap();
                let (mut session, handle) = writer.start_stream(request).into_parts();
                let prefix = Bytes::from_static(b"data: accepted\n\n");
                session.append_when_available(prefix.clone()).await.unwrap();
                let capacity = writer.hold_queue_capacity_for_test().await;
                let mut capture = DownstreamResponseArtifactCapture::new(session, 1024);
                let request_cancellation = RequestCancellation::new();
                let cancellation = ProxyCancellationContext::from_request_cancellation(
                    request_cancellation.clone(),
                );
                cancellation.set_total_deadline(
                    Instant::now()
                        + if reason == ArtifactPartialReasonV4::Timeout {
                            Duration::from_millis(50)
                        } else {
                            Duration::from_secs(60)
                        },
                );
                let visibility = ResponseVisibilityTracker::new();
                visibility.advance_to(ResponseVisibility::BodyStarted);
                let mut append = Box::pin(async {
                    let bytes = Bytes::from_static(b"data: unadmitted\n\n");
                    if downstream {
                        capture
                            .append_event_when_available(&bytes, true, &cancellation, &visibility)
                            .await
                    } else {
                        capture
                            .capture
                            .append_when_available(bytes, &cancellation, &visibility)
                            .await
                    }
                });
                assert!(futures::poll!(&mut append).is_pending());
                match reason {
                    ArtifactPartialReasonV4::ClientCancelled => {
                        request_cancellation.cancel_client();
                    }
                    ArtifactPartialReasonV4::ShutdownInterrupted => {
                        request_cancellation.cancel_gateway();
                    }
                    ArtifactPartialReasonV4::Timeout => {}
                    _ => unreachable!(),
                }
                let error = tokio::time::timeout(Duration::from_secs(1), append)
                    .await
                    .expect("append must stop before writer capacity is released")
                    .unwrap_err();
                assert_eq!(partial_reason_for_proxy_error(&error), reason);
                drop(capacity);
                let manifest = handle.resolve().await.unwrap();
                assert_eq!(
                    manifest.capture_outcome(),
                    ArtifactCaptureOutcomeV4::Partial
                );
                assert_eq!(manifest.partial_reason(), Some(reason));
                assert_eq!(manifest.original_size_bytes(), Some(prefix.len() as i64));
                assert!(writer.close_and_drain().await.completed);
            }
        }
    }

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
