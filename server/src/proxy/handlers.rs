use std::{collections::HashMap, sync::Arc};

use axum::{body::Body, extract::Request, response::Response};

use super::{
    ProxyError,
    pipeline::{AuthenticationStrategy, OperationAdapter},
    utility::{UtilityOperation, UtilityProtocol},
};
use {
    crate::service::app_state::AppState,
    cyder_domain::enums::{DownstreamProtocol, RequestOperation},
};

pub(super) async fn openai_utility_handler(
    app_state: Arc<AppState>,
    params: HashMap<String, String>,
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
            protocol: UtilityProtocol::OpenaiCompatible,
            downstream_path: downstream_path.to_string(),
        },
    )
    .execute(app_state, params, request)
    .await
}

pub(super) async fn list_models_handler(
    app_state: Arc<AppState>,
    params: HashMap<String, String>,
    request: Request<Body>,
    downstream_protocol: DownstreamProtocol,
) -> Result<Response<Body>, ProxyError> {
    OperationAdapter::list_models(downstream_protocol)
        .execute(app_state, params, request)
        .await
}
