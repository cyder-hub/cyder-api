use std::sync::Arc;

use axum::{body::Body, http::HeaderMap, response::Response};
use serde_json::Value;

use super::{
    executor::{
        RequestExecutionInput, RequestExecutionKind, RequestExecutionSubject, execute_request,
    },
    route_resolver::ExecutionPlan,
};
use {
    crate::proxy::{
        ProxyError, cancellation::ProxyCancellationContext, request_context::ProxyRequestContext,
        utility::UtilityOperation,
    },
    crate::service::app_state::AppState,
    cyder_domain::enums::DownstreamProtocol,
    cyder_transform::images::{ImagesRequest, MultipartAttachment},
};

pub(in crate::proxy) struct GenerationOrchestrationInput {
    pub cancellation: ProxyCancellationContext,
    pub subject: RequestExecutionSubject,
    pub downstream_protocol: DownstreamProtocol,
    pub execution_plan: ExecutionPlan,
    pub is_stream: bool,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
}

pub(in crate::proxy) struct UtilityOrchestrationInput {
    pub cancellation: ProxyCancellationContext,
    pub subject: RequestExecutionSubject,
    pub operation: UtilityOperation,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub data: Value,
}

pub(in crate::proxy) struct ImagesOrchestrationInput {
    pub cancellation: ProxyCancellationContext,
    pub subject: RequestExecutionSubject,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub request: ImagesRequest,
    pub attachments: Vec<MultipartAttachment>,
}

pub(in crate::proxy) async fn execute_generation(
    app_state: Arc<AppState>,
    input: GenerationOrchestrationInput,
) -> Result<Response<Body>, ProxyError> {
    execute_request(
        app_state,
        RequestExecutionInput {
            cancellation: input.cancellation,
            subject: input.subject,
            execution_plan: input.execution_plan,
            original_headers: input.original_headers,
            request_context: input.request_context,
            kind: RequestExecutionKind::Conversation {
                downstream_protocol: input.downstream_protocol,
                is_stream: input.is_stream,
            },
        },
    )
    .await
}

pub(in crate::proxy) async fn execute_utility(
    app_state: Arc<AppState>,
    input: UtilityOrchestrationInput,
) -> Result<Response<Body>, ProxyError> {
    execute_request(
        app_state,
        RequestExecutionInput {
            cancellation: input.cancellation,
            subject: input.subject,
            execution_plan: input.execution_plan,
            original_headers: input.original_headers,
            request_context: input.request_context,
            kind: RequestExecutionKind::Utility {
                operation: input.operation,
                data: input.data,
            },
        },
    )
    .await
}

pub(in crate::proxy) async fn execute_images(
    app_state: Arc<AppState>,
    input: ImagesOrchestrationInput,
) -> Result<Response<Body>, ProxyError> {
    execute_request(
        app_state,
        RequestExecutionInput {
            cancellation: input.cancellation,
            subject: input.subject,
            execution_plan: input.execution_plan,
            original_headers: input.original_headers,
            request_context: input.request_context,
            kind: RequestExecutionKind::Images {
                request: input.request,
                attachments: input.attachments,
            },
        },
    )
    .await
}
