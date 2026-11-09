use super::*;

pub(super) async fn finalize_streaming_error(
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
        "proxy.stream_failure_observed",
        context.downstream_protocol,
        proxy_error,
    );
    record_streaming_completion(app_state, &context).await;
}

pub(super) async fn finalize_streaming_error_and_release(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    user_request_lease: &mut UserRequestLeaseFinalizer,
    proxy_error: &ProxyError,
) {
    await_cleanup_with_total_watchdog(cancellation, coordinator, async {
        finalize_streaming_error(app_state, evidence_context, url, status_code, proxy_error).await;
        user_request_lease.release().await;
    })
    .await;
}

pub(super) fn stream_io_error(proxy_error: &ProxyError) -> std::io::Error {
    let kind = if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
        std::io::ErrorKind::ConnectionAborted
    } else if proxy_error.code() == ProxyErrorCode::GatewayShutdownError {
        std::io::ErrorKind::Interrupted
    } else if proxy_error.code() == ProxyErrorCode::UpstreamTimeoutError {
        std::io::ErrorKind::TimedOut
    } else {
        std::io::ErrorKind::Other
    };
    std::io::Error::new(kind, proxy_error.operator_message().to_string())
}

pub(super) fn watchdog_timeout_phase(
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
                    Some(
                        ProxyTerminationCause::ClientCancelled
                        | ProxyTerminationCause::GatewayShutdown,
                    ) => None,
                    _ => Some(TimeoutPhase::Total),
                }
            }
        }
    }
}

pub(super) async fn finalize_guarded_stream_failure(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    sender: &mpsc::Sender<BodyFrame>,
    downstream_capture: &mut DownstreamResponseArtifactCapture,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    user_request_lease: &mut UserRequestLeaseFinalizer,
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
        user_request_lease,
        proxy_error,
        None,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn finalize_guarded_transform_failure(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    sender: &mpsc::Sender<BodyFrame>,
    downstream_capture: &mut DownstreamResponseArtifactCapture,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    user_request_lease: &mut UserRequestLeaseFinalizer,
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
        user_request_lease,
        proxy_error,
        terminal_bytes,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn finalize_guarded_stream_failure_delivery(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    sender: &mpsc::Sender<BodyFrame>,
    downstream_capture: &mut DownstreamResponseArtifactCapture,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: StatusCode,
    response_visibility: &ResponseVisibilityTracker,
    user_request_lease: &mut UserRequestLeaseFinalizer,
    proxy_error: &ProxyError,
    terminal_bytes: Option<Bytes>,
) {
    if let Some(cause) = coordinator.terminal() {
        downstream_capture.finish_partial(partial_reason_for_termination(cause));
        return;
    }

    let terminal_bytes = match terminal_bytes {
        Some(bytes)
            if downstream_capture
                .append_event_when_available(&bytes, true, cancellation, response_visibility)
                .await
                .is_ok() =>
        {
            Some(bytes)
        }
        _ => None,
    };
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
                user_request_lease,
                proxy_error,
            )
            .await;
        }
        Err(FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped) => {
            cancellation.cancel_now("downstream stopped consuming the guarded response body");
        }
        Err(FrameDeliveryError::GatewayShutdown) => {}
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
                user_request_lease,
                &terminal_error,
            )
            .await;
        }
    }
}

pub(super) fn record_stream_transform_diagnostics(
    context: &RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
    failure: Option<&TransformFailure>,
) -> bool {
    match context.evidence.record_transform_diagnostics(
        TransformSegment::StreamResponse,
        summary,
        failure,
    ) {
        true => true,
        false => {
            crate::warn_event!(
                "persistence.stream_response_transform_diagnostic_not_recorded",
                segment = "STREAM_RESPONSE",
                reason = "duplicate_or_terminal",
            );
            false
        }
    }
}

pub(super) async fn snapshot_and_record_stream_transform_summary_once(
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    transformer: &StreamTransformer,
) {
    let summary = transformer.diagnostics_snapshot();
    let context = evidence_context.lock().await;
    record_stream_transform_diagnostics(&context, &summary, None);
    log_transform_summary(TransformSegment::StreamResponse, &context, &summary);
}

pub(super) fn aggregate_stream_transform_failure(
    transformer: &StreamTransformer,
    failure: &TransformFailure,
) -> TransformFailure {
    let stream_summary = transformer.diagnostics_snapshot();
    let matching_control_is_already_aggregated =
        stream_summary.control_fact().is_some_and(|fact| {
            let (outcome, action) = match failure.origin {
                cyder_domain::request_evidence::TransformFailureOrigin::DownstreamInput
                | cyder_domain::request_evidence::TransformFailureOrigin::TargetCapability => (
                    TransformOutcomeKind::ExplicitReject,
                    TransformAction::Reject,
                ),
                cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload
                | cyder_domain::request_evidence::TransformFailureOrigin::TargetEncoding
                | cyder_domain::request_evidence::TransformFailureOrigin::InternalInvariant => {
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

pub(super) async fn snapshot_and_record_stream_transform_failure_once(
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
        TransformSegment::StreamResponse,
        &context,
        &aggregate_failure,
    );
}

pub(super) async fn finalize_guarded_stream_success(
    app_state: &Arc<AppState>,
    cancellation: &ProxyCancellationContext,
    coordinator: &ProxyTerminationCoordinator,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    mut transformer: StreamTransformer,
    url: &str,
    status_code: StatusCode,
    user_request_lease: &mut UserRequestLeaseFinalizer,
    sender: &mpsc::Sender<BodyFrame>,
    deferred_terminal_frames: Vec<(Bytes, bool)>,
) {
    await_cleanup_with_total_watchdog(cancellation, coordinator, async {
        let completed_at = Utc::now().timestamp_millis();
        sync_stream_usage_to_evidence_context(evidence_context, &mut transformer, true).await;
        transformer.record_completion();
        let transform_summary = transformer.diagnostics_snapshot();
        let context_snapshot = {
            let mut context = evidence_context.lock().await;
            context
                .evidence
                .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Succeeded);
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
                TransformSegment::StreamResponse,
                &context,
                &transform_summary,
            );
            context.clone()
        };
        let persisted = record_streaming_completion(app_state, &context_snapshot).await;
        user_request_lease.release().await;
        if !persisted {
            let error = ProxyError::gateway(
                ProxyErrorCode::BillingServiceUnavailable,
                ExecutionStage::DownstreamSend,
                ResponseVisibility::BodyStarted,
                None,
                "terminal persistence did not confirm the completed stream",
            );
            let _ = send_body_frame(
                sender,
                Err(stream_io_error(&error)),
                cancellation,
                coordinator,
            )
            .await;
            coordinator.try_terminate_error(&error);
            return;
        }
        for (bytes, terminal) in deferred_terminal_frames {
            let result = if terminal {
                send_terminal_body_event(sender, bytes, cancellation, coordinator).await
            } else {
                send_body_frame(sender, Ok(bytes), cancellation, coordinator).await
            };
            if result.is_err() {
                cancellation
                    .cancel_now("downstream stopped consuming the committed stream terminal");
                return;
            }
        }
    })
    .await;
    coordinator.try_terminate(ProxyTerminationCause::Success);
}
