use cyder_domain::request_evidence::{
    ErrorFacts, ModelSnapshot, ProviderSnapshot, SourceSelectionReason, SourceSnapshot,
    TargetSnapshot, normalize_url,
};
use std::sync::Arc;

use axum::http::StatusCode;
use chrono::Utc;
use tokio::sync::Mutex as TokioMutex;

use {
    crate::proxy::{
        ProxyError,
        logging::{RequestEvidenceContext, RequestEvidenceStatus},
        request_context::ProxyRequestContext,
        runtime::route_resolver::ExecutionTarget,
    },
    crate::service::{
        app_state::AppState,
        cache::types::CacheApiKey,
        provider_http::normalize_provider_base_url,
        request_evidence::{
            RequestEvidenceFinish, RequestEvidenceHandle, RequestEvidenceTimingFacts,
        },
    },
    cyder_domain::enums::{DownstreamProtocol, ResponseVisibility},
};

pub(in crate::proxy) struct RequestEvidenceContextInput<'a> {
    pub api_key: &'a CacheApiKey,
    pub target: &'a ExecutionTarget,
    pub requested_model_name: &'a str,
    pub base_requested_model_name: &'a str,
    pub resolved_patch_suffix: Option<&'a str>,
    pub request_context: &'a ProxyRequestContext,
    pub downstream_protocol: DownstreamProtocol,
    pub selection_reason: SourceSelectionReason,
}

pub(in crate::proxy) fn new_request_evidence_context(
    input: RequestEvidenceContextInput<'_>,
) -> RequestEvidenceContext {
    let mut context = RequestEvidenceContext::new(
        input.api_key,
        None,
        input.requested_model_name,
        input.request_context,
        input.downstream_protocol,
        input.target.upstream_protocol,
    );
    context
        .set_model_resolution_trace(input.base_requested_model_name, input.resolved_patch_suffix);
    context.evidence.record_requested_model(
        input.requested_model_name,
        input.base_requested_model_name,
        input.resolved_patch_suffix,
    );
    let real_model_name = input
        .target
        .model
        .real_model_name
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or(&input.target.model.model_name);
    let source_base_url = normalize_provider_base_url(&input.target.upstream_source.base_url)
        .ok()
        .and_then(|base_url| normalize_url(&base_url));
    if source_base_url.is_none() {
        crate::warn_event!(
            "persistence.request_record_normalization_rejected",
            field_kind = "source_base",
            reason = "invalid_or_unsafe",
        );
    }
    context.evidence.record_target(TargetSnapshot {
        provider: ProviderSnapshot {
            id: input.target.provider.id,
            version_id: input.target.provider.version_id,
            provider_key: input.target.provider.provider_key.clone(),
            name: input.target.provider.name.clone(),
        },
        model: ModelSnapshot {
            id: input.target.model.id,
            version_id: input.target.model.version_id,
            name: input.target.model.model_name.clone(),
            real_model_name: real_model_name.to_string(),
            model_kind: input.target.model.model_kind,
        },
        source: Some(SourceSnapshot {
            id: input.target.upstream_source.id,
            version_id: input.target.upstream_source.version_id,
            profile_type: input.target.upstream_source.profile_type,
            base_url: source_base_url,
            upstream_protocol: input.target.upstream_protocol,
            selection_reason: input.selection_reason,
            provider_credential: None,
        }),
    });
    context
}

pub(in crate::proxy) fn finalize_request_failure_context(
    context: &mut RequestEvidenceContext,
    proxy_error: &ProxyError,
) {
    context.completed_at = Some(Utc::now().timestamp_millis());
    context.overall_status = if proxy_error.code().is_cancellation() {
        RequestEvidenceStatus::Cancelled
    } else {
        RequestEvidenceStatus::Error
    };
    apply_final_error_fact(context, proxy_error);
}

pub(in crate::proxy) fn apply_final_error_fact(
    context: &mut RequestEvidenceContext,
    proxy_error: &ProxyError,
) {
    context.final_error_code = Some(proxy_error.code().as_str().to_string());
    context.final_error_message = Some(truncate(proxy_error.operator_message(), 2_000));
    context.final_error_stage = Some(proxy_error.stage());
    context.response_visibility = proxy_error.response_visibility();
    context.terminal_error = Some(proxy_error.clone());
}

fn truncate(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

pub(in crate::proxy) async fn record_completion(
    _app_state: &Arc<AppState>,
    evidence_context: RequestEvidenceContext,
) -> bool {
    record_completion_once(evidence_context).await
}

async fn record_completion_once(evidence_context: RequestEvidenceContext) -> bool {
    let evidence_finish = finish_request_evidence_from_context(&evidence_context, || {}).await;
    if evidence_finish == RequestEvidenceFinish::AlreadyTerminal {
        return false;
    }
    true
}

fn request_error_facts(proxy_error: &ProxyError) -> ErrorFacts {
    ErrorFacts::try_new(
        proxy_error.code(),
        proxy_error.status_code().as_u16(),
        proxy_error.timeout_phase(),
        proxy_error
            .response_hints()
            .retry_after()
            .map(|value| value.get()),
        proxy_error.public_message(),
    )
    .expect("typed ProxyError must map to valid RequestRecord error facts")
}

pub(in crate::proxy) fn finish_request_evidence_error(
    evidence: &RequestEvidenceHandle,
    proxy_error: &ProxyError,
) -> RequestEvidenceFinish {
    let error = request_error_facts(proxy_error);
    if proxy_error.code().is_cancellation() {
        evidence.finish_cancelled(
            proxy_error.stage(),
            proxy_error.response_visibility(),
            error,
        )
    } else {
        evidence.finish_error(
            proxy_error.stage(),
            proxy_error.response_visibility(),
            error,
        )
    }
}

pub(in crate::proxy) async fn finish_request_evidence_error_async(
    evidence: &RequestEvidenceHandle,
    proxy_error: &ProxyError,
) -> RequestEvidenceFinish {
    let error = request_error_facts(proxy_error);
    if proxy_error.code().is_cancellation() {
        evidence
            .finish_cancelled_async(
                proxy_error.stage(),
                proxy_error.response_visibility(),
                error,
            )
            .await
    } else {
        evidence
            .finish_error_async(
                proxy_error.stage(),
                proxy_error.response_visibility(),
                error,
            )
            .await
    }
}

async fn finish_request_evidence_error_async_with_terminal_hook(
    evidence: &RequestEvidenceHandle,
    proxy_error: &ProxyError,
    on_terminal: impl FnOnce(),
) -> RequestEvidenceFinish {
    let error = request_error_facts(proxy_error);
    if proxy_error.code().is_cancellation() {
        evidence
            .finish_cancelled_async_with_terminal_hook(
                proxy_error.stage(),
                proxy_error.response_visibility(),
                error,
                on_terminal,
            )
            .await
    } else {
        evidence
            .finish_error_async_with_terminal_hook(
                proxy_error.stage(),
                proxy_error.response_visibility(),
                error,
                on_terminal,
            )
            .await
    }
}

async fn finish_request_evidence_from_context(
    context: &RequestEvidenceContext,
    on_terminal: impl FnOnce(),
) -> RequestEvidenceFinish {
    let mut on_terminal = Some(on_terminal);
    if let Some(timing) = context.transport_timing.as_ref() {
        let timing = timing.relative_snapshot();
        let wall_clock = context
            .transport_timing
            .as_ref()
            .expect("transport timing exists")
            .snapshot();
        context.evidence.record_timing(RequestEvidenceTimingFacts {
            upstream_request_sent_at: wall_clock.upstream_request_sent_at,
            upstream_request_sent_after_ms: timing.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: timing.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: timing.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: timing.first_response_body_after_ms,
            first_token_after_ms: timing.first_token_after_ms,
            max_upstream_response_idle_ms: timing.max_upstream_response_idle_ms,
        });
    }

    match context.overall_status {
        RequestEvidenceStatus::Success => {
            let visibility = if context.is_stream
                && context
                    .transport_timing
                    .as_ref()
                    .and_then(|timing| timing.snapshot().first_response_body_at)
                    .is_some()
            {
                ResponseVisibility::BodyStarted
            } else {
                ResponseVisibility::HeadersCommitted
            };
            context
                .evidence
                .finish_success_async_with_terminal_hook(
                    visibility,
                    on_terminal
                        .take()
                        .expect("terminal hook should be consumed exactly once"),
                )
                .await
        }
        RequestEvidenceStatus::Error | RequestEvidenceStatus::Cancelled => {
            match context.terminal_error.as_ref() {
                Some(error) => {
                    finish_request_evidence_error_async_with_terminal_hook(
                        &context.evidence,
                        error,
                        on_terminal
                            .take()
                            .expect("terminal hook should be consumed exactly once"),
                    )
                    .await
                }
                None => {
                    let finish = context.evidence.finish_invalid_snapshot(
                        "terminal_error",
                        "error terminal requires typed error facts",
                    );
                    if finish != RequestEvidenceFinish::AlreadyTerminal {
                        on_terminal
                            .take()
                            .expect("terminal hook should be consumed exactly once")(
                        );
                    }
                    finish
                }
            }
        }
        RequestEvidenceStatus::Pending => {
            crate::error_event!(
                "persistence.request_record_pending_terminal_rejected",
                request_id = context.request_id.as_str(),
            );
            let finish = context.evidence.finish_invalid_snapshot(
                "overall_status",
                "pending request cannot become terminal evidence",
            );
            if finish != RequestEvidenceFinish::AlreadyTerminal {
                on_terminal
                    .take()
                    .expect("terminal hook should be consumed exactly once")();
            }
            finish
        }
    }
}

pub(in crate::proxy) async fn record_streaming_completion(
    app_state: &Arc<AppState>,
    evidence_context: &RequestEvidenceContext,
) {
    record_completion(app_state, evidence_context.clone()).await;
}

pub(in crate::proxy) fn finalize_non_streaming_evidence_context(
    context: &mut RequestEvidenceContext,
    url: &str,
    status_code: StatusCode,
    completed_at: i64,
    overall_status: RequestEvidenceStatus,
) {
    context.request_url = Some(url.to_string());
    context.llm_status = Some(status_code);
    context.completed_at = Some(completed_at);
    context.overall_status = overall_status;
}

pub(in crate::proxy) fn finalize_streaming_evidence_context(
    context: &mut RequestEvidenceContext,
    url: &str,
    status_code: StatusCode,
    completed_at: i64,
    overall_status: RequestEvidenceStatus,
    final_error: Option<&ProxyError>,
) {
    context.request_url = Some(url.to_string());
    context.llm_status = Some(status_code);
    context.completed_at = Some(completed_at);
    context.overall_status = overall_status;
    if let Some(error) = final_error {
        apply_final_error_fact(context, error);
    }
}

pub(in crate::proxy) async fn finalize_cancelled_evidence_context(
    _app_state: &Arc<AppState>,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: Option<StatusCode>,
    proxy_error: &ProxyError,
) -> bool {
    let mut context = evidence_context.lock().await;
    context.request_url = Some(url.to_string());
    context.llm_status = status_code;
    context.completed_at = Some(Utc::now().timestamp_millis());
    context.overall_status = RequestEvidenceStatus::Cancelled;
    apply_final_error_fact(&mut context, proxy_error);
    crate::logging::log_proxy_error_event(
        "proxy.stream_failure_observed",
        context.downstream_protocol,
        proxy_error,
    );
    record_completion_once(context.clone()).await
}

#[cfg(test)]
mod tests;
