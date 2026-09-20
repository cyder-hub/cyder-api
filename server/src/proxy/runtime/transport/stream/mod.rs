use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactKindV4, ArtifactPartialReasonV4,
    TransformAction, TransformOutcomeKind, TransformSegmentV3, TransformSemanticUnit,
};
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
    ProxyResponseMode,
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
use {
    crate::config::{ProxyTimeoutConfig, SseResponseConfig},
    crate::proxy::{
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
    crate::service::{
        app_state::AppState,
        artifact::{
            ArtifactStore, ArtifactStreamCaptureRequestV4, ArtifactStreamFinalOutcomeV4,
            ArtifactStreamSession,
        },
        request_evidence::{RequestEvidenceHandle, RequestEvidenceStreamingResponseCommit},
        upstream_response::{UpstreamContentEncoding, parse_content_encoding},
    },
    crate::utils::sse::{
        SseBodyLimitCounter, SseFrame, SseNormalFinishItem, SseParser, SseRawRecord,
    },
    cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol},
    cyder_transform::SseEvent,
    cyder_transform::wire_usage::{WireEvidenceSource, WireMeter},
    cyder_transform::{
        FatalStreamEncodeError, FatalStreamErrorFact, SourceStreamTermination, StreamTransformer,
        TransformFailure, TransformOutcomeSummary, encode_fatal_stream_error,
        merge_transform_summaries, protocols_share_wire_format,
    },
};

mod capture;
mod finalize;
mod protocol;
mod worker;

use capture::*;
use finalize::*;
use protocol::*;
use worker::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_streaming_response_guarded(
    app_state: &Arc<AppState>,
    cancellation: ProxyCancellationContext,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    public_model_identity: Option<String>,
    channel_api: cyder_domain::channel::ChannelApiIdentity,
    response: reqwest::Response,
    url: &str,
    api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    response_mode: ProxyResponseMode,
    proxy_timeouts: ProxyTimeoutConfig,
    sse_response_limits: SseResponseConfig,
    response_visibility: ResponseVisibilityTracker,
) -> Result<Response<Body>, ProxyError> {
    let status_code = response.status();
    let response_headers = response.headers().clone();
    let (request_id, log_id, observation) = {
        let context = evidence_context.lock().await;
        (
            context.request_id.clone(),
            context.id,
            Arc::clone(&context.observation),
        )
    };
    if let Err(proxy_error) = validate_sse_content_encoding(&response_headers, &response_visibility)
    {
        cancellation.try_terminate_error(&proxy_error);
        crate::logging::log_proxy_error_event(
            "proxy.stream_header_rejected",
            downstream_protocol,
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
        app_state.artifact_writer().as_ref(),
        &request_id,
        Utc::now().timestamp_millis().max(0),
    )
    .await;

    let coordinator = cancellation.coordinator();
    let (sender, receiver) = mpsc::channel(BODY_FRAME_CHANNEL_CAPACITY);
    let (response_committed_sender, response_committed_receiver) = oneshot::channel();
    let (worker_completed_sender, worker_completed_receiver) = oneshot::channel();
    let worker =
        app_state
            .infra()
            .spawn_background_task(crate::logging::with_request_observation_scope(
                Arc::clone(&observation),
                run_guarded_stream_worker(
                    Arc::clone(app_state),
                    cancellation.clone(),
                    coordinator.clone(),
                    evidence_context.clone(),
                    public_model_identity,
                    channel_api,
                    response,
                    url.to_string(),
                    status_code,
                    api_key_request_lease.with_coordinator(coordinator.clone()),
                    downstream_protocol,
                    upstream_protocol,
                    response_mode,
                    proxy_timeouts,
                    sse_response_limits,
                    response_visibility.clone(),
                    response_committed_receiver,
                    sender,
                    request_id,
                    log_id,
                    worker_completed_sender,
                ),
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
        observation,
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
mod tests;
