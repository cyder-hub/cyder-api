use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};

use axum::{
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE},
};
use cyder_domain::{
    channel::ChannelApiIdentity,
    enums::{DownstreamProtocol, ExecutionStage, RequestOperation, RequestStreamMode},
    model_diagnostics::{
        DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION, DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId,
        DiagnosticEntryKind, DiagnosticRequestContext, DiagnosticRequestContextInput,
        diagnostic_case,
    },
    request_evidence::{ApiKeySnapshot, ArtifactKindV4},
};
use serde_json::Value;
use thiserror::Error;

use crate::{
    proxy::{
        ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
        cancellation::ProxyCancellationContext,
        conversation::{ConversationExecutionInput, execute_conversation_proxy},
        images::{
            ImagesExecutionInput, ParsedImagesProxyRequest, execute_images_proxy,
            hold_image_lease_until_body_completion, parse_images_downstream_request,
        },
        pipeline::{ProxyPipelineContext, execution_plan_build_error},
        request::{ParsedProxyRequest, parse_json_request},
        request_context::{ProxyRequestContext, ProxyRequestControl, ProxyRouteMetadata},
        runtime::{
            log_writer::{finish_request_evidence_error, finish_request_evidence_error_async},
            route_resolver::{
                DiagnosticExecutionTargetInput, ExecutionPlanBuildError,
                build_diagnostic_execution_plan, resolve_diagnostic_execution_target,
            },
        },
        utility::{UtilityExecutionInput, UtilityOperation, execute_utility_proxy},
    },
    service::{
        app_state::AppState,
        cache::types::CacheApiKey,
        lifecycle::{ProxyRequestRegistrationError, RequestCancellation},
        model_diagnostics::{DiagnosticConsumerIdentityError, DiagnosticConsumerIdentityResolver},
        request_evidence::{
            RequestCompletionReceipt, RequestCompletionSubscriptionError,
            RequestCompletionWaitError, RequestEvidenceHandle, RequestEvidenceStart,
            RequestEvidenceTimingFacts,
        },
    },
};

#[derive(Clone)]
pub(crate) struct DiagnosticRequestCancellation {
    cancellation: RequestCancellation,
    consumer_binding: Option<DiagnosticConsumerBinding>,
    #[cfg(test)]
    response_body_ready: Arc<AtomicBool>,
    #[cfg(test)]
    response_body_ready_notify: Arc<tokio::sync::Notify>,
    #[cfg(test)]
    before_second_request_gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    #[cfg(test)]
    before_completion_wait_gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
}

#[derive(Clone, Copy)]
struct DiagnosticConsumerBinding {
    api_key_id: i64,
    api_key_revision: i64,
}

impl DiagnosticRequestCancellation {
    pub(crate) fn new() -> Self {
        Self {
            cancellation: RequestCancellation::new(),
            consumer_binding: None,
            #[cfg(test)]
            response_body_ready: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            response_body_ready_notify: Arc::new(tokio::sync::Notify::new()),
            #[cfg(test)]
            before_second_request_gate: None,
            #[cfg(test)]
            before_completion_wait_gate: None,
        }
    }

    pub(crate) fn bind_consumer(mut self, api_key_id: i64, api_key_revision: i64) -> Self {
        self.consumer_binding = Some(DiagnosticConsumerBinding {
            api_key_id,
            api_key_revision,
        });
        self
    }

    #[cfg(test)]
    pub(crate) fn with_test_gates(
        before_second_request_gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
        before_completion_wait_gate: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    ) -> Self {
        Self {
            before_second_request_gate,
            before_completion_wait_gate,
            ..Self::new()
        }
    }

    pub(crate) fn cancel(&self) -> bool {
        self.cancellation.cancel_client()
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancellation.cause().is_some()
    }

    fn proxy_context(&self) -> ProxyCancellationContext {
        ProxyCancellationContext::from_request_cancellation(self.cancellation.clone())
    }

    #[cfg(test)]
    fn mark_response_body_ready(&self) {
        self.response_body_ready.store(true, Ordering::Release);
        self.response_body_ready_notify.notify_waiters();
    }

    #[cfg(test)]
    async fn wait_until_response_body_ready(&self) {
        while !self.response_body_ready.load(Ordering::Acquire) {
            self.response_body_ready_notify.notified().await;
        }
    }

    #[cfg(test)]
    pub(crate) async fn wait_before_second_request_for_test(&self) {
        if let Some((entered, release)) = &self.before_second_request_gate {
            entered.notify_one();
            release.notified().await;
        }
    }

    #[cfg(test)]
    async fn wait_before_completion_receipt_for_test(&self) {
        if let Some((entered, release)) = &self.before_completion_wait_gate {
            entered.notify_one();
            release.notified().await;
        }
    }
}

pub(crate) struct DiagnosticConversationInput {
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) credential_id: i64,
    pub(crate) api: ChannelApiIdentity,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) is_stream: bool,
    pub(crate) requested_patch_suffix: Option<String>,
    pub(crate) step_ordinal: u8,
    pub(crate) request: Value,
    pub(crate) completion_deadline: tokio::time::Instant,
    pub(crate) cancellation: DiagnosticRequestCancellation,
}

pub(crate) struct DiagnosticUtilityInput {
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) credential_id: i64,
    pub(crate) api: ChannelApiIdentity,
    pub(crate) operation: UtilityOperation,
    pub(crate) requested_patch_suffix: Option<String>,
    pub(crate) step_ordinal: u8,
    pub(crate) request: Value,
    pub(crate) completion_deadline: tokio::time::Instant,
    pub(crate) cancellation: DiagnosticRequestCancellation,
}

pub(crate) struct DiagnosticImagesInput {
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) credential_id: i64,
    pub(crate) api: ChannelApiIdentity,
    pub(crate) operation: RequestOperation,
    pub(crate) is_stream: bool,
    pub(crate) requested_patch_suffix: Option<String>,
    pub(crate) step_ordinal: u8,
    pub(crate) content_type: String,
    pub(crate) body: Bytes,
    pub(crate) completion_deadline: tokio::time::Instant,
    pub(crate) cancellation: DiagnosticRequestCancellation,
}

enum DiagnosticExecutionPayload {
    Conversation {
        downstream_protocol: DownstreamProtocol,
        is_stream: bool,
        request: Value,
    },
    Utility {
        operation: UtilityOperation,
        request: Value,
    },
    Images {
        operation: RequestOperation,
        is_stream: bool,
        content_type: String,
        body: Bytes,
    },
}

impl DiagnosticExecutionPayload {
    fn operation(&self) -> RequestOperation {
        match self {
            Self::Conversation { .. } => RequestOperation::Conversation,
            Self::Utility { operation, .. } => operation.request_operation,
            Self::Images { operation, .. } => *operation,
        }
    }

    fn downstream_protocol(&self) -> DownstreamProtocol {
        match self {
            Self::Conversation {
                downstream_protocol,
                ..
            } => *downstream_protocol,
            Self::Utility { operation, .. } => operation.downstream_protocol,
            Self::Images { .. } => DownstreamProtocol::Openai,
        }
    }

    fn is_stream(&self) -> bool {
        match self {
            Self::Conversation { is_stream, .. } | Self::Images { is_stream, .. } => *is_stream,
            Self::Utility { .. } => false,
        }
    }
}

struct DiagnosticExecutionInput {
    entry_kind: DiagnosticEntryKind,
    case_id: DiagnosticCaseId,
    provider_id: i64,
    provider_version_id: i64,
    model_id: i64,
    model_version_id: i64,
    credential_id: i64,
    api: ChannelApiIdentity,
    requested_patch_suffix: Option<String>,
    step_ordinal: u8,
    completion_deadline: tokio::time::Instant,
    cancellation: DiagnosticRequestCancellation,
    payload: DiagnosticExecutionPayload,
}

enum ParsedDiagnosticPayload {
    Conversation {
        parsed: ParsedProxyRequest,
        downstream_protocol: DownstreamProtocol,
        is_stream: bool,
        headers: HeaderMap,
    },
    Utility {
        parsed: ParsedProxyRequest,
        operation: UtilityOperation,
        headers: HeaderMap,
    },
    Images {
        parsed: ParsedImagesProxyRequest,
        operation: RequestOperation,
        is_stream: bool,
        headers: HeaderMap,
    },
}

#[derive(Debug)]
pub(crate) struct DiagnosticBufferedResponse {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Bytes,
}

#[derive(Debug)]
pub(crate) struct DiagnosticConversationOutcome {
    pub(crate) request_id: String,
    pub(crate) response: Result<DiagnosticBufferedResponse, ProxyError>,
    pub(crate) completion: Result<RequestCompletionReceipt, RequestCompletionWaitError>,
}

#[derive(Debug, Error)]
pub(crate) enum DiagnosticConversationSetupError {
    #[error("diagnostic case and execution operation do not match")]
    OperationMismatch,
    #[error(transparent)]
    ConsumerIdentity(#[from] DiagnosticConsumerIdentityError),
    #[error("the prepared diagnostic consumer identity changed before dispatch")]
    ConsumerIdentityChanged,
    #[error(transparent)]
    ConsumerAccess(#[from] crate::service::user_model_access::UserModelAccessError),
    #[error(transparent)]
    Target(#[from] ExecutionPlanBuildError),
    #[error("gateway lifecycle rejected the diagnostic request: {0:?}")]
    Lifecycle(ProxyRequestRegistrationError),
    #[error("diagnostic request evidence could not be initialized")]
    Evidence,
    #[error("diagnostic request context could not be initialized")]
    DiagnosticContext,
    #[error(transparent)]
    CompletionSubscription(#[from] RequestCompletionSubscriptionError),
}

struct DiagnosticExecutionDropGuard {
    cancellation: ProxyCancellationContext,
    evidence: RequestEvidenceHandle,
    response_visibility: ResponseVisibilityTracker,
    armed: bool,
}

impl DiagnosticExecutionDropGuard {
    fn new(
        cancellation: ProxyCancellationContext,
        evidence: RequestEvidenceHandle,
        response_visibility: ResponseVisibilityTracker,
    ) -> Self {
        Self {
            cancellation,
            evidence,
            response_visibility,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DiagnosticExecutionDropGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.cancellation
            .cancel_now("Diagnostic request owner was dropped before completion.");
        if self.evidence.is_terminal() || self.cancellation.cancellation_cause().is_none() {
            return;
        }
        let timing = self.cancellation.timing();
        let relative = timing.relative_snapshot();
        let wall_clock = timing.snapshot();
        self.evidence.record_timing(RequestEvidenceTimingFacts {
            upstream_request_sent_at: wall_clock.upstream_request_sent_at,
            upstream_request_sent_after_ms: relative.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: relative.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: relative.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: relative.first_response_body_after_ms,
            first_token_after_ms: relative.first_token_after_ms,
            max_upstream_response_idle_ms: relative.max_upstream_response_idle_ms,
        });
        let error = self.cancellation.cancellation_error_now(
            self.cancellation.current_stage(),
            self.response_visibility.current(),
        );
        finish_request_evidence_error(&self.evidence, &error);
    }
}

pub(crate) async fn execute_diagnostic_conversation(
    app_state: Arc<AppState>,
    input: DiagnosticConversationInput,
) -> Result<DiagnosticConversationOutcome, DiagnosticConversationSetupError> {
    execute_diagnostic_request(
        app_state,
        DiagnosticExecutionInput {
            entry_kind: input.entry_kind,
            case_id: input.case_id,
            provider_id: input.provider_id,
            provider_version_id: input.provider_version_id,
            model_id: input.model_id,
            model_version_id: input.model_version_id,
            credential_id: input.credential_id,
            api: input.api,
            requested_patch_suffix: input.requested_patch_suffix,
            step_ordinal: input.step_ordinal,
            completion_deadline: input.completion_deadline,
            cancellation: input.cancellation,
            payload: DiagnosticExecutionPayload::Conversation {
                downstream_protocol: input.downstream_protocol,
                is_stream: input.is_stream,
                request: input.request,
            },
        },
    )
    .await
}

pub(crate) async fn execute_diagnostic_utility(
    app_state: Arc<AppState>,
    input: DiagnosticUtilityInput,
) -> Result<DiagnosticConversationOutcome, DiagnosticConversationSetupError> {
    execute_diagnostic_request(
        app_state,
        DiagnosticExecutionInput {
            entry_kind: input.entry_kind,
            case_id: input.case_id,
            provider_id: input.provider_id,
            provider_version_id: input.provider_version_id,
            model_id: input.model_id,
            model_version_id: input.model_version_id,
            credential_id: input.credential_id,
            api: input.api,
            requested_patch_suffix: input.requested_patch_suffix,
            step_ordinal: input.step_ordinal,
            completion_deadline: input.completion_deadline,
            cancellation: input.cancellation,
            payload: DiagnosticExecutionPayload::Utility {
                operation: input.operation,
                request: input.request,
            },
        },
    )
    .await
}

pub(crate) async fn execute_diagnostic_images(
    app_state: Arc<AppState>,
    input: DiagnosticImagesInput,
) -> Result<DiagnosticConversationOutcome, DiagnosticConversationSetupError> {
    execute_diagnostic_request(
        app_state,
        DiagnosticExecutionInput {
            entry_kind: input.entry_kind,
            case_id: input.case_id,
            provider_id: input.provider_id,
            provider_version_id: input.provider_version_id,
            model_id: input.model_id,
            model_version_id: input.model_version_id,
            credential_id: input.credential_id,
            api: input.api,
            requested_patch_suffix: input.requested_patch_suffix,
            step_ordinal: input.step_ordinal,
            completion_deadline: input.completion_deadline,
            cancellation: input.cancellation,
            payload: DiagnosticExecutionPayload::Images {
                operation: input.operation,
                is_stream: input.is_stream,
                content_type: input.content_type,
                body: input.body,
            },
        },
    )
    .await
}

async fn execute_diagnostic_request(
    app_state: Arc<AppState>,
    input: DiagnosticExecutionInput,
) -> Result<DiagnosticConversationOutcome, DiagnosticConversationSetupError> {
    let operation = input.payload.operation();
    let downstream_protocol = input.payload.downstream_protocol();
    let is_stream = input.payload.is_stream();
    if diagnostic_case(input.case_id).operation != operation {
        return Err(DiagnosticConversationSetupError::OperationMismatch);
    }
    let consumer = app_state
        .model_diagnostics()
        .resolve(chrono::Utc::now().timestamp_millis())
        .await?;
    if input.cancellation.consumer_binding.is_some_and(|binding| {
        consumer.api_key.id != binding.api_key_id
            || consumer.api_key.revision != binding.api_key_revision
    }) {
        return Err(DiagnosticConversationSetupError::ConsumerIdentityChanged);
    }
    let api_key = Arc::new(CacheApiKey::from_current_projection(consumer.api_key));
    let user_identity = crate::proxy::auth::resolve_user_identity(&app_state, &api_key)
        .await
        .map_err(|_| DiagnosticConversationSetupError::ConsumerIdentityChanged)?;
    let user_id = user_identity
        .as_ref()
        .map(cyder_domain::user::UserIdentity::user_id)
        .ok_or(DiagnosticConversationSetupError::ConsumerIdentityChanged)?;
    let access = app_state.user_model_access().trusted_lease().await?;
    let resolved_target = resolve_diagnostic_execution_target(
        &app_state,
        DiagnosticExecutionTargetInput {
            entry_kind: input.entry_kind,
            case_id: input.case_id,
            provider_id: input.provider_id,
            provider_version_id: input.provider_version_id,
            model_id: input.model_id,
            model_version_id: input.model_version_id,
            credential_id: input.credential_id,
            api: input.api,
            is_stream,
            requested_patch_suffix: input.requested_patch_suffix.clone(),
        },
    )
    .await?;

    let request_guard = app_state
        .proxy_lifecycle()
        .register_proxy_request()
        .map_err(DiagnosticConversationSetupError::Lifecycle)?;
    let request_context = Arc::new(ProxyRequestContext::from_headers_with_process_metrics(
        &HeaderMap::new(),
        downstream_protocol,
        Arc::clone(app_state.process_metrics()),
    ));
    let request_control = ProxyRequestControl::with_request_cancellation(
        request_guard.clone(),
        input.cancellation.proxy_context(),
    );
    let cancellation = request_control.cancellation();
    if !request_context.attach_request_control(request_control)
        || !request_context.attach_route_metadata(ProxyRouteMetadata {
            operation: Some(operation),
            downstream_protocol,
            initial_stream_mode: if is_stream {
                RequestStreamMode::Streaming
            } else {
                RequestStreamMode::NonStreaming
            },
        })
    {
        return Err(DiagnosticConversationSetupError::Evidence);
    }
    let evidence = RequestEvidenceHandle::try_new_supervised(
        Arc::clone(app_state.evidence_writer()),
        Arc::clone(app_state.evidence_finalizer()),
        RequestEvidenceStart {
            request_id: request_context.request_id.as_str().to_string(),
            observation: request_context.observation(),
            client_request_id: None,
            api_key: crate::service::request_evidence::RequestApiKeyIdentity::Current {
                id: api_key.id,
                credential_id: api_key.credential_id,
                name: api_key.name.clone(),
                key_mask: api_key.key_mask.clone(),
            },
            user_identity,
            client_ip: None,
            operation,
            downstream_protocol,
            stream_mode: if is_stream {
                RequestStreamMode::Streaming
            } else {
                RequestStreamMode::NonStreaming
            },
            downstream_method: "POST".to_string(),
            downstream_request_url: cyder_domain::request_evidence::v22::CapturedUrlV22::capture(
                "/internal/model-diagnostics",
            )
            .ok(),
            received_at: request_context.received_at_ms,
            received_instant: request_context.received_at_instant,
        },
    )
    .map_err(|_| DiagnosticConversationSetupError::Evidence)?;
    let diagnostic_context = DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
        schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
        request_id: evidence.request_record_id(),
        entry_kind: input.entry_kind,
        case_id: input.case_id,
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        step_ordinal: input.step_ordinal,
        selection: resolved_target.proof().clone(),
    })
    .map_err(|_| DiagnosticConversationSetupError::DiagnosticContext)?;
    if !evidence.bind_diagnostic_context(diagnostic_context)
        || !request_context.attach_evidence(evidence.clone())
    {
        return Err(DiagnosticConversationSetupError::DiagnosticContext);
    }
    let completion = evidence.subscribe_completion_receipt()?;
    let timing_origin_set = cancellation.set_timing_origin(request_context.received_at_instant);
    debug_assert!(timing_origin_set);
    let mut drop_guard = DiagnosticExecutionDropGuard::new(
        cancellation.clone(),
        evidence.clone(),
        request_context.response_visibility.clone(),
    );

    let result = execute_registered_diagnostic_request(
        &app_state,
        &api_key,
        user_id,
        access,
        resolved_target,
        &request_context,
        &evidence,
        &cancellation,
        input.payload,
        &input.cancellation,
    )
    .await;
    if let Err(error) = &result
        && !evidence.is_terminal()
    {
        finish_request_evidence_error_async(&evidence, error).await;
    }
    #[cfg(test)]
    input
        .cancellation
        .wait_before_completion_receipt_for_test()
        .await;
    let completion = completion.wait_until(input.completion_deadline).await;
    request_guard.complete();
    drop_guard.disarm();
    Ok(DiagnosticConversationOutcome {
        request_id: request_context.request_id.as_str().to_string(),
        response: result,
        completion,
    })
}

async fn execute_registered_diagnostic_request(
    app_state: &Arc<AppState>,
    api_key: &Arc<CacheApiKey>,
    user_id: i64,
    access: crate::service::user_model_access::UserModelAccessLease,
    resolved_target: super::super::runtime::route_resolver::ResolvedDiagnosticExecutionTarget,
    request_context: &Arc<ProxyRequestContext>,
    evidence: &RequestEvidenceHandle,
    cancellation: &ProxyCancellationContext,
    payload: DiagnosticExecutionPayload,
    _diagnostic_cancellation: &DiagnosticRequestCancellation,
) -> Result<DiagnosticBufferedResponse, ProxyError> {
    if cancellation.is_cancelled() {
        return Err(cancellation
            .cancellation_error_now(cancellation.current_stage(), ResponseVisibility::NotVisible));
    }
    let mut image_lease = if matches!(
        payload.operation(),
        RequestOperation::ImageGeneration | RequestOperation::ImageEdit
    ) {
        Some(acquire_image_lease(app_state)?)
    } else {
        None
    };
    cancellation.set_stage(ExecutionStage::Parse);
    let parsed_payload = match payload {
        DiagnosticExecutionPayload::Conversation {
            downstream_protocol,
            is_stream,
            request,
        } => {
            let (parsed, headers) = parse_diagnostic_json(app_state, evidence, request).await?;
            ParsedDiagnosticPayload::Conversation {
                parsed,
                downstream_protocol,
                is_stream,
                headers,
            }
        }
        DiagnosticExecutionPayload::Utility { operation, request } => {
            let (parsed, headers) = parse_diagnostic_json(app_state, evidence, request).await?;
            ParsedDiagnosticPayload::Utility {
                parsed,
                operation,
                headers,
            }
        }
        DiagnosticExecutionPayload::Images {
            operation,
            is_stream,
            content_type,
            body,
        } => {
            let mut headers = HeaderMap::new();
            let content_type = HeaderValue::try_from(content_type).map_err(|_| {
                ProxyError::gateway(
                    ProxyErrorCode::InvalidRequestError,
                    ExecutionStage::Parse,
                    ResponseVisibility::NotVisible,
                    None,
                    "diagnostic Images content type is invalid",
                )
            })?;
            headers.insert(CONTENT_TYPE, content_type.clone());
            let request = axum::http::Request::builder()
                .method("POST")
                .uri("/internal/model-diagnostics")
                .header(CONTENT_TYPE, content_type)
                .body(Body::from(body))
                .map_err(|_| diagnostic_request_materialization_error())?;
            let context = ProxyPipelineContext {
                app_state: Arc::clone(app_state),
                api_key: Arc::clone(api_key),
                original_headers: headers.clone(),
                request_context: Arc::clone(request_context),
            };
            let parsed = parse_images_downstream_request(&context, request, operation).await?;
            if parsed.request().stream.unwrap_or(false) != is_stream {
                return Err(ProxyError::gateway(
                    ProxyErrorCode::InvalidRequestError,
                    ExecutionStage::Parse,
                    ResponseVisibility::NotVisible,
                    None,
                    "diagnostic Images stream mode does not match the parsed request",
                ));
            }
            ParsedDiagnosticPayload::Images {
                parsed,
                operation,
                is_stream,
                headers,
            }
        }
    };
    let request_body = match &parsed_payload {
        ParsedDiagnosticPayload::Conversation { parsed, .. }
        | ParsedDiagnosticPayload::Utility { parsed, .. } => Some(&parsed.data),
        ParsedDiagnosticPayload::Images { .. } => None,
    };
    let downstream_protocol = match &parsed_payload {
        ParsedDiagnosticPayload::Conversation {
            downstream_protocol,
            ..
        } => *downstream_protocol,
        ParsedDiagnosticPayload::Utility { operation, .. } => operation.downstream_protocol,
        ParsedDiagnosticPayload::Images { .. } => DownstreamProtocol::Openai,
    };
    let execution_plan = build_diagnostic_execution_plan(
        app_state,
        &access,
        user_id,
        evidence,
        resolved_target,
        downstream_protocol,
        request_body,
    )
    .map_err(execution_plan_build_error)?;
    drop(access);
    if execution_plan.target.requires_image_resources && image_lease.is_none() {
        image_lease = Some(acquire_image_lease(app_state)?);
    }
    let is_stream = match &parsed_payload {
        ParsedDiagnosticPayload::Conversation { is_stream, .. }
        | ParsedDiagnosticPayload::Images { is_stream, .. } => *is_stream,
        ParsedDiagnosticPayload::Utility { .. } => false,
    };
    let response = match parsed_payload {
        ParsedDiagnosticPayload::Conversation {
            parsed,
            downstream_protocol,
            is_stream,
            headers,
        } => {
            execute_conversation_proxy(
                Arc::clone(app_state),
                ConversationExecutionInput {
                    cancellation: cancellation.clone(),
                    api_key: Arc::clone(api_key),
                    downstream_protocol,
                    execution_plan,
                    is_stream,
                    original_headers: headers,
                    request_context: Arc::clone(request_context),
                    parsed_request: parsed,
                },
            )
            .await?
        }
        ParsedDiagnosticPayload::Utility {
            parsed,
            operation,
            headers,
        } => {
            execute_utility_proxy(
                Arc::clone(app_state),
                UtilityExecutionInput {
                    cancellation: cancellation.clone(),
                    api_key: Arc::clone(api_key),
                    operation,
                    execution_plan,
                    original_headers: headers,
                    request_context: Arc::clone(request_context),
                    parsed_request: parsed,
                },
            )
            .await?
        }
        ParsedDiagnosticPayload::Images {
            parsed,
            operation,
            headers,
            ..
        } => {
            execute_images_proxy(
                Arc::clone(app_state),
                ImagesExecutionInput {
                    cancellation: cancellation.clone(),
                    api_key: Arc::clone(api_key),
                    operation,
                    execution_plan,
                    original_headers: headers,
                    request_context: Arc::clone(request_context),
                    parsed_request: parsed,
                },
            )
            .await?
        }
    };
    let response = match image_lease {
        Some(lease) => hold_image_lease_until_body_completion(response, lease),
        None => response,
    };
    #[cfg(test)]
    _diagnostic_cancellation.mark_response_body_ready();
    buffer_diagnostic_response(
        app_state,
        request_context,
        cancellation,
        response,
        is_stream,
    )
    .await
}

async fn parse_diagnostic_json(
    app_state: &Arc<AppState>,
    evidence: &RequestEvidenceHandle,
    request: Value,
) -> Result<(ParsedProxyRequest, HeaderMap), ProxyError> {
    let body = serde_json::to_vec(&request).map_err(|_| {
        ProxyError::gateway(
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            None,
            "diagnostic request template could not be encoded",
        )
    })?;
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/internal/model-diagnostics")
        .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
        .body(Body::from(body))
        .map_err(|_| diagnostic_request_materialization_error())?;
    let parse_outcome = parse_json_request(
        request,
        app_state.max_body_size(),
        evidence.request_record_id(),
        app_state.artifact_writer().as_ref(),
    )
    .await?;
    let (parsed_request, artifact_capture) = parse_outcome.into_parts();
    if !evidence.record_artifact_capture(ArtifactKindV4::DownstreamRequest, artifact_capture) {
        return Err(ProxyError::gateway(
            ProxyErrorCode::ServerError,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            None,
            "diagnostic request Artifact ownership could not be attached",
        ));
    }
    let parsed_request = parsed_request?;
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok((parsed_request, headers))
}

fn diagnostic_request_materialization_error() -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ServerError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        None,
        "diagnostic request could not be materialized",
    )
}

fn acquire_image_lease(
    app_state: &Arc<AppState>,
) -> Result<crate::service::image_admission::ImageGenerationLease, ProxyError> {
    app_state
        .image_generation_admission()
        .try_acquire()
        .map_err(|_| {
            ProxyError::gateway(
                ProxyErrorCode::ImageCapacityUnavailable,
                ExecutionStage::Governance,
                ResponseVisibility::NotVisible,
                None,
                "process image generation capacity is full",
            )
        })
}

async fn buffer_diagnostic_response(
    app_state: &Arc<AppState>,
    request_context: &Arc<ProxyRequestContext>,
    cancellation: &ProxyCancellationContext,
    response: axum::response::Response,
    is_stream: bool,
) -> Result<DiagnosticBufferedResponse, ProxyError> {
    let (parts, body) = response.into_parts();
    let limit = if is_stream {
        app_state
            .infra()
            .proxy_request_config()
            .sse_response
            .downstream_body_limit_bytes
    } else {
        app_state
            .infra()
            .proxy_request_config()
            .non_stream_response
            .decoded_body_limit_bytes
    };
    let body = to_bytes(body, limit).await.map_err(|_| {
        if cancellation.is_cancelled() {
            cancellation.cancellation_error_now(
                cancellation.current_stage(),
                request_context.response_visibility.current(),
            )
        } else {
            ProxyError::gateway(
                ProxyErrorCode::UpstreamResponseError,
                ExecutionStage::UpstreamResponse,
                request_context.response_visibility.current(),
                None,
                "diagnostic response body could not be consumed to a terminal frame",
            )
        }
    })?;
    Ok(DiagnosticBufferedResponse {
        status: parts.status,
        headers: parts.headers,
        body,
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
