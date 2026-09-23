use std::sync::Arc;

use axum::{body::Body, extract::Request, response::Response};

use super::{
    ProxyError,
    pipeline::{AuthenticationStrategy, OperationAdapter},
    request_query::ProxyQuery,
    utility::UtilityOperation,
};
use {
    crate::service::app_state::AppState,
    cyder_domain::enums::{DownstreamProtocol, RequestOperation},
};

pub(super) async fn openai_utility_handler(
    app_state: Arc<AppState>,
    params: ProxyQuery,
    request: Request<Body>,
    downstream_path: &'static str,
    request_operation: RequestOperation,
) -> Result<Response<Body>, ProxyError> {
    OperationAdapter::utility(
        AuthenticationStrategy::OpenaiCompatible,
        UtilityOperation {
            name: downstream_path.to_string(),
            request_operation,
            downstream_protocol: DownstreamProtocol::Openai,
            downstream_path: downstream_path.to_string(),
        },
    )
    .execute(app_state, params, request)
    .await
}

pub(super) async fn list_models_handler(
    app_state: Arc<AppState>,
    params: ProxyQuery,
    request: Request<Body>,
    downstream_protocol: DownstreamProtocol,
) -> Result<Response<Body>, ProxyError> {
    OperationAdapter::list_models(downstream_protocol)
        .execute(app_state, params, request)
        .await
}

pub(super) async fn retrieve_model_handler(
    app_state: Arc<AppState>,
    params: ProxyQuery,
    request: Request<Body>,
    downstream_protocol: DownstreamProtocol,
    model_id: String,
) -> Result<Response<Body>, ProxyError> {
    OperationAdapter::retrieve_model(downstream_protocol, model_id)
        .execute(app_state, params, request)
        .await
}
