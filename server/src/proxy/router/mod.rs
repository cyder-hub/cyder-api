use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{OriginalUri, Path, Request, State, rejection::PathRejection},
    http::{HeaderName, HeaderValue, Method, header::CACHE_CONTROL},
    middleware::{self, Next},
    response::Response,
    routing::{MethodRouter, get, post},
};
use tower_http::cors::{AllowHeaders, Any, CorsLayer};
use tower_http::set_header::SetResponseHeaderLayer;

use {
    crate::ingress::client_identity::{ClientIdentityResolver, proxy_client_identity_middleware},
    crate::service::app_state::{AppState, StateRouter, create_state_router},
    crate::service::lifecycle::AppLifecycle,
    crate::service::metrics::process::ProcessMetrics,
    cyder_domain::enums::{DownstreamProtocol, RequestOperation},
};

#[cfg(test)]
use crate::service::lifecycle::WorkerPolicy;

use super::gemini::handle_gemini_request;
use super::handlers::{list_models_handler, openai_utility_handler, retrieve_model_handler};
use super::images::images_proxy_handler;
use super::request_context::{
    ProxyRequestContext, ProxyRequestControl, X_CLIENT_REQUEST_ID, X_REQUEST_ID,
};
use super::request_query::ProxyQuery;
use super::unified::unified_proxy_handler;
use super::{
    ExecutionStage, ProtocolErrorResponseAdapter, ProxyError, ProxyErrorCode, ResponseVisibility,
    RouterRejection,
};

mod lifecycle_body;
mod resolution;
mod routes;
mod surface;

use surface::ProtocolSurface;
#[cfg(test)]
pub(crate) use surface::public_proxy_cors_layer;

#[cfg(test)]
pub fn create_proxy_router(client_identity_resolver: Arc<ClientIdentityResolver>) -> StateRouter {
    create_proxy_router_with_process_metrics(
        client_identity_resolver,
        Arc::new(ProcessMetrics::new(false)),
        Arc::new(AppLifecycle::new(
            WorkerPolicy::default(),
            crate::config::ShutdownConfig::default(),
        )),
    )
}

pub fn create_proxy_router_for_app_state(
    client_identity_resolver: Arc<ClientIdentityResolver>,
    app_state: &Arc<AppState>,
) -> StateRouter {
    create_proxy_router_with_process_metrics(
        client_identity_resolver,
        Arc::clone(app_state.process_metrics()),
        app_state.proxy_lifecycle(),
    )
}

fn create_proxy_router_with_process_metrics(
    client_identity_resolver: Arc<ClientIdentityResolver>,
    process_metrics: Arc<ProcessMetrics>,
    lifecycle: Arc<AppLifecycle>,
) -> StateRouter {
    ProtocolSurface::dynamic(client_identity_resolver, process_metrics, lifecycle)
        .bind(routes::create_published_proxy_routes())
}

#[cfg(test)]
pub(crate) fn create_directory_test_router(
    client_identity_resolver: Arc<ClientIdentityResolver>,
    app_state: &Arc<AppState>,
    downstream_protocol: DownstreamProtocol,
) -> StateRouter {
    ProtocolSurface::new(
        downstream_protocol,
        client_identity_resolver,
        Arc::clone(app_state.process_metrics()),
        app_state.proxy_lifecycle(),
    )
    .bind(routes::create_directory_test_routes(downstream_protocol))
}

#[cfg(test)]
pub(crate) fn create_dynamic_surface_test_router(
    client_identity_resolver: Arc<ClientIdentityResolver>,
    app_state: &Arc<AppState>,
) -> StateRouter {
    ProtocolSurface::dynamic(
        client_identity_resolver,
        Arc::clone(app_state.process_metrics()),
        app_state.proxy_lifecycle(),
    )
    .bind(routes::create_dynamic_surface_test_routes())
}

#[cfg(test)]
mod tests;
