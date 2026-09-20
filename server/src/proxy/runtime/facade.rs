use std::sync::Arc;

use axum::{
    body::{Body, Bytes},
    http::HeaderMap,
    response::Response,
};
use serde_json::Value;

use super::{
    executor::{RequestExecutionInput, RequestExecutionKind, execute_request},
    route_resolver::ExecutionPlan,
};
use {
    crate::proxy::{
        ProxyError, cancellation::ProxyCancellationContext, request_context::ProxyRequestContext,
        utility::UtilityOperation,
    },
    crate::service::{app_state::AppState, cache::types::CacheApiKey},
    cyder_domain::enums::{DownstreamProtocol, RequestOperation},
    cyder_transform::images::{ImagesRequest, MultipartAttachment},
};

pub(in crate::proxy) struct GenerationOrchestrationInput {
    pub cancellation: ProxyCancellationContext,
    pub api_key: Arc<CacheApiKey>,
    pub downstream_protocol: DownstreamProtocol,
    pub execution_plan: ExecutionPlan,
    pub is_stream: bool,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub data: Value,
}

pub(in crate::proxy) struct UtilityOrchestrationInput {
    pub cancellation: ProxyCancellationContext,
    pub api_key: Arc<CacheApiKey>,
    pub operation: UtilityOperation,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub data: Value,
}

pub(in crate::proxy) struct ImagesOrchestrationInput {
    pub cancellation: ProxyCancellationContext,
    pub api_key: Arc<CacheApiKey>,
    pub operation: RequestOperation,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub request: ImagesRequest,
    pub raw_body: Bytes,
    pub attachments: Vec<MultipartAttachment>,
    pub content_type: String,
}

pub(in crate::proxy) async fn execute_generation(
    app_state: Arc<AppState>,
    input: GenerationOrchestrationInput,
) -> Result<Response<Body>, ProxyError> {
    execute_request(
        app_state,
        RequestExecutionInput {
            cancellation: input.cancellation,
            api_key: input.api_key,
            execution_plan: input.execution_plan,
            original_headers: input.original_headers,
            request_context: input.request_context,
            kind: RequestExecutionKind::Conversation {
                downstream_protocol: input.downstream_protocol,
                is_stream: input.is_stream,
                data: input.data,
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
            api_key: input.api_key,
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
            api_key: input.api_key,
            execution_plan: input.execution_plan,
            original_headers: input.original_headers,
            request_context: input.request_context,
            kind: RequestExecutionKind::Images {
                operation: input.operation,
                request: input.request,
                raw_body: input.raw_body,
                attachments: input.attachments,
                content_type: input.content_type,
            },
        },
    )
    .await
}
