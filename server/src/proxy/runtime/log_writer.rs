use std::sync::Arc;

use axum::http::StatusCode;
use chrono::Utc;
use tokio::sync::{Mutex as TokioMutex, oneshot};

use crate::{
    cost::UsageNormalization,
    proxy::{
        ProxyError, ProxyErrorCode,
        logging::{
            RequestEvidenceContext, RequestEvidenceStatus, record_request_completion,
            request_evidence_summaries,
        },
        request_context::ProxyRequestContext,
        runtime::route_resolver::{ExecutionTarget, SourceSelectionReason},
    },
    schema::enum_def::{DownstreamProtocol, ResponseVisibility},
    service::{
        app_state::AppState,
        cache::types::{CacheApiKey, CacheCostCatalogVersion},
        provider_http::normalize_provider_base_url,
        request_evidence::{
            ErrorFacts, ModelSnapshot, ProviderSnapshot, RequestEvidenceFinish,
            RequestEvidenceHandle, RequestEvidenceTimingFacts, SourceSnapshot, TargetSnapshot,
            normalize_url,
        },
    },
    utils::usage::UsageInfo,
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
        &input.target.model,
        &input.target.upstream_source,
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
            provider_key: input.target.provider.provider_key.clone(),
            name: input.target.provider.name.clone(),
        },
        model: ModelSnapshot {
            id: input.target.model.id,
            name: input.target.model.model_name.clone(),
            real_model_name: real_model_name.to_string(),
            model_kind: input.target.model.model_kind,
        },
        source: Some(SourceSnapshot {
            id: input.target.upstream_source.id,
            profile_type: input.target.upstream_source.profile_type,
            base_url: source_base_url,
            upstream_protocol: input.target.upstream_protocol,
            selection_reason: input.selection_reason,
            provider_key: None,
        }),
    });
    context
}

pub(in crate::proxy) fn finalize_request_failure_context(
    context: &mut RequestEvidenceContext,
    proxy_error: &ProxyError,
) {
    context.completed_at = Some(Utc::now().timestamp_millis());
    context.overall_status = if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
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
    app_state: &Arc<AppState>,
    evidence_context: RequestEvidenceContext,
) -> bool {
    record_completion_once(app_state, evidence_context).await
}

async fn record_completion_once(
    app_state: &Arc<AppState>,
    evidence_context: RequestEvidenceContext,
) -> bool {
    let governance_app_state = Arc::clone(app_state);
    let governance_context = evidence_context.clone();
    let mut governance_completion = None;
    let evidence_finish = finish_request_evidence_from_context(&evidence_context, || {
        governance_completion = Some(spawn_request_completion(
            governance_app_state,
            governance_context,
        ));
    })
    .await;
    if evidence_finish == RequestEvidenceFinish::AlreadyTerminal {
        return false;
    }
    if let Some(governance_completion) = governance_completion {
        let _ = governance_completion.await;
    }
    true
}

fn spawn_request_completion(
    app_state: Arc<AppState>,
    evidence_context: RequestEvidenceContext,
) -> oneshot::Receiver<()> {
    let (completed, completion) = oneshot::channel();
    app_state.infra.spawn_request_cleanup({
        let app_state = Arc::clone(&app_state);
        async move {
            record_request_completion(&app_state, evidence_context).await;
            let _ = completed.send(());
        }
    });
    completion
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
    if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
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
    if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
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
    if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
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
        context.evidence.record_timing(RequestEvidenceTimingFacts {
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
            let (usage_summary, cost_summary) = request_evidence_summaries(context);
            context
                .evidence
                .record_summaries(usage_summary, cost_summary);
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
    cost_catalog_version: Option<&CacheCostCatalogVersion>,
    overall_status: RequestEvidenceStatus,
    usage: Option<UsageInfo>,
    usage_normalization: Option<UsageNormalization>,
) {
    context.request_url = Some(url.to_string());
    context.llm_status = Some(status_code);
    context.completed_at = Some(completed_at);
    context.usage = usage;
    context.usage_normalization = usage_normalization;
    context.cost_catalog_version = cost_catalog_version.cloned();
    context.overall_status = overall_status;
}

pub(in crate::proxy) fn finalize_streaming_evidence_context(
    context: &mut RequestEvidenceContext,
    url: &str,
    status_code: StatusCode,
    completed_at: i64,
    cost_catalog_version: Option<&CacheCostCatalogVersion>,
    overall_status: RequestEvidenceStatus,
    final_error: Option<&ProxyError>,
) {
    context.request_url = Some(url.to_string());
    context.llm_status = Some(status_code);
    context.completed_at = Some(completed_at);
    context.cost_catalog_version = cost_catalog_version.cloned();
    let succeeded = overall_status == RequestEvidenceStatus::Success;
    context.overall_status = overall_status;
    if !succeeded {
        context.usage = None;
        context.usage_normalization = None;
    }
    if let Some(error) = final_error {
        apply_final_error_fact(context, error);
    }
}

pub(in crate::proxy) async fn finalize_cancelled_evidence_context(
    app_state: &Arc<AppState>,
    evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>,
    url: &str,
    status_code: Option<StatusCode>,
    cost_catalog_version: Option<&CacheCostCatalogVersion>,
    proxy_error: &ProxyError,
) -> bool {
    let mut context = evidence_context.lock().await;
    context.request_url = Some(url.to_string());
    context.llm_status = status_code;
    context.completed_at = Some(Utc::now().timestamp_millis());
    context.cost_catalog_version = cost_catalog_version.cloned();
    context.overall_status = RequestEvidenceStatus::Cancelled;
    context.usage = None;
    context.usage_normalization = None;
    apply_final_error_fact(&mut context, proxy_error);
    crate::logging::log_proxy_error_event(
        "proxy.stream_terminal_error",
        Some(context.request_id.as_str()),
        Some(context.id),
        proxy_error,
    );
    record_completion_once(app_state, context.clone()).await
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use axum::http::HeaderMap;
    use tokio::sync::Notify;

    use super::*;
    use crate::{
        config::{DatabaseIoConfig, EvidenceWriterConfig},
        database::{TestDatabase, error::PersistenceError, runtime::DatabaseWorkload},
        proxy::request_context::ProxyRequestContext,
        schema::enum_def::{
            Action, ModelKind, ProviderApiKeyMode, RequestOperation, RequestStreamMode,
            UpstreamProfileType, UpstreamProtocol,
        },
        service::{
            app_state::create_test_app_state,
            cache::types::{CacheCostComponent, CacheModel, CacheProvider, CacheUpstreamSource},
            request_evidence::{
                ApiKeySnapshot, EvidenceWriter, RequestEvidenceStart, normalize_url,
            },
        },
    };

    const API_KEY_ID: i64 = 42;

    fn evidence_start(
        request_id: &str,
        operation: RequestOperation,
        stream_mode: RequestStreamMode,
    ) -> RequestEvidenceStart {
        RequestEvidenceStart {
            request_id: request_id.to_string(),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: API_KEY_ID,
                name: "governance test key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: Some("127.0.0.1".to_string()),
            operation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode,
            downstream_method: if operation == RequestOperation::ModelsList {
                "GET".to_string()
            } else {
                "POST".to_string()
            },
            downstream_request_url: normalize_url(if operation == RequestOperation::ModelsList {
                "/ai/openai/v1/models"
            } else {
                "/ai/openai/v1/chat/completions"
            }),
            received_at: Utc::now().timestamp_millis(),
            received_instant: std::time::Instant::now(),
        }
    }

    fn api_key() -> CacheApiKey {
        CacheApiKey {
            id: API_KEY_ID,
            api_key_hash: "hash".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
            name: "governance test key".to_string(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            budget_daily_nanos: None,
            budget_daily_currency: None,
            budget_monthly_nanos: None,
            budget_monthly_currency: None,
            acl_rules: vec![],
        }
    }

    fn cost_catalog_version() -> CacheCostCatalogVersion {
        CacheCostCatalogVersion {
            id: 11,
            catalog_id: 10,
            version: "v1".to_string(),
            currency: "USD".to_string(),
            source: Some("governance-cancellation-test".to_string()),
            effective_from: 0,
            effective_until: None,
            is_enabled: true,
            components: vec![
                CacheCostComponent {
                    id: 12,
                    catalog_version_id: 11,
                    meter_key: "invoke.request_calls".to_string(),
                    charge_kind: "flat".to_string(),
                    unit_price_nanos: None,
                    flat_fee_nanos: Some(7),
                    tier_config_json: None,
                    match_attributes_json: None,
                    priority: 0,
                    description: None,
                },
                CacheCostComponent {
                    id: 13,
                    catalog_version_id: 11,
                    meter_key: "llm.input_text_tokens".to_string(),
                    charge_kind: "per_unit".to_string(),
                    unit_price_nanos: Some(3),
                    flat_fee_nanos: None,
                    tier_config_json: None,
                    match_attributes_json: None,
                    priority: 0,
                    description: None,
                },
            ],
        }
    }

    async fn wait_for_writer_snapshot(
        writer: &EvidenceWriter,
        predicate: impl Fn(&crate::service::request_evidence::EvidenceWriterSnapshot) -> bool,
    ) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if predicate(&writer.snapshot()) {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("writer snapshot condition should become true");
    }

    #[tokio::test]
    async fn cancellation_during_evidence_admission_still_records_token_and_cost_governance() {
        let database = TestDatabase::new_sqlite(
            "log-writer-governance-cancellation.sqlite",
            1,
            DatabaseIoConfig {
                max_waiters: 8,
                queue_wait_timeout_seconds: 5,
                operation_deadline_seconds: 10,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let initial_state = create_test_app_state(database.clone()).await;
        initial_state.evidence_writer.close_and_drain().await;

        let writer = Arc::new(EvidenceWriter::with_config(
            database.runtime(),
            EvidenceWriterConfig {
                queue_capacity: 1,
                max_admission_waiters: 1,
                admission_wait_timeout_ms: 60_000,
                max_buffered_bytes: 1024 * 1024,
                ..EvidenceWriterConfig::default()
            },
        ));
        let mut owned_state = (*initial_state).clone();
        owned_state.evidence_writer = Arc::clone(&writer);
        drop(initial_state);
        let app_state = Arc::new(owned_state);

        let database_started = Arc::new(Notify::new());
        let database_release = Arc::new(Notify::new());
        let database_holder = {
            let runtime = database.runtime();
            let started = Arc::clone(&database_started);
            let release = Arc::clone(&database_release);
            tokio::spawn(async move {
                runtime
                    .run(DatabaseWorkload::Foreground, move |_connection| {
                        Box::pin(async move {
                            started.notify_one();
                            release.notified().await;
                            Ok::<(), PersistenceError>(())
                        })
                    })
                    .await
            })
        };
        database_started.notified().await;

        let first = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            evidence_start(
                "10000000-0000-4000-8000-000000000001",
                RequestOperation::ModelsList,
                RequestStreamMode::NonStreaming,
            ),
        )
        .expect("first queue filler should construct");
        assert!(first.record_actual_response(
            crate::schema::enum_def::ActualResponseMode::NonStreaming,
            Some(200),
        ));
        assert_eq!(
            first
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.in_flight == 1).await;

        let second = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            evidence_start(
                "10000000-0000-4000-8000-000000000002",
                RequestOperation::ModelsList,
                RequestStreamMode::NonStreaming,
            ),
        )
        .expect("second queue filler should construct");
        assert!(second.record_actual_response(
            crate::schema::enum_def::ActualResponseMode::NonStreaming,
            Some(200),
        ));
        assert_eq!(
            second
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );

        let request_context = ProxyRequestContext::from_headers(&HeaderMap::new());
        let evidence = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            evidence_start(
                request_context.request_id.as_str(),
                RequestOperation::Generation,
                RequestStreamMode::NonStreaming,
            ),
        )
        .expect("request evidence should construct");
        assert!(request_context.attach_evidence(evidence.clone()));

        let source = Arc::new(CacheUpstreamSource {
            id: 3,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://example.com/v1".to_string(),
            use_proxy: false,
            chat_completions_enabled: Some(true),
            chat_completions_path_override: None,
            embeddings_enabled: None,
            embeddings_path_override: None,
            rerank_enabled: None,
            rerank_path_override: None,
            is_enabled: true,
            is_default: true,
        });
        let target = ExecutionTarget {
            provider: Arc::new(CacheProvider {
                id: 1,
                provider_key: "provider".to_string(),
                name: "Provider".to_string(),
                provider_api_key_mode: ProviderApiKeyMode::Queue,
                is_enabled: true,
                upstream_sources: vec![source.as_ref().clone()],
            }),
            model: Arc::new(CacheModel {
                id: 2,
                provider_id: 1,
                model_name: "model".to_string(),
                real_model_name: Some("upstream-model".to_string()),
                model_kind: ModelKind::Chat,
                cost_catalog_id: Some(10),
                source_selection_mode: "ordered".to_string(),
                source_bindings: vec![],
                is_enabled: true,
            }),
            upstream_source: source,
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: UpstreamProtocol::Openai,
            selection_reason: SourceSelectionReason::ProtocolMatch,
            requested_patch_suffix: None,
        };
        let api_key = api_key();
        let mut evidence_context = new_request_evidence_context(RequestEvidenceContextInput {
            api_key: &api_key,
            target: &target,
            requested_model_name: "provider/model",
            base_requested_model_name: "provider/model",
            resolved_patch_suffix: None,
            request_context: &request_context,
            downstream_protocol: DownstreamProtocol::Openai,
            selection_reason: SourceSelectionReason::ProtocolMatch,
        });
        assert!(evidence.record_upstream_request(
            Some("POST".to_string()),
            normalize_url("https://example.com/v1/chat/completions"),
        ));
        assert!(evidence.record_upstream_status(200));
        let normalization = UsageNormalization {
            total_input_tokens: 10,
            input_text_tokens: 10,
            ..UsageNormalization::default()
        };
        finalize_non_streaming_evidence_context(
            &mut evidence_context,
            "https://example.com/v1/chat/completions",
            StatusCode::OK,
            Utc::now().timestamp_millis(),
            Some(&cost_catalog_version()),
            RequestEvidenceStatus::Success,
            Some(UsageInfo {
                input_tokens: 10,
                total_tokens: 10,
                ..UsageInfo::default()
            }),
            Some(normalization),
        );
        assert!(evidence.record_actual_response(
            crate::schema::enum_def::ActualResponseMode::NonStreaming,
            Some(200),
        ));

        let completion = {
            let app_state = Arc::clone(&app_state);
            tokio::spawn(async move { record_completion(&app_state, evidence_context).await })
        };
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;
        assert!(evidence.is_terminal(), "evidence CAS should already be won");

        completion.abort();
        let _ = completion.await;
        database_release.notify_one();
        database_holder
            .await
            .expect("database holder should join")
            .expect("database holder should complete");
        app_state
            .infra
            .drain_request_cleanup_tasks(Duration::from_secs(5))
            .await;

        let governance = app_state
            .api_key_governance
            .get_api_key_governance_snapshot(API_KEY_ID)
            .await
            .expect("governance snapshot should load");
        assert_eq!(governance.daily_token_count, 10);
        assert_eq!(governance.monthly_token_count, 10);
        assert_eq!(governance.daily_billed_amounts.len(), 1);
        assert_eq!(governance.daily_billed_amounts[0].currency, "USD");
        assert_eq!(governance.daily_billed_amounts[0].amount_nanos, 37);
        assert_eq!(governance.monthly_billed_amounts.len(), 1);
        assert_eq!(governance.monthly_billed_amounts[0].currency, "USD");
        assert_eq!(governance.monthly_billed_amounts[0].amount_nanos, 37);

        let report = writer.close_and_drain().await;
        assert_eq!(
            report.inserted, 3,
            "supervised finalization must survive cancellation of the response owner"
        );
        assert_eq!(report.gaps, 0);
    }
}
