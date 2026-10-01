pub(crate) mod body;
mod client;
pub(crate) mod lifecycle;
mod non_stream;
mod response;
mod stream;
pub(crate) mod timing;

#[cfg(test)]
pub(crate) mod test_support;

use cyder_domain::request_evidence::{
    BillingDecisionDetailV1, BillingDiagnosticReasonV1, DiagnosticDetailV5,
};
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
use {
    crate::proxy::{
        CreditBalanceResponseDetail, ExecutionStage, ProxyError, ProxyErrorCode,
        ResponseVisibility, ResponseVisibilityTracker, TimeoutPhase,
        cancellation::{CancellationDropGuard, ProxyCancellationContext},
        logging::{RequestEvidenceContext, RequestEvidenceStatus},
        runtime::{
            api_key_lease::ApiKeyRequestLeaseFinalizer,
            header_policy::remove_unsupported_observability_headers,
        },
    },
    crate::service::lifecycle::DispatchPermissionError,
    crate::service::{
        app_state::AppState,
        billing_context::{
            BillingPreflightFailure, BillingPreflightFailureKind,
            accounting::{AccountingDispatchTarget, resolve_current_accounting_context},
        },
        request_evidence::RequestEvidenceHandle,
        upstream_response::normalize_content_type,
    },
    cyder_domain::cost::picos_to_json_safe_micros,
    cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol},
    cyder_transform::wire_usage::WireUsageProfile,
};

const RATING_CONTEXT_LOOKUP_TIMEOUT: Duration = Duration::from_secs(1);

enum DispatchStartError {
    BillingBoundaryCrossed(i64),
    BillingRefresh(BillingPreflightFailure),
    Permission(DispatchPermissionError),
    Evidence(ProxyError),
}

enum BillingLookupError {
    Proxy(ProxyError),
    Preflight(BillingPreflightFailure),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::proxy) enum ProxyResponseMode {
    Conversation {
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: UpstreamProtocol,
        native_image_output: bool,
        hosted_image_tool: bool,
    },
    Utility {
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: UpstreamProtocol,
        kind: UtilityResponseKind,
    },
    Images {
        operation: cyder_transform::images::ImagesOperation,
        upstream_protocol: UpstreamProtocol,
        is_stream: bool,
        bridge_to_gemini: bool,
        cliproxyapi: bool,
        siliconflow: bool,
        openrouter: bool,
        xai: bool,
        newapi: bool,
    },
}

impl ProxyResponseMode {
    fn protocols(self) -> (DownstreamProtocol, UpstreamProtocol) {
        match self {
            Self::Conversation {
                downstream_protocol,
                upstream_protocol,
                ..
            }
            | Self::Utility {
                downstream_protocol,
                upstream_protocol,
                ..
            } => (downstream_protocol, upstream_protocol),
            Self::Images {
                upstream_protocol, ..
            } => (DownstreamProtocol::Openai, upstream_protocol),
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
    context.overall_status = if proxy_error.code().is_cancellation() {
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
        format!("billing context lookup exceeded the proxy {phase:?} deadline"),
    );
    cancellation.try_terminate_error(&error);
    error
}

/// Accounting resolution owns the bounded valuation budget and can return an
/// unavailable price for non-wallet components. This outer guard always owns
/// hard proxy deadlines/cancellation, regardless of component policy.
async fn resolve_accounting_context_before_dispatch<T, F>(
    cancellation: &ProxyCancellationContext,
    deadline: ProxySendDeadline,
    resolution: F,
) -> Result<T, BillingLookupError>
where
    F: std::future::Future<Output = Result<T, BillingPreflightFailure>>,
{
    let hard_deadline = deadline.request_send_deadline.min(deadline.total_deadline);
    tokio::pin!(resolution);
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(BillingLookupError::Proxy(cancellation.cancellation_error(
            ExecutionStage::Connect, ResponseVisibility::NotVisible,
        ).await)),
        _ = tokio::time::sleep_until(hard_deadline) => Err(BillingLookupError::Proxy(lookup_deadline_error(cancellation, deadline))),
        result = &mut resolution => result.map_err(BillingLookupError::Preflight),
    }
}

fn billing_preflight_proxy_error(failure: &BillingPreflightFailure, now_ms: i64) -> ProxyError {
    if failure.kind == BillingPreflightFailureKind::CreditBalanceExhausted
        && let Some(snapshot) = failure.credit_snapshot.as_ref()
        && let Ok(available_amount_micros) =
            picos_to_json_safe_micros(i128::from(snapshot.facts.available_amount_picos))
    {
        let mut error = ProxyError::gateway(
            ProxyErrorCode::CreditBalanceExhausted,
            ExecutionStage::Governance,
            ResponseVisibility::NotVisible,
            None,
            "billing preflight rejected request: credit balance exhausted",
        )
        .with_credit_balance_detail(CreditBalanceResponseDetail::new(
            snapshot.facts.currency.as_str(),
            available_amount_micros,
            failure.next_replenishment_at,
        ));
        if let Some(next_replenishment_at) = failure.next_replenishment_at {
            let remaining_ms = i128::from(next_replenishment_at)
                .saturating_sub(i128::from(now_ms))
                .max(0)
                .min(i128::from(u64::MAX));
            error = error.with_retry_after(Duration::from_millis(
                u64::try_from(remaining_ms).expect("clamped retry duration must fit u64"),
            ));
        }
        return error;
    }

    ProxyError::gateway(
        ProxyErrorCode::BillingServiceUnavailable,
        ExecutionStage::Governance,
        ResponseVisibility::NotVisible,
        None,
        format!(
            "billing preflight rejected request: {}",
            failure.kind.as_str()
        ),
    )
}

const fn billing_diagnostic_reason(kind: BillingPreflightFailureKind) -> BillingDiagnosticReasonV1 {
    match kind {
        BillingPreflightFailureKind::MissingRateCardBinding
        | BillingPreflightFailureKind::MissingRateCardVersion
        | BillingPreflightFailureKind::InvalidRateCardBinding
        | BillingPreflightFailureKind::RateCardUnavailable
        | BillingPreflightFailureKind::InvalidRateCardSnapshot
        | BillingPreflightFailureKind::BillingSceneMismatch
        | BillingPreflightFailureKind::PricingAdjustmentUnavailable
        | BillingPreflightFailureKind::ScheduleUnavailable
        | BillingPreflightFailureKind::InvalidRatingContext
        | BillingPreflightFailureKind::PricingBoundaryCrossed => {
            BillingDiagnosticReasonV1::RateCardNotReady
        }
        BillingPreflightFailureKind::GlobalFxMissing
        | BillingPreflightFailureKind::FxUnavailable
        | BillingPreflightFailureKind::FxIntegrity => BillingDiagnosticReasonV1::FxRateMissing,
        BillingPreflightFailureKind::FxPairMissing => BillingDiagnosticReasonV1::FxPairMissing,
        BillingPreflightFailureKind::CreditBalanceExhausted => {
            BillingDiagnosticReasonV1::CreditBalanceExhausted
        }
        BillingPreflightFailureKind::CreditAccountMissing
        | BillingPreflightFailureKind::CreditAccountClosed
        | BillingPreflightFailureKind::CreditUnavailable
        | BillingPreflightFailureKind::CreditIntegrity
        | BillingPreflightFailureKind::CreditCurrencyMismatch
        | BillingPreflightFailureKind::LookupTimeout => {
            BillingDiagnosticReasonV1::CreditStateUnavailable
        }
    }
}

fn record_billing_diagnostic(evidence: &RequestEvidenceHandle, reason: BillingDiagnosticReasonV1) {
    if let Err(_error) = evidence.record_diagnostic(
        ExecutionStage::Governance,
        DiagnosticDetailV5::BillingDecision(BillingDecisionDetailV1 { reason }),
    ) {
        crate::error_event!("billing.diagnostic_record_failed", reason = reason.as_str(),);
    }
}

fn materialize_billing_lookup_error(
    error: BillingLookupError,
    now_ms: i64,
    evidence: &RequestEvidenceHandle,
) -> ProxyError {
    match error {
        BillingLookupError::Proxy(error) => error,
        BillingLookupError::Preflight(failure) => {
            crate::warn_event!("billing.preflight_rejected", reason = failure.kind.as_str(),);
            record_billing_diagnostic(evidence, billing_diagnostic_reason(failure.kind));
            billing_preflight_proxy_error(&failure, now_ms)
        }
    }
}

fn materialize_dispatch_permission_error(error: DispatchPermissionError) -> ProxyError {
    match error {
        DispatchPermissionError::ShuttingDown(_) => {
            ProxyError::gateway_shutdown(ExecutionStage::Connect, ResponseVisibility::NotVisible)
        }
        DispatchPermissionError::AlreadyDispatched
        | DispatchPermissionError::RegistrationComplete
        | DispatchPermissionError::LifecycleUnavailable => ProxyError::gateway(
            ProxyErrorCode::ServerError,
            ExecutionStage::Connect,
            ResponseVisibility::NotVisible,
            None,
            "proxy dispatch permission invariant failed",
        ),
    }
}

// Builds the HTTP client, sends the request to the LLM, and passes the response to be handled.
pub(in crate::proxy) async fn send_materialized_request(
    app_state: Arc<AppState>,
    cancellation: ProxyCancellationContext,
    evidence_context: RequestEvidenceContext,
    url: String,
    data: Bytes,
    mut headers: HeaderMap,
    public_model_identity: Option<String>,
    use_proxy: bool,
    api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    response_mode: ProxyResponseMode,
    usage_profile: WireUsageProfile,
    channel_api: cyder_domain::channel::ChannelApiIdentity,
    billing_target: AccountingDispatchTarget,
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

    let client_bundle = app_state.infra().client_bundle().await;
    let proxy_timeouts = client_bundle.proxy_request.timeouts.clone();
    let upstream_error_body_limit_bytes =
        client_bundle.proxy_request.upstream_error_body_limit_bytes;
    let sse_response_limits = if matches!(response_mode, ProxyResponseMode::Images { .. }) {
        app_state.image_sse_response().clone()
    } else {
        client_bundle.proxy_request.sse_response.clone()
    };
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
    #[cfg(test)]
    let dispatch_url = app_state.infra().rewrite_provider_url_for_test(&url);
    #[cfg(not(test))]
    let dispatch_url = url.clone();
    let billing_context_deadline = (Instant::now() + RATING_CONTEXT_LOOKUP_TIMEOUT)
        .min(send_deadline.request_send_deadline)
        .min(send_deadline.total_deadline);
    let pricing_at = Utc::now().timestamp_millis().max(0);
    let evidence = evidence_context.lock().await.evidence.clone();
    let mut billing_resolution = match resolve_accounting_context_before_dispatch(
        &cancellation,
        send_deadline,
        resolve_current_accounting_context(
            &app_state,
            billing_target.clone(),
            pricing_at,
            billing_context_deadline,
        ),
    )
    .await
    {
        Ok(resolution) => resolution,
        Err(error) => {
            let proxy_error = materialize_billing_lookup_error(
                error,
                Utc::now().timestamp_millis().max(0),
                &evidence,
            );
            drop_cancellation_guard.disarm();
            cancellation.try_terminate_error(&proxy_error);
            let completed_at = Utc::now().timestamp_millis();
            let mut context = evidence_context.lock().await;
            finalize_send_failure_evidence_context(&mut context, &url, completed_at, &proxy_error);
            api_key_request_lease.release().await;
            return Err(ProxyRequestFailure {
                error: proxy_error,
                evidence_context: context.clone(),
                final_response_attempted: false,
            });
        }
    };
    if billing_resolution
        .snapshot()
        .rating
        .components()
        .iter()
        .all(|component| !component.accounting_mode().requires_wallet())
    {
        record_billing_diagnostic(&evidence, BillingDiagnosticReasonV1::ModelFree);
    }
    let mut billing_boundary_reloads = 0_u8;
    let response = loop {
        remove_unsupported_observability_headers(&mut headers);
        let send_result = send_with_prepared_deadline_observed(
            &cancellation,
            client
                .request(Method::POST, &dispatch_url)
                .headers(headers.clone())
                .body(data.clone()),
            "LLM request",
            send_deadline,
            || async {
                #[cfg(test)]
                cancellation
                    .pause_before_dispatch_permission_for_test()
                    .await;
                let dispatch = billing_resolution
                    .at_dispatch_boundary(&app_state.catalog(), Utc::now().timestamp_millis().max(0))
                    .await
                    .map_err(DispatchStartError::BillingRefresh)?;
                let request_sent_at = dispatch.pricing_at;
                let dispatch_pricing = dispatch
                    .snapshot
                    .ok_or(DispatchStartError::BillingBoundaryCrossed(request_sent_at))?;
                debug_assert!(
                    dispatch_pricing.rating.pricing_at() <= request_sent_at,
                    "dispatch timing, RatingContext, and BillingContext must share one UTC millisecond",
                );
                let _dispatch_permission = cancellation
                    .acquire_dispatch_permission()
                    .map_err(DispatchStartError::Permission)?;
                let billing_profiles = dispatch_pricing.rating.components().iter().map(|component| {
                    cyder_database::terminal_v17::BillingProfileSnapshotV17 {
                        component_id: component.identity.component_id,
                        profile_id: component.profile.profile_id,
                        profile_version_id: component.profile.profile_version_id,
                    }
                }).collect();
                let evidence_started = evidence
                    .begin_dispatch_evidence(
                        dispatch_pricing,
                        billing_profiles,
                        usage_profile,
                        input_image_count,
                        billing_resolution.take_credit_lease(),
                    )
                    .map_err(|_| {
                        DispatchStartError::Evidence(ProxyError::gateway(
                            ProxyErrorCode::ServerError,
                            ExecutionStage::Connect,
                            ResponseVisibility::NotVisible,
                            None,
                            "failed to initialize immutable dispatch evidence",
                        ))
                    })?;
                if !evidence_started {
                    return Err(DispatchStartError::Evidence(ProxyError::gateway(
                        ProxyErrorCode::ServerError,
                        ExecutionStage::Connect,
                        ResponseVisibility::NotVisible,
                        None,
                        "failed to freeze immutable dispatch evidence",
                    )));
                }
                if !cancellation
                    .timing()
                    .mark_upstream_request_sent(request_sent_at, Instant::now())
                {
                    return Err(DispatchStartError::Evidence(ProxyError::gateway(
                        ProxyErrorCode::ServerError,
                        ExecutionStage::Connect,
                        ResponseVisibility::NotVisible,
                        None,
                        "upstream dispatch timing was already frozen",
                    )));
                }
                Ok(())
            },
        )
        .await;
        match send_result {
            Ok(response) => break response,
            Err(ObservedSendError::BeforeDispatch(DispatchStartError::BillingBoundaryCrossed(
                pricing_at,
            ))) => {
                if billing_boundary_reloads >= 1 {
                    record_billing_diagnostic(
                        &evidence,
                        BillingDiagnosticReasonV1::RateCardNotReady,
                    );
                    let proxy_error = billing_preflight_proxy_error(
                        &BillingPreflightFailure::new(
                            BillingPreflightFailureKind::PricingBoundaryCrossed,
                        ),
                        Utc::now().timestamp_millis().max(0),
                    );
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
                billing_boundary_reloads += 1;
                billing_resolution.release_credit_lease().await;
                billing_resolution = match resolve_accounting_context_before_dispatch(
                    &cancellation,
                    send_deadline,
                    resolve_current_accounting_context(
                        &app_state,
                        billing_target.clone(),
                        pricing_at,
                        billing_context_deadline,
                    ),
                )
                .await
                {
                    Ok(resolution) => resolution,
                    Err(error) => {
                        let proxy_error = materialize_billing_lookup_error(
                            error,
                            Utc::now().timestamp_millis().max(0),
                            &evidence,
                        );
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
                };
            }
            Err(ObservedSendError::BeforeDispatch(DispatchStartError::BillingRefresh(failure))) => {
                let proxy_error = materialize_billing_lookup_error(
                    BillingLookupError::Preflight(failure),
                    Utc::now().timestamp_millis().max(0),
                    &evidence,
                );
                billing_resolution.release_credit_lease().await;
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
            Err(ObservedSendError::BeforeDispatch(DispatchStartError::Permission(error))) => {
                billing_resolution.release_credit_lease().await;
                drop_cancellation_guard.disarm();
                let proxy_error = materialize_dispatch_permission_error(error);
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
            public_model_identity,
            channel_api,
            response,
            &url,
            api_key_request_lease,
            downstream_protocol,
            upstream_protocol,
            response_mode,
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
            app_state.transform_context(),
            app_state.sensitive_content().as_ref(),
            &cancellation,
            evidence_context,
            app_state.artifact_writer().as_ref(),
            public_model_identity.as_deref(),
            channel_api,
            response,
            &url,
            api_key_request_lease,
            response_mode,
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
    use cyder_domain::request_evidence::BillingDiagnosticReasonV1;
    use std::{future::pending, time::Duration};

    use axum::http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE};
    use tokio::time::Instant;

    use super::{
        BillingLookupError, ProxySendDeadline, billing_diagnostic_reason,
        billing_preflight_proxy_error, is_sse_response, resolve_accounting_context_before_dispatch,
    };
    use {
        crate::proxy::{ProxyErrorCode, TimeoutPhase, cancellation::ProxyCancellationContext},
        crate::service::{
            billing_context::{BillingPreflightFailure, BillingPreflightFailureKind},
            runtime::credit::{CreditRuntimeFacts, CreditRuntimeRevision, CreditRuntimeSnapshot},
        },
        cyder_domain::credit::AccountCurrency,
        cyder_domain::enums::CreditAccountStatus,
    };

    fn exhausted_failure(
        available_amount_picos: i64,
        next_replenishment_at: Option<i64>,
    ) -> BillingPreflightFailure {
        BillingPreflightFailure {
            kind: BillingPreflightFailureKind::CreditBalanceExhausted,
            credit_snapshot: Some(CreditRuntimeSnapshot {
                facts: CreditRuntimeFacts {
                    account_id: 1,
                    user_id: 2,
                    currency: AccountCurrency::Usd,
                    status: CreditAccountStatus::Open,
                    revision: CreditRuntimeRevision {
                        projection: 3,
                        account: 4,
                    },
                    available_amount_picos,
                    consumed_amount_picos: 0,
                    unknown_exposure_count: 0,
                    updated_at: 1,
                },
                verified_at: 1,
                in_flight_count: 0,
            }),
            next_replenishment_at,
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

    #[test]
    fn billing_errors_map_to_stable_public_contracts_and_retry_boundaries() {
        let known =
            billing_preflight_proxy_error(&exhausted_failure(-1_500_000, Some(2_001)), 1_000);
        assert_eq!(known.code(), ProxyErrorCode::CreditBalanceExhausted);
        assert_eq!(known.status_code(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            known
                .response_hints()
                .credit_balance()
                .unwrap()
                .available_amount_micros(),
            -2
        );
        assert_eq!(
            known
                .response_hints()
                .retry_after()
                .map(|value| value.get()),
            Some(2)
        );

        let unknown = billing_preflight_proxy_error(&exhausted_failure(0, None), 1_000);
        assert_eq!(unknown.response_hints().retry_after(), None);
        assert_eq!(
            unknown
                .response_hints()
                .credit_balance()
                .unwrap()
                .next_replenishment_at(),
            None
        );

        let past = billing_preflight_proxy_error(&exhausted_failure(-500_000, Some(999)), 1_000);
        assert_eq!(
            past.response_hints().retry_after().map(|value| value.get()),
            Some(1)
        );
        assert_eq!(
            past.response_hints()
                .credit_balance()
                .unwrap()
                .available_amount_micros(),
            -1
        );

        let failures = [
            (
                BillingPreflightFailureKind::MissingRateCardBinding,
                BillingDiagnosticReasonV1::RateCardNotReady,
            ),
            (
                BillingPreflightFailureKind::MissingRateCardVersion,
                BillingDiagnosticReasonV1::RateCardNotReady,
            ),
            (
                BillingPreflightFailureKind::GlobalFxMissing,
                BillingDiagnosticReasonV1::FxRateMissing,
            ),
            (
                BillingPreflightFailureKind::FxPairMissing,
                BillingDiagnosticReasonV1::FxPairMissing,
            ),
            (
                BillingPreflightFailureKind::CreditUnavailable,
                BillingDiagnosticReasonV1::CreditStateUnavailable,
            ),
        ];
        for (kind, diagnostic_reason) in failures {
            let failure = BillingPreflightFailure::new(kind);
            let error = billing_preflight_proxy_error(&failure, 1_000);
            assert_eq!(error.code(), ProxyErrorCode::BillingServiceUnavailable);
            assert_eq!(error.status_code(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(
                error.public_message(),
                "The service is temporarily unavailable."
            );
            assert_eq!(error.response_hints().credit_balance(), None);
            assert_eq!(billing_diagnostic_reason(kind), diagnostic_reason);
        }

        let registry = BillingDiagnosticReasonV1::ALL
            .map(BillingDiagnosticReasonV1::as_str)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(registry.len(), BillingDiagnosticReasonV1::ALL.len());
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_metered_billing_lookup_fails_closed_within_its_bound() {
        let cancellation = ProxyCancellationContext::new();
        let now = Instant::now();
        let error = match resolve_accounting_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_secs(60), Duration::from_secs(300)),
            async {
                tokio::time::timeout(Duration::from_secs(1), pending::<()>())
                    .await
                    .map_err(|_| {
                        BillingPreflightFailure::new(BillingPreflightFailureKind::LookupTimeout)
                    })
            },
        )
        .await
        {
            Ok(_) => panic!("billing lookup timeout must fail closed"),
            Err(error) => error,
        };

        assert!(matches!(
            error,
            BillingLookupError::Preflight(failure)
                if failure.kind.as_str() == "lookup_timeout"
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn proxy_request_deadline_stops_rating_lookup_before_dispatch() {
        let cancellation = ProxyCancellationContext::new();
        let now = Instant::now();
        let error = match resolve_accounting_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_millis(500), Duration::from_secs(5)),
            pending::<Result<(), BillingPreflightFailure>>(),
        )
        .await
        {
            Ok(_) => panic!("proxy deadline must supervise billing lookup"),
            Err(BillingLookupError::Proxy(error)) => error,
            Err(BillingLookupError::Preflight(_)) => panic!("expected proxy deadline"),
        };

        assert_eq!(error.code(), ProxyErrorCode::UpstreamTimeoutError);
        assert_eq!(error.timeout_phase(), Some(TimeoutPhase::RequestSend));
    }

    #[tokio::test]
    async fn client_cancellation_stops_pending_rating_lookup() {
        let cancellation = ProxyCancellationContext::new();
        cancellation.cancel_now("client disconnected during rating lookup");
        let now = Instant::now();
        let error = match resolve_accounting_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_secs(60), Duration::from_secs(300)),
            pending::<Result<(), BillingPreflightFailure>>(),
        )
        .await
        {
            Ok(_) => panic!("client cancellation must stop billing lookup"),
            Err(BillingLookupError::Proxy(error)) => error,
            Err(BillingLookupError::Preflight(_)) => panic!("expected cancellation"),
        };

        assert_eq!(error.code(), ProxyErrorCode::ClientCancelledError);
    }

    #[tokio::test(start_paused = true)]
    async fn accounting_non_wallet_lookup_timeout_can_finish_before_hard_deadline() {
        let cancellation = ProxyCancellationContext::new();
        let now = Instant::now();
        let result = resolve_accounting_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_secs(2), Duration::from_secs(5)),
            async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok::<_, BillingPreflightFailure>(
                    cyder_domain::cost::rating::v6::PricingUnavailableReason::LookupTimeout,
                )
            },
        )
        .await;
        assert!(matches!(
            result,
            Ok(cyder_domain::cost::rating::v6::PricingUnavailableReason::LookupTimeout)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn accounting_hard_deadline_never_degrades_into_an_unavailable_price() {
        let cancellation = ProxyCancellationContext::new();
        let now = Instant::now();
        let result = resolve_accounting_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(now, Duration::from_millis(500), Duration::from_secs(5)),
            pending::<Result<(), BillingPreflightFailure>>(),
        )
        .await;
        let Err(BillingLookupError::Proxy(error)) = result else {
            panic!("hard deadline must terminate the request");
        };
        assert_eq!(error.code(), ProxyErrorCode::UpstreamTimeoutError);
        assert_eq!(error.timeout_phase(), Some(TimeoutPhase::RequestSend));
    }

    #[tokio::test]
    async fn accounting_cancellation_wins_even_if_price_resolution_is_ready() {
        let cancellation = ProxyCancellationContext::new();
        cancellation.cancel_now("cancel accounting before dispatch");
        let result = resolve_accounting_context_before_dispatch(
            &cancellation,
            ProxySendDeadline::new(
                Instant::now(),
                Duration::from_secs(2),
                Duration::from_secs(5),
            ),
            async { Ok::<_, BillingPreflightFailure>(()) },
        )
        .await;
        let Err(BillingLookupError::Proxy(error)) = result else {
            panic!("cancelled request cannot dispatch");
        };
        assert_eq!(error.code(), ProxyErrorCode::ClientCancelledError);
    }
}
