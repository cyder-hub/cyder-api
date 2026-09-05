use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{
        OriginalUri, Path, Query, Request, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::{HeaderName, HeaderValue, Method, header::CACHE_CONTROL},
    middleware::{self, Next},
    response::Response,
    routing::{MethodRouter, get, post},
};
use serde::{Deserialize, Deserializer, de::Error as _};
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
use super::handlers::{list_models_handler, openai_utility_handler};
use super::request_context::{
    ProxyRequestContext, ProxyRequestControl, X_CLIENT_REQUEST_ID, X_REQUEST_ID,
};
use super::unified::unified_proxy_handler;
use super::{
    ExecutionStage, ProtocolErrorResponseAdapter, ProxyError, ProxyErrorCode, ResponseVisibility,
    RouterRejection,
};

mod lifecycle_body;
mod routes;
mod surface;

use routes::{
    create_anthropic_router, create_gemini_router, create_openai_router, create_responses_router,
};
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
        Arc::new(crate::service::portable_config_runtime::PortableConfigRuntimeState::new()),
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
        Arc::clone(app_state.portable_config_runtime()),
    )
}

fn create_proxy_router_with_process_metrics(
    client_identity_resolver: Arc<ClientIdentityResolver>,
    process_metrics: Arc<ProcessMetrics>,
    lifecycle: Arc<AppLifecycle>,
    portable_config_runtime: Arc<
        crate::service::portable_config_runtime::PortableConfigRuntimeState,
    >,
) -> StateRouter {
    let openai = ProtocolSurface::new(
        DownstreamProtocol::Openai,
        Arc::clone(&client_identity_resolver),
        Arc::clone(&process_metrics),
        Arc::clone(&lifecycle),
        Arc::clone(&portable_config_runtime),
    )
    .bind(create_openai_router());
    let responses = ProtocolSurface::new(
        DownstreamProtocol::Responses,
        Arc::clone(&client_identity_resolver),
        Arc::clone(&process_metrics),
        Arc::clone(&lifecycle),
        Arc::clone(&portable_config_runtime),
    )
    .bind(create_responses_router());
    let anthropic = ProtocolSurface::new(
        DownstreamProtocol::Anthropic,
        Arc::clone(&client_identity_resolver),
        Arc::clone(&process_metrics),
        Arc::clone(&lifecycle),
        Arc::clone(&portable_config_runtime),
    )
    .bind(create_anthropic_router());
    let gemini = ProtocolSurface::new(
        DownstreamProtocol::Gemini,
        client_identity_resolver,
        process_metrics,
        lifecycle,
        portable_config_runtime,
    )
    .bind(create_gemini_router());

    create_state_router()
        .nest("/openai", openai)
        .nest("/anthropic", anthropic)
        .nest("/responses", responses)
        .nest("/gemini", gemini)
}

#[cfg(test)]
mod tests;
