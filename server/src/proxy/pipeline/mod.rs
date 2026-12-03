use cyder_domain::request_evidence::ArtifactKind;
use cyder_domain::user::UserIdentity;
use std::{future::Future, sync::Arc};

use axum::{body::Body, extract::Request, http::HeaderMap, response::Response};

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
    auth::{
        authenticate_anthropic_request, authenticate_gemini_request, authenticate_openai_request,
    },
    cancellation::ProxyCancellationContext,
    conversation::{
        ConversationExecutionInput, execute_conversation_proxy, extract_model_from_request,
    },
    images::{
        ImagesExecutionInput, execute_images_proxy, hold_image_lease_until_body_completion,
        parse_images_downstream_request,
    },
    models::{execute_models_operation, prepare_models_operation},
    request::{ParsedProxyRequest, parse_json_request},
    request_context::{ProxyRequestContext, ProxyRequestControl, ProxyRouteMetadata},
    request_query::ProxyQuery,
    response_materializer::{DownstreamArtifactApplicability, materialize_error_response},
    runtime::{
        log_writer::{
            finish_request_evidence_error, finish_request_evidence_error_async,
            record_request_evidence_timing,
        },
        route_resolver::{ExecutionPlan, ExecutionPlanBuildError, build_execution_plan},
    },
    utility::{UtilityExecutionInput, UtilityOperation, execute_utility_proxy},
};
use {
    crate::ingress::client_identity::ClientIdentity,
    crate::service::{
        app_state::AppState,
        cache::types::CacheApiKey,
        request_evidence::{RequestEvidenceHandle, RequestEvidenceStart},
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, RequestOperation, RequestStreamMode,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuthenticationStrategy {
    OpenaiCompatible,
    Anthropic,
    Gemini,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ModelSource {
    RequestBodyField,
    Fixed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StreamMode {
    RequestBodyField,
    Fixed(bool),
}

#[derive(Clone, Debug)]
pub(super) struct ConversationOperation {
    pub downstream_protocol: DownstreamProtocol,
    pub model_source: ModelSource,
    pub stream_mode: StreamMode,
}

#[derive(Clone, Debug)]
pub(super) struct UtilityPipelineOperation {
    pub operation: UtilityOperation,
    pub model_source: ModelSource,
}

#[derive(Clone, Debug)]
pub(super) struct ModelsOperation {
    pub downstream_protocol: DownstreamProtocol,
    pub action: ModelsAction,
}

#[derive(Clone, Debug)]
pub(super) enum ModelsAction {
    List,
    Retrieve { model_id: String },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ImagesPipelineOperation {
    pub operation: RequestOperation,
}

#[derive(Clone, Debug)]
pub(super) enum ProxyOperation {
    Conversation(ConversationOperation),
    Images(ImagesPipelineOperation),
    Utility(UtilityPipelineOperation),
    Models(ModelsOperation),
    PendingGemini(Result<Box<ProxyOperation>, ProxyError>),
}

pub(super) struct ProxyPipelineContext {
    pub app_state: Arc<AppState>,
    pub api_key: Arc<CacheApiKey>,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
}

/// Owns the terminal evidence edge while the authenticated operation future is alive.
/// Axum can drop that future when the downstream connection disappears, so cleanup
/// must be synchronous and request-scoped rather than relying on control returning
/// from the operation await.
struct RequestEvidenceDropFinalizer {
    cancellation: ProxyCancellationContext,
    evidence: RequestEvidenceHandle,
    response_visibility: ResponseVisibilityTracker,
    armed: bool,
}

impl RequestEvidenceDropFinalizer {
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

impl Drop for RequestEvidenceDropFinalizer {
    fn drop(&mut self) {
        if !self.armed || self.evidence.is_terminal() {
            return;
        }

        let reason = "Client disconnected before proxy request completed.";
        self.cancellation.cancel_now(reason);
        if self.cancellation.cancellation_cause().is_none() {
            return;
        }
        let error = self.cancellation.cancellation_error_now(
            self.cancellation.current_stage(),
            self.response_visibility.current(),
        );
        record_request_evidence_timing(&self.evidence, &self.cancellation.timing());
        finish_request_evidence_error(&self.evidence, &error);
    }
}

pub(super) struct OperationAdapter {
    auth: AuthenticationStrategy,
    operation: ProxyOperation,
    route_metadata: ProxyRouteMetadata,
}

impl OperationAdapter {
    fn new(
        auth: AuthenticationStrategy,
        operation: ProxyOperation,
        route_metadata: ProxyRouteMetadata,
    ) -> Self {
        Self {
            auth,
            operation,
            route_metadata,
        }
    }

    pub(super) fn openai_generation(downstream_protocol: DownstreamProtocol) -> Self {
        Self::new(
            AuthenticationStrategy::for_downstream_protocol(downstream_protocol),
            ProxyOperation::Conversation(ConversationOperation {
                downstream_protocol,
                model_source: ModelSource::RequestBodyField,
                stream_mode: StreamMode::RequestBodyField,
            }),
            ProxyRouteMetadata {
                operation: Some(RequestOperation::Conversation),
                downstream_protocol,
                initial_stream_mode: RequestStreamMode::Unknown,
            },
        )
    }

    pub(super) fn fixed_generation(
        auth: AuthenticationStrategy,
        downstream_protocol: DownstreamProtocol,
        model_name: String,
        is_stream: bool,
    ) -> Self {
        Self::new(
            auth,
            ProxyOperation::Conversation(ConversationOperation {
                downstream_protocol,
                model_source: ModelSource::Fixed(model_name),
                stream_mode: StreamMode::Fixed(is_stream),
            }),
            ProxyRouteMetadata {
                operation: Some(RequestOperation::Conversation),
                downstream_protocol,
                initial_stream_mode: if is_stream {
                    RequestStreamMode::Streaming
                } else {
                    RequestStreamMode::NonStreaming
                },
            },
        )
    }

    pub(super) fn images(operation: RequestOperation) -> Self {
        debug_assert!(matches!(
            operation,
            RequestOperation::ImageGeneration | RequestOperation::ImageEdit
        ));
        Self::new(
            AuthenticationStrategy::OpenaiCompatible,
            ProxyOperation::Images(ImagesPipelineOperation { operation }),
            ProxyRouteMetadata {
                operation: Some(operation),
                downstream_protocol: DownstreamProtocol::Openai,
                initial_stream_mode: RequestStreamMode::Unknown,
            },
        )
    }

    pub(super) fn utility(auth: AuthenticationStrategy, operation: UtilityOperation) -> Self {
        let route_metadata = ProxyRouteMetadata {
            operation: Some(operation.request_operation),
            downstream_protocol: operation.downstream_protocol,
            initial_stream_mode: RequestStreamMode::NonStreaming,
        };
        Self::new(
            auth,
            ProxyOperation::Utility(UtilityPipelineOperation {
                operation,
                model_source: ModelSource::RequestBodyField,
            }),
            route_metadata,
        )
    }

    pub(super) fn fixed_model_utility(
        auth: AuthenticationStrategy,
        operation: UtilityOperation,
        model_name: String,
    ) -> Self {
        let route_metadata = ProxyRouteMetadata {
            operation: Some(operation.request_operation),
            downstream_protocol: operation.downstream_protocol,
            initial_stream_mode: RequestStreamMode::NonStreaming,
        };
        Self::new(
            auth,
            ProxyOperation::Utility(UtilityPipelineOperation {
                operation,
                model_source: ModelSource::Fixed(model_name),
            }),
            route_metadata,
        )
    }

    /// Keeps Gemini action parsing side-effect-free until the single key lookup
    /// has succeeded. Invalid actions carry no invented business operation.
    pub(super) fn pending_gemini(prepared: Result<Self, ProxyError>) -> Self {
        let route_metadata = prepared.as_ref().map_or(
            ProxyRouteMetadata {
                operation: None,
                downstream_protocol: DownstreamProtocol::Gemini,
                initial_stream_mode: RequestStreamMode::Unknown,
            },
            |adapter| adapter.route_metadata,
        );
        Self::new(
            AuthenticationStrategy::Gemini,
            ProxyOperation::PendingGemini(prepared.map(|adapter| Box::new(adapter.operation))),
            route_metadata,
        )
    }

    pub(super) fn list_models(downstream_protocol: DownstreamProtocol) -> Self {
        Self::new(
            AuthenticationStrategy::for_downstream_protocol(downstream_protocol),
            ProxyOperation::Models(ModelsOperation {
                downstream_protocol,
                action: ModelsAction::List,
            }),
            ProxyRouteMetadata {
                operation: None,
                downstream_protocol,
                initial_stream_mode: RequestStreamMode::NonStreaming,
            },
        )
    }

    pub(super) fn retrieve_model(
        downstream_protocol: DownstreamProtocol,
        model_id: String,
    ) -> Self {
        Self::new(
            AuthenticationStrategy::for_downstream_protocol(downstream_protocol),
            ProxyOperation::Models(ModelsOperation {
                downstream_protocol,
                action: ModelsAction::Retrieve { model_id },
            }),
            ProxyRouteMetadata {
                operation: None,
                downstream_protocol,
                initial_stream_mode: RequestStreamMode::NonStreaming,
            },
        )
    }

    pub(super) async fn execute(
        self,
        app_state: Arc<AppState>,
        query_params: ProxyQuery,
        request: Request<Body>,
    ) -> Result<Response<Body>, ProxyError> {
        let request_context = request
            .extensions()
            .get::<Arc<ProxyRequestContext>>()
            .cloned()
            .ok_or_else(|| {
                ProxyError::gateway(
                    ProxyErrorCode::ServerError,
                    ExecutionStage::Receive,
                    ResponseVisibility::NotVisible,
                    None,
                    "proxy request context unavailable",
                )
            })?;
        let request_control = request
            .extensions()
            .get::<ProxyRequestControl>()
            .cloned()
            .ok_or_else(|| {
                ProxyError::gateway(
                    ProxyErrorCode::ServerError,
                    ExecutionStage::Receive,
                    ResponseVisibility::NotVisible,
                    None,
                    "proxy request lifecycle control unavailable",
                )
            })?;
        let cancellation = request_control.cancellation();
        let execution = self.execute_registered(
            app_state,
            query_params,
            request,
            Arc::clone(&request_context),
            cancellation.clone(),
        );
        await_registered_execution(cancellation, request_context, execution).await
    }

    async fn execute_registered(
        self,
        app_state: Arc<AppState>,
        query_params: ProxyQuery,
        request: Request<Body>,
        request_context: Arc<ProxyRequestContext>,
        cancellation: ProxyCancellationContext,
    ) -> Result<Response<Body>, ProxyError> {
        let client_ip_addr = request
            .extensions()
            .get::<ClientIdentity>()
            .map(|identity| identity.client_ip.to_string())
            .ok_or_else(|| {
                ProxyError::gateway(
                    ProxyErrorCode::ServerError,
                    ExecutionStage::Receive,
                    ResponseVisibility::NotVisible,
                    None,
                    "client identity unavailable",
                )
            })?;
        let original_headers = request.headers().clone();
        let downstream_method = request.method().as_str().to_string();
        let downstream_request_url = cyder_domain::request_evidence::facts::CapturedUrl::capture(
            request
                .uri()
                .path_and_query()
                .map(|value| value.as_str())
                .unwrap_or_else(|| request.uri().path()),
        )
        .ok();
        if downstream_request_url.is_none() {
            crate::warn_event!(
                "persistence.request_record_normalization_rejected",
                field_kind = "downstream_request",
                reason = "invalid_or_unsafe",
            );
        }

        if !request_context.attach_route_metadata(self.route_metadata) {
            return Err(ProxyError::gateway(
                ProxyErrorCode::ServerError,
                ExecutionStage::Receive,
                ResponseVisibility::NotVisible,
                None,
                "proxy route metadata was initialized more than once",
            ));
        }
        let (api_key, user_identity) = self
            .authenticate(
                &app_state,
                &original_headers,
                &query_params,
                &request_context,
            )
            .await?;
        let operation = match self.operation {
            ProxyOperation::PendingGemini(prepared) => *prepared?,
            operation => operation,
        };
        let route_metadata = request_context
            .route_metadata()
            .expect("registered proxy route metadata should be attached");
        if let ProxyOperation::Models(operation) = &operation {
            cancellation.set_stage(ExecutionStage::Capability);
            let timing_origin_set =
                cancellation.set_timing_origin(request_context.received_at_instant);
            debug_assert!(timing_origin_set);
            let requested_id = match &operation.action {
                ModelsAction::List => None,
                ModelsAction::Retrieve { model_id } => Some(model_id.as_str()),
            };
            let prepared = prepare_models_operation(
                operation.downstream_protocol,
                &query_params,
                requested_id,
            )?;
            #[cfg(test)]
            let test_pause = request
                .extensions()
                .get::<super::models::LocalModelsPause>()
                .cloned();
            let result = execute_models_operation(
                Arc::clone(&app_state),
                api_key,
                operation.downstream_protocol,
                prepared,
                Arc::clone(&request_context),
                #[cfg(test)]
                test_pause,
            )
            .await;
            if let Ok(response) = &result {
                let status = response.status();
                let success = status.is_success();
                request_context
                    .response_visibility
                    .advance_to(ResponseVisibility::HeadersCommitted);
                request_context
                    .observation()
                    .complete(&crate::logging::RequestCompletionFacts {
                        request_status: if success {
                            cyder_domain::enums::RequestRecordStatus::Success
                        } else {
                            cyder_domain::enums::RequestRecordStatus::Error
                        },
                        stage: if success {
                            ExecutionStage::DownstreamSend
                        } else {
                            ExecutionStage::Capability
                        },
                        duration_ms: request_context
                            .received_at_instant
                            .elapsed()
                            .as_millis()
                            .min(i64::MAX as u128) as i64,
                        downstream_protocol: operation.downstream_protocol,
                        operation: None,
                        requested_response_mode: Some(RequestStreamMode::NonStreaming),
                        actual_response_mode: Some(ActualResponseMode::NonStreaming),
                        downstream_http_status: Some(status.as_u16()),
                        response_visibility: Some(ResponseVisibility::HeadersCommitted),
                        upstream_protocol: None,
                        error_code: None,
                    });
            }
            return result;
        }
        let evidence = RequestEvidenceHandle::try_new_supervised(
            Arc::clone(&app_state.evidence_writer()),
            Arc::clone(&app_state.evidence_finalizer()),
            RequestEvidenceStart {
                request_id: request_context.request_id.as_str().to_string(),
                observation: request_context.observation(),
                client_request_id: request_context
                    .client_request_id
                    .as_ref()
                    .map(|value| value.as_str().to_string()),
                identity: crate::service::request_evidence::RequestEvidenceIdentity::Consumer {
                    user: user_identity,
                    api_key: cyder_domain::request_evidence::ApiKeySnapshot {
                        id: api_key.id,
                        credential_id: api_key.credential_id,
                        name: api_key.name.clone(),
                        key_mask: api_key.key_mask.clone(),
                    },
                },
                client_ip: Some(client_ip_addr.clone()),
                operation: route_metadata
                    .operation
                    .expect("execution routes carry a business operation"),
                downstream_protocol: route_metadata.downstream_protocol,
                stream_mode: route_metadata.initial_stream_mode,
                downstream_method,
                downstream_request_url,
                received_at: request_context.received_at_ms,
                received_instant: request_context.received_at_instant,
            },
        )
        .map_err(|error| {
            ProxyError::gateway(
                ProxyErrorCode::ServerError,
                ExecutionStage::Receive,
                ResponseVisibility::NotVisible,
                None,
                format!("failed to initialize request evidence: {error}"),
            )
        })?;
        if !request_context.attach_evidence(evidence.clone()) {
            return Err(ProxyError::gateway(
                ProxyErrorCode::ServerError,
                ExecutionStage::Receive,
                ResponseVisibility::NotVisible,
                None,
                "request evidence was initialized more than once",
            ));
        }
        let context = ProxyPipelineContext {
            app_state,
            api_key,
            original_headers,
            request_context,
        };
        let timing_origin_set =
            cancellation.set_timing_origin(context.request_context.received_at_instant);
        debug_assert!(
            timing_origin_set,
            "request timing origin must be initialized exactly once"
        );

        cancellation.set_stage(ExecutionStage::Parse);
        let mut drop_finalizer = RequestEvidenceDropFinalizer::new(
            cancellation.clone(),
            evidence.clone(),
            context.request_context.response_visibility.clone(),
        );
        let context_app_state = Arc::clone(&context.app_state);
        let terminal_request_context = Arc::clone(&context.request_context);
        let result = match operation {
            ProxyOperation::Conversation(operation) => {
                execute_conversation_operation(context, cancellation, operation, request).await
            }
            ProxyOperation::Images(operation) => {
                execute_images_operation(context, cancellation, operation, request).await
            }
            ProxyOperation::Utility(operation) => {
                execute_utility_operation(context, cancellation, operation, request).await
            }
            ProxyOperation::Models(_) => unreachable!("model listing returns before Evidence"),
            ProxyOperation::PendingGemini(_) => {
                unreachable!("pending Gemini operation is resolved after authentication")
            }
        };
        let result = match result {
            Err(error) if !evidence.is_terminal() => {
                let materialized = materialize_error_response(
                    context_app_state.artifact_writer().as_ref(),
                    &evidence,
                    &terminal_request_context.request_id,
                    route_metadata.downstream_protocol,
                    DownstreamArtifactApplicability::Applicable,
                    &error,
                )
                .await;
                let terminal_error = materialized.terminal_error.unwrap_or_else(|| error.clone());
                record_request_evidence_timing(&evidence, &drop_finalizer.cancellation.timing());
                finish_request_evidence_error_async(&evidence, &terminal_error).await;
                match materialized.response {
                    Some(response) => Ok(response),
                    None => Err(terminal_error),
                }
            }
            result => result,
        };
        drop_finalizer.disarm();
        result
    }

    async fn authenticate(
        &self,
        app_state: &Arc<AppState>,
        headers: &HeaderMap,
        query_params: &ProxyQuery,
        request_context: &ProxyRequestContext,
    ) -> Result<(Arc<CacheApiKey>, UserIdentity), ProxyError> {
        let observation = request_context.observation();
        let downstream_protocol = self.route_metadata.downstream_protocol;
        let result = match self.auth {
            AuthenticationStrategy::OpenaiCompatible => {
                authenticate_openai_request(
                    headers,
                    query_params,
                    app_state,
                    &observation,
                    downstream_protocol,
                )
                .await
            }
            AuthenticationStrategy::Anthropic => {
                authenticate_anthropic_request(
                    headers,
                    query_params,
                    app_state,
                    &observation,
                    downstream_protocol,
                )
                .await
            }
            AuthenticationStrategy::Gemini => {
                authenticate_gemini_request(
                    headers,
                    query_params,
                    app_state,
                    &observation,
                    downstream_protocol,
                )
                .await
            }
        }?;

        Ok((result.api_key, result.user_identity))
    }
}

async fn await_registered_execution<F>(
    cancellation: ProxyCancellationContext,
    request_context: Arc<ProxyRequestContext>,
    execution: F,
) -> Result<Response<Body>, ProxyError>
where
    F: Future<Output = Result<Response<Body>, ProxyError>>,
{
    let cancellation_waiter = cancellation.clone();
    tokio::pin!(execution);
    tokio::select! {
        biased;
        _ = cancellation_waiter.cancelled() => {
            if request_context.evidence().is_some() {
                // Once Evidence exists, the operation owns transport, settlement,
                // and lease finalizers. Keep that owner alive so its typed
                // cancellation path can converge all facts before returning.
                execution.await
            } else {
                Err(cancellation
                    .cancellation_error(
                        cancellation.current_stage(),
                        request_context.response_visibility.current(),
                    )
                    .await)
            }
        }
        result = &mut execution => result,
    }
}

impl AuthenticationStrategy {
    fn for_downstream_protocol(downstream_protocol: DownstreamProtocol) -> Self {
        match downstream_protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => Self::OpenaiCompatible,
            DownstreamProtocol::Anthropic => Self::Anthropic,
            DownstreamProtocol::Gemini => Self::Gemini,
        }
    }
}

async fn execute_conversation_operation(
    context: ProxyPipelineContext,
    cancellation: ProxyCancellationContext,
    operation: ConversationOperation,
    request: Request<Body>,
) -> Result<Response<Body>, ProxyError> {
    cancellation.set_stage(ExecutionStage::Parse);
    let parsed_request = parse_downstream_request(&context, request).await?;
    let requested_model = resolve_model_source(&operation.model_source, &parsed_request.data)?;
    context
        .request_context
        .evidence()
        .expect("authenticated request evidence should be attached")
        .record_requested_model(&requested_model, &requested_model, None);
    let is_stream = resolve_stream_mode(operation.stream_mode, &parsed_request.data);
    context
        .request_context
        .evidence()
        .expect("authenticated request evidence should be attached")
        .record_stream_mode(if is_stream {
            RequestStreamMode::Streaming
        } else {
            RequestStreamMode::NonStreaming
        });
    cancellation.set_stage(ExecutionStage::Capability);
    let execution_plan = build_execution_plan(
        &context.app_state,
        &context.api_key,
        &context
            .request_context
            .evidence()
            .expect("authenticated request evidence should be attached"),
        &requested_model,
        operation.downstream_protocol,
        RequestOperation::Conversation,
        Some(&parsed_request.data),
        is_stream,
    )
    .await
    .map_err(|error| {
        log_execution_plan_build_failure(
            operation.downstream_protocol,
            RequestOperation::Conversation,
            &error,
        );
        execution_plan_build_error(error)
    })?;
    let image_lease = if execution_plan.target.requires_image_resources {
        Some(
            context
                .app_state
                .image_generation_admission()
                .try_acquire()
                .map_err(|_| {
                    ProxyError::gateway(
                        ProxyErrorCode::ImageCapacityUnavailable,
                        ExecutionStage::Governance,
                        ResponseVisibility::NotVisible,
                        Some("Image generation capacity is full.".to_string()),
                        "process image generation capacity is full",
                    )
                })?,
        )
    } else {
        None
    };
    log_execution_plan(RequestOperation::Conversation, &execution_plan);

    let response = execute_conversation_proxy(
        context.app_state,
        ConversationExecutionInput {
            cancellation,
            subject: crate::proxy::runtime::executor::RequestExecutionSubject::Consumer(
                context.api_key,
            ),
            downstream_protocol: operation.downstream_protocol,
            execution_plan,
            is_stream,
            original_headers: context.original_headers,
            request_context: context.request_context,
            parsed_request,
        },
    )
    .await?;
    Ok(match image_lease {
        Some(lease) => hold_image_lease_until_body_completion(response, lease),
        None => response,
    })
}

async fn execute_utility_operation(
    context: ProxyPipelineContext,
    cancellation: ProxyCancellationContext,
    operation: UtilityPipelineOperation,
    request: Request<Body>,
) -> Result<Response<Body>, ProxyError> {
    cancellation.set_stage(ExecutionStage::Parse);
    let parsed_request = parse_downstream_request(&context, request).await?;
    let requested_model = resolve_model_source(&operation.model_source, &parsed_request.data)?;
    context
        .request_context
        .evidence()
        .expect("authenticated request evidence should be attached")
        .record_requested_model(&requested_model, &requested_model, None);
    cancellation.set_stage(ExecutionStage::Capability);
    let execution_plan = build_execution_plan(
        &context.app_state,
        &context.api_key,
        &context
            .request_context
            .evidence()
            .expect("authenticated request evidence should be attached"),
        &requested_model,
        operation.operation.downstream_protocol,
        operation.operation.request_operation,
        None,
        false,
    )
    .await
    .map_err(|error| {
        log_execution_plan_build_failure(
            operation.operation.downstream_protocol,
            operation.operation.request_operation,
            &error,
        );
        execution_plan_build_error(error)
    })?;
    log_execution_plan(operation.operation.request_operation, &execution_plan);

    execute_utility_proxy(
        context.app_state,
        UtilityExecutionInput {
            cancellation,
            subject: crate::proxy::runtime::executor::RequestExecutionSubject::Consumer(
                context.api_key,
            ),
            operation: operation.operation,
            execution_plan,
            original_headers: context.original_headers,
            request_context: context.request_context,
            parsed_request,
        },
    )
    .await
}

async fn execute_images_operation(
    context: ProxyPipelineContext,
    cancellation: ProxyCancellationContext,
    operation: ImagesPipelineOperation,
    request: Request<Body>,
) -> Result<Response<Body>, ProxyError> {
    let image_lease = context
        .app_state
        .image_generation_admission()
        .try_acquire()
        .map_err(|_| {
            ProxyError::gateway(
                ProxyErrorCode::ImageCapacityUnavailable,
                ExecutionStage::Governance,
                ResponseVisibility::NotVisible,
                Some("Image generation capacity is full.".to_string()),
                "process image generation capacity is full",
            )
        })?;
    cancellation.set_stage(ExecutionStage::Parse);
    let parsed_request = parse_images_downstream_request(
        &context.app_state,
        &context.request_context,
        request,
        operation.operation,
    )
    .await?;
    let requested_model = parsed_request.request().model.clone();
    let is_stream = parsed_request.request().stream.unwrap_or(false);
    let evidence = context
        .request_context
        .evidence()
        .expect("authenticated request evidence should be attached");
    evidence.record_requested_model(&requested_model, &requested_model, None);
    evidence.record_stream_mode(if is_stream {
        RequestStreamMode::Streaming
    } else {
        RequestStreamMode::NonStreaming
    });
    cancellation.set_stage(ExecutionStage::Capability);
    let execution_plan = build_execution_plan(
        &context.app_state,
        &context.api_key,
        &evidence,
        &requested_model,
        DownstreamProtocol::Openai,
        operation.operation,
        None,
        is_stream,
    )
    .await
    .map_err(execution_plan_build_error)?;
    let response = execute_images_proxy(
        context.app_state,
        ImagesExecutionInput {
            cancellation,
            subject: crate::proxy::runtime::executor::RequestExecutionSubject::Consumer(
                context.api_key,
            ),
            execution_plan,
            original_headers: context.original_headers,
            request_context: context.request_context,
            parsed_request,
        },
    )
    .await?;
    Ok(hold_image_lease_until_body_completion(
        response,
        image_lease,
    ))
}

async fn parse_downstream_request(
    context: &ProxyPipelineContext,
    request: Request<Body>,
) -> Result<ParsedProxyRequest, ProxyError> {
    let evidence = context
        .request_context
        .evidence()
        .expect("authenticated request evidence should be attached");
    let outcome = parse_json_request(
        request,
        context.app_state.max_body_size(),
        evidence.request_record_id(),
        context.app_state.artifact_writer().as_ref(),
    )
    .await?;
    let (parsed, artifact_capture) = outcome.into_parts();
    if !evidence.record_artifact_capture(ArtifactKind::DownstreamRequest, artifact_capture) {
        crate::error_event!(
            "artifact.capture_slot_rejected",
            artifact_kind = ArtifactKind::DownstreamRequest.as_str(),
        );
    }
    parsed
}

fn log_execution_plan(operation: RequestOperation, execution_plan: &ExecutionPlan) {
    let target = &execution_plan.target;
    let logical_model_id = execution_plan
        .logical_model
        .as_ref()
        .map(|logical_model| logical_model.id);
    let logical_model_version_id = execution_plan
        .logical_model
        .as_ref()
        .map(|logical_model| logical_model.version_id);
    crate::logging::log_structured_event(
        crate::logging::StructuredEventLevel::Debug,
        "proxy.execution_plan_selected",
        &[
            ("operation", Some(operation.as_str().to_string())),
            (
                "resolution_namespace",
                Some(execution_plan.resolution_namespace.as_str().to_string()),
            ),
            (
                "logical_model_id",
                logical_model_id.map(|logical_model_id| logical_model_id.to_string()),
            ),
            (
                "logical_model_version_id",
                logical_model_version_id.map(|version_id| version_id.to_string()),
            ),
            ("provider_id", Some(target.provider.id.to_string())),
            ("model_id", Some(target.model.id.to_string())),
            (
                "channel_type",
                Some(
                    target
                        .channel_api
                        .identity()
                        .channel_type
                        .as_str()
                        .to_string(),
                ),
            ),
            (
                "downstream_protocol",
                Some(
                    crate::logging::downstream_protocol_name(target.downstream_protocol)
                        .to_string(),
                ),
            ),
            (
                "channel_api_id",
                Some(target.channel_api.identity().api_id.as_str().to_string()),
            ),
            (
                "upstream_protocol",
                Some(
                    crate::logging::upstream_protocol_name(
                        target.channel_api.request_contract().wire_protocol(),
                    )
                    .to_string(),
                ),
            ),
            (
                "selection_reason",
                Some(target.channel_api.selection_reason().as_str().to_string()),
            ),
        ],
    );
}

fn log_execution_plan_build_failure(
    downstream_protocol: DownstreamProtocol,
    operation: RequestOperation,
    error: &ExecutionPlanBuildError,
) {
    let proxy_error = execution_plan_build_error(error.clone());
    let level = match proxy_error.operator_log_level() {
        super::error::ProxyLogLevel::Debug => crate::logging::StructuredEventLevel::Debug,
        super::error::ProxyLogLevel::Error => crate::logging::StructuredEventLevel::Error,
    };
    crate::logging::log_structured_event(
        level,
        "proxy.execution_plan_build_failed",
        &[
            (
                "downstream_protocol",
                Some(crate::logging::downstream_protocol_name(downstream_protocol).to_string()),
            ),
            ("operation", Some(operation.as_str().to_string())),
            (
                "failure_kind",
                Some(execution_plan_build_error_kind(error).to_string()),
            ),
            ("error_code", Some(proxy_error.code().as_str().to_string())),
            ("stage", Some(proxy_error.stage().as_str().to_string())),
        ],
    );
}

fn execution_plan_build_error_kind(error: &ExecutionPlanBuildError) -> &'static str {
    match error {
        ExecutionPlanBuildError::InvalidModelFormat(_) => "invalid_model_format",
        ExecutionPlanBuildError::InvalidRequest(_) => "invalid_request",
        ExecutionPlanBuildError::InvalidPatch(_) => "invalid_patch",
        ExecutionPlanBuildError::PatchConfiguration(_) => "patch_configuration",
        ExecutionPlanBuildError::TargetNotFound(_) => "target_not_found",
        ExecutionPlanBuildError::AccessDenied(_) => "access_denied",
        ExecutionPlanBuildError::CapabilityMismatch(_) => "capability_mismatch",
        ExecutionPlanBuildError::UnsupportedCapability(_) => "unsupported_capability",
        ExecutionPlanBuildError::TargetInvariant(_) => "target_invariant",
        ExecutionPlanBuildError::ProviderConfiguration(_) => "provider_configuration",
        ExecutionPlanBuildError::CatalogUnavailable(_) => "catalog_unavailable",
    }
}

fn resolve_model_source(
    model_source: &ModelSource,
    request_data: &serde_json::Value,
) -> Result<String, ProxyError> {
    match model_source {
        ModelSource::RequestBodyField => Ok(extract_model_from_request(request_data)?.to_string()),
        ModelSource::Fixed(model_name) => Ok(model_name.clone()),
    }
}

pub(in crate::proxy) fn execution_plan_build_error(error: ExecutionPlanBuildError) -> ProxyError {
    let message = error.to_string();
    let (code, stage, client_diagnostic) = match error {
        ExecutionPlanBuildError::InvalidModelFormat(_) => (
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::InvalidRequest(_) => (
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Transform,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::InvalidPatch(_) => (
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Patch,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::PatchConfiguration(_) => (
            ProxyErrorCode::ProviderConfigurationError,
            ExecutionStage::Patch,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::TargetNotFound(_) => (
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::AccessDenied(_) => (
            ProxyErrorCode::PermissionError,
            ExecutionStage::Governance,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::CapabilityMismatch(_) => (
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::UnsupportedCapability(_) => (
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::TargetInvariant(_) => (
            ProxyErrorCode::ServerError,
            ExecutionStage::Capability,
            None,
        ),
        ExecutionPlanBuildError::ProviderConfiguration(_) => (
            ProxyErrorCode::ProviderConfigurationError,
            ExecutionStage::Capability,
            Some(message.clone()),
        ),
        ExecutionPlanBuildError::CatalogUnavailable(_) => (
            ProxyErrorCode::ServerError,
            ExecutionStage::Capability,
            None,
        ),
    };
    ProxyError::gateway(
        code,
        stage,
        ResponseVisibility::NotVisible,
        client_diagnostic,
        message,
    )
}

fn resolve_stream_mode(stream_mode: StreamMode, request_data: &serde_json::Value) -> bool {
    match stream_mode {
        StreamMode::RequestBodyField => request_data
            .get("stream")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        StreamMode::Fixed(is_stream) => is_stream,
    }
}

#[cfg(test)]
mod tests;
