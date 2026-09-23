mod auth;
mod cancellation;
mod conversation;
pub mod endpoint_contract;
mod error;
mod gemini;
mod handlers;
mod images;
pub(crate) mod logging;
pub(crate) mod model_diagnostics;
mod models;
mod pipeline;
mod request;
mod request_context;
mod request_query;
mod requested_model;
mod response_materializer;
mod router;
pub(crate) mod runtime;
mod unified;
mod util;
mod utility;

#[cfg(test)]
mod channel_extension_regression;
#[cfg(test)]
mod direct_execution_regression;
#[cfg(test)]
mod entrypoints_regression;
#[cfg(test)]
mod error_contract_regression;

#[cfg(test)]
pub(crate) use auth::{ApiKeyPosition, admit_api_key_request, check_system_api_key};
pub(crate) use cancellation::ProxyCancellationContext;
use error::classify_request_body_error;
#[cfg(test)]
pub(crate) use error::classify_upstream_status;
pub(crate) use error::{
    CreditBalanceResponseDetail, ExecutionStage, ProtocolErrorResponseAdapter, ProxyError,
    ProxyErrorCode, ProxyLogLevel, ResponseVisibility, ResponseVisibilityTracker, RouterRejection,
    TimeoutPhase, classify_reqwest_error, classify_transform_failure,
    classify_upstream_status_captured, protocol_transform_error, proxy_error_category,
};
pub(crate) use request_context::{ProxyRequestContext, RequestId};
#[cfg(test)]
pub use router::create_proxy_router;
pub use router::create_proxy_router_for_app_state;
pub(crate) use runtime::request_patch::apply_request_patches;
