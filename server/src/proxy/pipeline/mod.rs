use cyder_domain::request_evidence::{ApiKeySnapshot, ArtifactKindV4, normalize_url};
use std::{collections::HashMap, sync::Arc};

use axum::{body::Body, extract::Request, http::HeaderMap, response::Response};

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
    auth::{
        authenticate_anthropic_request, authenticate_gemini_request, authenticate_openai_request,
    },
    cancellation::ProxyCancellationContext,
    generation::{GenerationExecutionInput, execute_generation_proxy, extract_model_from_request},
    models::execute_models_listing,
    request::{ParsedProxyRequest, parse_json_request},
    request_context::{ProxyRequestContext, ProxyRouteMetadata},
    response_materializer::{DownstreamArtifactApplicability, materialize_error_response},
    runtime::{
        log_writer::{finish_request_evidence_error, finish_request_evidence_error_async},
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
pub(super) struct GenerationOperation {
    pub downstream_protocol: DownstreamProtocol,
    pub model_source: ModelSource,
    pub stream_mode: StreamMode,
}

#[derive(Clone, Debug)]
pub(super) struct UtilityPipelineOperation {
    pub operation: UtilityOperation,
    pub model_source: ModelSource,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ModelsOperation {
    pub downstream_protocol: DownstreamProtocol,
}

#[derive(Clone, Debug)]
pub(super) enum ProxyOperation {
    Generation(GenerationOperation),
    Utility(UtilityPipelineOperation),
    Models(ModelsOperation),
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
        let error = ProxyError::gateway(
            ProxyErrorCode::ClientCancelledError,
            self.cancellation.current_stage(),
            self.response_visibility.current(),
            None,
            reason,
        );
        self.cancellation.cancel_now(reason);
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
            ProxyOperation::Generation(GenerationOperation {
                downstream_protocol,
                model_source: ModelSource::RequestBodyField,
                stream_mode: StreamMode::RequestBodyField,
            }),
            ProxyRouteMetadata {
                operation: RequestOperation::Generation,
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
            ProxyOperation::Generation(GenerationOperation {
                downstream_protocol,
                model_source: ModelSource::Fixed(model_name),
                stream_mode: StreamMode::Fixed(is_stream),
            }),
            ProxyRouteMetadata {
                operation: RequestOperation::Generation,
                downstream_protocol,
                initial_stream_mode: if is_stream {
                    RequestStreamMode::Streaming
                } else {
                    RequestStreamMode::NonStreaming
                },
            },
        )
    }

    pub(super) fn utility(auth: AuthenticationStrategy, operation: UtilityOperation) -> Self {
        let route_metadata = ProxyRouteMetadata {
            operation: operation.request_operation,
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
            operation: operation.request_operation,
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

    pub(super) fn list_models(downstream_protocol: DownstreamProtocol) -> Self {
        Self::new(
            AuthenticationStrategy::for_downstream_protocol(downstream_protocol),
            ProxyOperation::Models(ModelsOperation {
                downstream_protocol,
            }),
            ProxyRouteMetadata {
                operation: RequestOperation::ModelsList,
                downstream_protocol,
                initial_stream_mode: RequestStreamMode::NonStreaming,
            },
        )
    }

    pub(super) async fn execute(
        self,
        app_state: Arc<AppState>,
        query_params: HashMap<String, String>,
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
        let downstream_request_url = normalize_url(
            request
                .uri()
                .path_and_query()
                .map(|value| value.as_str())
                .unwrap_or_else(|| request.uri().path()),
        );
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
        let api_key = self
            .authenticate(&app_state, &original_headers, &query_params)
            .await?;
        let route_metadata = request_context
            .route_metadata()
            .expect("registered proxy route metadata should be attached");
        let evidence = RequestEvidenceHandle::try_new_supervised(
            Arc::clone(&app_state.evidence_writer()),
            Arc::clone(&app_state.evidence_finalizer()),
            RequestEvidenceStart {
                request_id: request_context.request_id.as_str().to_string(),
                client_request_id: request_context
                    .client_request_id
                    .as_ref()
                    .map(|value| value.as_str().to_string()),
                api_key: ApiKeySnapshot {
                    id: api_key.id,
                    name: api_key.name.clone(),
                    key_prefix: api_key.key_prefix.clone(),
                    key_last4: api_key.key_last4.clone(),
                },
                client_ip: Some(client_ip_addr.clone()),
                operation: route_metadata.operation,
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
        #[cfg(test)]
        let cancellation = request
            .extensions()
            .get::<ProxyCancellationContext>()
            .cloned()
            .unwrap_or_else(ProxyCancellationContext::new);
        #[cfg(not(test))]
        let cancellation = ProxyCancellationContext::new();
        let timing_origin_set =
            cancellation.set_timing_origin(context.request_context.received_at_instant);
        debug_assert!(
            timing_origin_set,
            "request timing origin must be initialized exactly once"
        );

        let is_models = matches!(&self.operation, ProxyOperation::Models(_));
        cancellation.set_stage(if is_models {
            ExecutionStage::Capability
        } else {
            ExecutionStage::Parse
        });
        let mut drop_finalizer = RequestEvidenceDropFinalizer::new(
            cancellation.clone(),
            evidence.clone(),
            context.request_context.response_visibility.clone(),
        );
        let context_app_state = Arc::clone(&context.app_state);
        let terminal_request_context = Arc::clone(&context.request_context);
        let result = match self.operation {
            ProxyOperation::Generation(operation) => {
                execute_generation_operation(context, cancellation, operation, request).await
            }
            ProxyOperation::Utility(operation) => {
                execute_utility_operation(context, cancellation, operation, request).await
            }
            ProxyOperation::Models(operation) => {
                execute_models_listing(
                    context.app_state,
                    context.api_key,
                    operation.downstream_protocol,
                    context.request_context,
                )
                .await
            }
        };
        let result = match result {
            Ok(response) if is_models => {
                if !evidence.record_actual_response(
                    ActualResponseMode::NonStreaming,
                    Some(response.status().as_u16()),
                ) {
                    crate::error_event!(
                        "persistence.actual_response_not_recorded",
                        actual_response_mode = ActualResponseMode::NonStreaming.as_str(),
                        reason = "duplicate_conflict_or_terminal",
                    );
                }
                terminal_request_context
                    .response_visibility
                    .advance_to(ResponseVisibility::HeadersCommitted);
                evidence
                    .finish_success_async(ResponseVisibility::HeadersCommitted)
                    .await;
                Ok(response)
            }
            Err(error) if !evidence.is_terminal() => {
                let artifact_applicability = if is_models {
                    DownstreamArtifactApplicability::NotApplicable
                } else {
                    DownstreamArtifactApplicability::Applicable
                };
                let materialized = materialize_error_response(
                    context_app_state.artifact_writer().as_ref(),
                    &evidence,
                    &terminal_request_context.request_id,
                    route_metadata.downstream_protocol,
                    artifact_applicability,
                    &error,
                );
                let terminal_error = materialized.terminal_error.unwrap_or_else(|| error.clone());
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
        query_params: &HashMap<String, String>,
    ) -> Result<Arc<CacheApiKey>, ProxyError> {
        let result = match self.auth {
            AuthenticationStrategy::OpenaiCompatible => {
                authenticate_openai_request(headers, query_params, app_state).await
            }
            AuthenticationStrategy::Anthropic => {
                authenticate_anthropic_request(headers, app_state).await
            }
            AuthenticationStrategy::Gemini => {
                authenticate_gemini_request(headers, query_params, app_state).await
            }
        }?;

        Ok(result.api_key)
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

async fn execute_generation_operation(
    context: ProxyPipelineContext,
    cancellation: ProxyCancellationContext,
    operation: GenerationOperation,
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
        cyder_domain::model::required_model_kind(RequestOperation::Generation)
            .expect("generation is a model execution operation"),
        true,
    )
    .await
    .map_err(|error| {
        log_execution_plan_build_failure(&requested_model, &error);
        execution_plan_build_error(error)
    })?;
    log_execution_plan(&requested_model, &execution_plan);

    execute_generation_proxy(
        context.app_state,
        GenerationExecutionInput {
            cancellation,
            api_key: context.api_key,
            downstream_protocol: operation.downstream_protocol,
            execution_plan,
            is_stream,
            original_headers: context.original_headers,
            request_context: context.request_context,
            parsed_request,
        },
    )
    .await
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
    let required_model_kind = operation.operation.required_model_kind();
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
        required_model_kind,
        false,
    )
    .await
    .map_err(|error| {
        log_execution_plan_build_failure(&requested_model, &error);
        execution_plan_build_error(error)
    })?;
    log_execution_plan(&requested_model, &execution_plan);

    execute_utility_proxy(
        context.app_state,
        UtilityExecutionInput {
            cancellation,
            api_key: context.api_key,
            operation: operation.operation,
            execution_plan,
            original_headers: context.original_headers,
            request_context: context.request_context,
            parsed_request,
        },
    )
    .await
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
    if !evidence.record_artifact_capture(ArtifactKindV4::DownstreamRequest, artifact_capture) {
        crate::error_event!(
            "artifact.capture_slot_rejected",
            artifact_kind = ArtifactKindV4::DownstreamRequest.as_str(),
        );
    }
    parsed
}

fn log_execution_plan(requested_model: &str, execution_plan: &ExecutionPlan) {
    let target = &execution_plan.target;
    let logical_model_id = execution_plan
        .logical_model
        .as_ref()
        .map(|logical_model| logical_model.id);
    let logical_model_revision = execution_plan
        .logical_model
        .as_ref()
        .map(|logical_model| logical_model.revision);
    crate::debug_event!(
        "proxy.execution_plan_selected",
        requested_model = requested_model,
        resolution_namespace = execution_plan.resolution_namespace.as_str(),
        logical_model_id = logical_model_id,
        logical_model_revision = logical_model_revision,
        public_model_identity = execution_plan.public_model_identity.as_deref(),
        provider_id = target.provider.id,
        provider_key = &target.provider.provider_key,
        model_id = target.model.id,
        source_id = target.upstream_source.id,
        source_profile_type = format!("{:?}", target.upstream_source.profile_type),
        downstream_protocol = format!("{:?}", target.downstream_protocol),
        upstream_protocol = format!("{:?}", target.upstream_protocol),
        selection_reason = target.selection_reason.as_key(),
    );
}

fn log_execution_plan_build_failure(requested_model: &str, error: &ExecutionPlanBuildError) {
    if matches!(error, ExecutionPlanBuildError::TargetInvariant(_)) {
        crate::error_event!(
            "proxy.execution_plan_build_failed",
            requested_model = requested_model,
            failure_kind = "logical_target_invariant",
            error = error,
        );
    } else {
        crate::debug_event!(
            "proxy.execution_plan_build_failed",
            requested_model = requested_model,
            error = error,
        );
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

fn execution_plan_build_error(error: ExecutionPlanBuildError) -> ProxyError {
    let message = error.to_string();
    let (code, stage, client_diagnostic) = match error {
        ExecutionPlanBuildError::InvalidModelFormat(_) => (
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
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
        ExecutionPlanBuildError::ModelKindMismatch(_) => (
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
