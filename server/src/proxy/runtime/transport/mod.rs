pub(crate) mod body;
mod client;
pub(crate) mod lifecycle;
mod non_stream;
mod response;
mod stream;
pub(crate) mod timing;

#[cfg(test)]
pub(crate) mod test_support;

use std::{sync::Arc, time::Duration};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use chrono::Utc;
use reqwest::Method;
use tokio::{sync::Mutex as TokioMutex, time::Instant};

pub(crate) use client::send_with_deadline;

use self::{
    client::{
        ObservedSendError, ProxySendDeadline, prepare_send_deadline,
        send_with_prepared_deadline_observed,
    },
    non_stream::handle_non_streaming_response,
    stream::handle_streaming_response_guarded,
};
use crate::proxy::utility::UtilityResponseKind;
use crate::{
    proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
        TimeoutPhase,
        cancellation::{CancellationDropGuard, ProxyCancellationContext},
        logging::{RequestEvidenceContext, RequestEvidenceStatus},
        runtime::api_key_lease::ApiKeyRequestLeaseFinalizer,
    },
    schema::enum_def::{DownstreamProtocol, ReportedCostProfile, UpstreamProtocol},
    service::{
        app_state::AppState,
        rating_context::{
            RatingContextResolution, RatingDispatchTarget, resolve_dispatch_rating_context,
        },
        upstream_response::normalize_content_type,
    },
    usage::{UsageBillability, UsageProducerProfile},
};

const RATING_CONTEXT_LOOKUP_TIMEOUT: Duration = Duration::from_secs(1);

enum DispatchStartError {
    RatingBoundaryCrossed(i64),
    Evidence(ProxyError),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::proxy) enum ProxyResponseMode {
    Generation {
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: UpstreamProtocol,
    },
    Utility {
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: UpstreamProtocol,
        kind: UtilityResponseKind,
    },
}

impl ProxyResponseMode {
    fn protocols(self) -> (DownstreamProtocol, UpstreamProtocol) {
        match self {
            Self::Generation {
                downstream_protocol,
                upstream_protocol,
            }
            | Self::Utility {
                downstream_protocol,
                upstream_protocol,
                ..
            } => (downstream_protocol, upstream_protocol),
        }
    }
}

fn is_sse_response(status: StatusCode, headers: &HeaderMap) -> bool {
    status.is_success()
        && normalize_content_type(headers)
            .is_some_and(|content_type| content_type.essence == "text/event-stream")
}

pub(in crate::proxy) struct ProxyRequestOutcome {
    pub response: Response<Body>,
    pub evidence_context: RequestEvidenceContext,
}

pub(in crate::proxy) struct ProxyRequestFailure {
    pub error: ProxyError,
    pub evidence_context: RequestEvidenceContext,
    pub final_response_attempted: bool,
}

fn finalize_send_failure_evidence_context(
    context: &mut RequestEvidenceContext,
    url: &str,
    completed_at: i64,
    proxy_error: &ProxyError,
) {
    context.request_url = Some(url.to_string());
    context.completed_at = Some(completed_at);
    context.overall_status = if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
        RequestEvidenceStatus::Cancelled
    } else {
        RequestEvidenceStatus::Error
    };
}

fn lookup_deadline_error(
    cancellation: &ProxyCancellationContext,
    deadline: ProxySendDeadline,
) -> ProxyError {
    let phase = deadline
        .timeout_phase_at(Instant::now())
        .unwrap_or(TimeoutPhase::Total);
    let error = ProxyError::upstream_timeout(
        phase,
        ExecutionStage::Connect,
        ResponseVisibility::NotVisible,
        format!("rating context lookup exceeded the proxy {phase:?} deadline"),
    );
    cancellation.try_terminate_error(&error);
    error
}

async fn resolve_rating_context_before_dispatch<F>(
    cancellation: &ProxyCancellationContext,
    deadline: ProxySendDeadline,
    target: RatingDispatchTarget,
    pricing_at: i64,
    resolution: F,
) -> Result<RatingContextResolution, ProxyError>
where
    F: std::future::Future<Output = RatingContextResolution>,
{
    let bounded_deadline = (Instant::now() + RATING_CONTEXT_LOOKUP_TIMEOUT)
        .min(deadline.request_send_deadline)
        .min(deadline.total_deadline);
    let bounded_sleep = tokio::time::sleep_until(bounded_deadline);
    tokio::pin!(bounded_sleep);
    tokio::pin!(resolution);
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(cancellation.cancellation_error(
            ExecutionStage::Connect,
            ResponseVisibility::NotVisible,
        ).await),
        _ = &mut bounded_sleep => {
            if deadline.timeout_phase_at(Instant::now()).is_some() {
                Err(lookup_deadline_error(cancellation, deadline))
            } else {
                Ok(RatingContextResolution::lookup_timed_out(target, pricing_at))
            }
        },
        resolution = &mut resolution => Ok(resolution),
    }
}

// Builds the HTTP client, sends the request to the LLM, and passes the response to be handled.
pub(in crate::proxy) async fn send_materialized_request(
    app_state: Arc<AppState>,
    cancellation: ProxyCancellationContext,
    evidence_context: RequestEvidenceContext,
    url: String,
    data: Bytes,
    headers: HeaderMap,
    model_str: String,
    use_proxy: bool,
    api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    response_mode: ProxyResponseMode,
    usage_profile: UsageProducerProfile,
    rating_target: RatingDispatchTarget,
    reported_cost_profile: ReportedCostProfile,
    input_image_count: i64,
    response_visibility: ResponseVisibilityTracker,
) -> Result<ProxyRequestOutcome, ProxyRequestFailure> {
    cancellation.set_stage(ExecutionStage::Connect);
    let coordinator = cancellation.coordinator();
    let mut api_key_request_lease = api_key_request_lease.with_coordinator(coordinator.clone());
    let evidence_context = Arc::new(TokioMutex::new(evidence_context));
    evidence_context
        .lock()
        .await
        .attach_transport_timing(cancellation.timing());

    let client_bundle = app_state.infra.client_bundle().await;
    let proxy_timeouts = client_bundle.proxy_request.timeouts.clone();
    let upstream_error_body_limit_bytes =
        client_bundle.proxy_request.upstream_error_body_limit_bytes;
    let sse_response_limits = client_bundle.proxy_request.sse_response.clone();
    let client = match client_bundle.provider_client(use_proxy) {
        Ok(client) => client,
        Err(error) => {
            let proxy_error = ProxyError::gateway(
                ProxyErrorCode::ProviderConfigurationError,
                ExecutionStage::Materialize,
                ResponseVisibility::NotVisible,
                None,
                error.to_string(),
            );
            cancellation.try_terminate_error(&proxy_error);
            let completed_at = Utc::now().timestamp_millis();
            let failure_context = {
                let mut context = evidence_context.lock().await;
                finalize_send_failure_evidence_context(
                    &mut context,
                    &url,
                    completed_at,
                    &proxy_error,
                );
                context.clone()
            };
            api_key_request_lease.release().await;
            return Err(ProxyRequestFailure {
                error: proxy_error,
                evidence_context: failure_context,
                final_response_attempted: false,
            });
        }
    };

    let (request_id, log_id) = {
        let context = evidence_context.lock().await;
        (context.request_id.clone(), context.id)
    };
    let mut drop_cancellation_guard = CancellationDropGuard::new(
        cancellation.clone(),
        request_id,
        log_id,
        response_visibility.clone(),
        ExecutionStage::Connect,
        format!("Client disconnected during proxy request for log_id {log_id}."),
    );

    let send_deadline = prepare_send_deadline(&cancellation, &proxy_timeouts);
    let mut rating_resolution = if usage_profile.billability() == UsageBillability::Billable {
        let pricing_at = Utc::now().timestamp_millis().max(0);
        match resolve_rating_context_before_dispatch(
            &cancellation,
            send_deadline,
            rating_target,
            pricing_at,
            resolve_dispatch_rating_context(&app_state.catalog, rating_target, pricing_at),
        )
        .await
        {
            Ok(resolution) => Some(resolution),
            Err(proxy_error) => {
                drop_cancellation_guard.disarm();
                cancellation.try_terminate_error(&proxy_error);
                let completed_at = Utc::now().timestamp_millis();
                let mut context = evidence_context.lock().await;
                finalize_send_failure_evidence_context(
                    &mut context,
                    &url,
                    completed_at,
                    &proxy_error,
                );
                api_key_request_lease.release().await;
                return Err(ProxyRequestFailure {
                    error: proxy_error,
                    evidence_context: context.clone(),
                    final_response_attempted: false,
                });
            }
        }
    } else {
        None
    };
    let evidence = evidence_context.lock().await.evidence.clone();
    let response = loop {
        let send_result = send_with_prepared_deadline_observed(
            &cancellation,
            client
                .request(Method::POST, &url)
                .headers(headers.clone())
                .body(data.clone()),
            "LLM request",
            send_deadline,
            || {
                let request_sent_at = Utc::now().timestamp_millis().max(0);
                let repriced_resolution = match rating_resolution.as_ref() {
                    Some(resolution) => Some(
                        resolution
                            .at_pricing_time(request_sent_at)
                            .ok_or(DispatchStartError::RatingBoundaryCrossed(request_sent_at))?,
                    ),
                    None => None,
                };
                let rating_context = repriced_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.snapshot.clone());
                debug_assert!(
                    rating_context
                        .as_ref()
                        .is_none_or(|context| context.pricing_at() == request_sent_at),
                    "dispatch timing and RatingContext must share one UTC millisecond",
                );
                let usage_started = evidence
                    .begin_usage_observation(usage_profile, input_image_count)
                    .map_err(|_| {
                        DispatchStartError::Evidence(ProxyError::gateway(
                            ProxyErrorCode::ServerError,
                            ExecutionStage::Connect,
                            ResponseVisibility::NotVisible,
                            None,
                            "failed to initialize the immutable UsageFact at dispatch",
                        ))
                    })?;
                if !usage_started {
                    return Err(DispatchStartError::Evidence(ProxyError::gateway(
                        ProxyErrorCode::ServerError,
                        ExecutionStage::Connect,
                        ResponseVisibility::NotVisible,
                        None,
                        "failed to initialize the immutable UsageFact at dispatch",
                    )));
                }
                if !evidence.begin_reported_cost_observation(reported_cost_profile) {
                    crate::warn_event!(
                        "cost.reported_observation_not_initialized",
                        reason = "duplicate_or_terminal",
                    );
                }
                if let Some(failure) = repriced_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.failure)
                {
                    crate::warn_event!(
                        "cost.rating_context_resolution_degraded",
                        reason = failure.as_str(),
                    );
                }
                if !evidence.freeze_rating_context(rating_context) {
                    crate::warn_event!(
                        "cost.rating_context_not_frozen",
                        reason = "duplicate_or_terminal",
                    );
                }
                cancellation
                    .timing()
                    .mark_upstream_request_sent(request_sent_at, Instant::now());
                Ok(())
            },
        )
        .await;
        match send_result {
            Ok(response) => break response,
            Err(ObservedSendError::BeforeDispatch(DispatchStartError::RatingBoundaryCrossed(
                pricing_at,
            ))) => {
                rating_resolution = Some(
                    match resolve_rating_context_before_dispatch(
                        &cancellation,
                        send_deadline,
                        rating_target,
                        pricing_at,
                        resolve_dispatch_rating_context(
                            &app_state.catalog,
                            rating_target,
                            pricing_at,
                        ),
                    )
                    .await
                    {
                        Ok(resolution) => resolution,
                        Err(proxy_error) => {
                            drop_cancellation_guard.disarm();
                            cancellation.try_terminate_error(&proxy_error);
                            let completed_at = Utc::now().timestamp_millis();
                            let mut context = evidence_context.lock().await;
                            finalize_send_failure_evidence_context(
                                &mut context,
                                &url,
                                completed_at,
                                &proxy_error,
                            );
                            api_key_request_lease.release().await;
                            return Err(ProxyRequestFailure {
                                error: proxy_error,
                                evidence_context: context.clone(),
                                final_response_attempted: false,
                            });
                        }
                    },
                );
            }
            Err(ObservedSendError::BeforeDispatch(DispatchStartError::Evidence(proxy_error)))
            | Err(ObservedSendError::Request(proxy_error)) => {
                drop_cancellation_guard.disarm();
                cancellation.try_terminate_error(&proxy_error);
                let completed_at = Utc::now().timestamp_millis();

                let mut context = evidence_context.lock().await;
                finalize_send_failure_evidence_context(
                    &mut context,
                    &url,
                    completed_at,
                    &proxy_error,
                );
                api_key_request_lease.release().await;

                return Err(ProxyRequestFailure {
                    error: proxy_error,
                    evidence_context: context.clone(),
                    final_response_attempted: false,
                });
            }
        }
    };
    let response_headers_at = Utc::now().timestamp_millis();
    cancellation
        .timing()
        .mark_response_headers_received(response_headers_at, tokio::time::Instant::now());
    evidence_context
        .lock()
        .await
        .evidence
        .record_upstream_status(response.status().as_u16());
    drop_cancellation_guard.set_stage(ExecutionStage::UpstreamResponse);

    let is_sse = is_sse_response(response.status(), response.headers());
    {
        let mut context = evidence_context.lock().await;
        context.is_stream = is_sse;
    }

    let result = if is_sse {
        let (downstream_protocol, upstream_protocol) = response_mode.protocols();
        match handle_streaming_response_guarded(
            &app_state,
            cancellation.clone(),
            evidence_context.clone(),
            model_str,
            response,
            &url,
            api_key_request_lease,
            downstream_protocol,
            upstream_protocol,
            reported_cost_profile,
            proxy_timeouts.clone(),
            sse_response_limits,
            response_visibility.clone(),
        )
        .await
        {
            Ok(response) => {
                let evidence_context = evidence_context.lock().await.clone();
                Ok(ProxyRequestOutcome {
                    response,
                    evidence_context,
                })
            }
            Err(error) => Err(ProxyRequestFailure {
                error,
                evidence_context: evidence_context.lock().await.clone(),
                final_response_attempted: false,
            }),
        }
    } else {
        handle_non_streaming_response(
            &cancellation,
            evidence_context,
            app_state.artifact_writer.as_ref(),
            model_str,
            response,
            &url,
            api_key_request_lease,
            response_mode,
            reported_cost_profile,
            upstream_error_body_limit_bytes,
            &client_bundle.proxy_request.non_stream_response,
            response_visibility,
            &proxy_timeouts,
        )
        .await
    };
    drop_cancellation_guard.disarm();
    result
}

#[cfg(test)]
mod tests {
    use std::{future::pending, time::Duration};

    use axum::http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE};
    use tokio::time::Instant;

    use super::{ProxySendDeadline, is_sse_response, resolve_rating_context_before_dispatch};
    use crate::{
        proxy::{ProxyErrorCode, TimeoutPhase, cancellation::ProxyCancellationContext},
        schema::enum_def::ModelKind,
        service::{
            cache::types::CacheModelRateCardBinding,
            rating_context::{RatingContextResolution, RatingDispatchTarget},
        },
    };

    fn rating_target() -> RatingDispatchTarget {
        RatingDispatchTarget {
            provider_id: 1,
            model_id: 2,
            model_kind: ModelKind::Chat,
            upstream_source_id: 3,
            rate_card_binding: Some(CacheModelRateCardBinding {
                rate_card_id: 4,
                revision: 5,
            }),
        }
    }

    #[test]
    fn sse_detection_requires_success_and_exact_normalized_media_essence() {
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("Text/Event-Stream; Charset=UTF-8"),
        );
        assert!(is_sse_response(StatusCode::OK, &headers));
        assert!(!is_sse_response(StatusCode::BAD_REQUEST, &headers));

        for value in [
            "text/event-streamish",
            "application/text/event-stream",
            "text/event-stream; charset=invalid charset",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_str(value).unwrap());
            assert!(!is_sse_response(StatusCode::OK, &headers), "{value}");
        }

        let mut duplicate = HeaderMap::new();
        duplicate.append(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        duplicate.append(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        assert!(!is_sse_response(StatusCode::OK, &duplicate));
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_rating_lookup_fails_open_within_its_bound() {
        let cancellation = ProxyCancellationContext::new();
        let now = Instant::now();
        let resolution = resolve_rating_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_secs(60), Duration::from_secs(300)),
            rating_target(),
            100,
            pending::<RatingContextResolution>(),
        )
        .await
        .expect("rating lookup timeout must fail open");

        assert!(resolution.snapshot.is_some());
        assert_eq!(resolution.failure.unwrap().as_str(), "lookup_timeout");
    }

    #[tokio::test(start_paused = true)]
    async fn proxy_request_deadline_stops_rating_lookup_before_dispatch() {
        let cancellation = ProxyCancellationContext::new();
        let now = Instant::now();
        let error = resolve_rating_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_millis(500), Duration::from_secs(5)),
            rating_target(),
            100,
            pending::<RatingContextResolution>(),
        )
        .await
        .expect_err("proxy deadline must supervise rating lookup");

        assert_eq!(error.code(), ProxyErrorCode::UpstreamTimeoutError);
        assert_eq!(error.timeout_phase(), Some(TimeoutPhase::RequestSend));
    }

    #[tokio::test]
    async fn client_cancellation_stops_pending_rating_lookup() {
        let cancellation = ProxyCancellationContext::new();
        cancellation.cancel_now("client disconnected during rating lookup");
        let now = Instant::now();
        let error = resolve_rating_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_secs(60), Duration::from_secs(300)),
            rating_target(),
            100,
            pending::<RatingContextResolution>(),
        )
        .await
        .expect_err("client cancellation must stop rating lookup");

        assert_eq!(error.code(), ProxyErrorCode::ClientCancelledError);
    }
}
