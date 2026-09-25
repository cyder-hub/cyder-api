use crate::ingress::{
    client_identity::{ClientIdentityRequestError, ClientIdentityResolver, resolve_http_request},
    web_security::manager_web_security_middleware,
};
use crate::proxy::create_proxy_router_for_app_state;
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::utils::auth::authorization_access_middleware;
use account_balance::create_account_balance_router;
use api_key::create_api_key_management_router;
use auth::create_auth_router;
use axum::{
    body::Body,
    extract::{Request, State},
    http,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use cost_analysis::create_cost_analysis_router;
use credit_account::create_credit_account_router;
use fx_rate::create_fx_rate_router;
use logical_model::create_logical_model_router;
use metrics::create_metrics_router;
use model::create_model_controller_router;
use model_diagnostics::create_model_diagnostics_router;
use portable_config::create_portable_config_router;
use pricing_adjustment::create_pricing_adjustment_router;
use pricing_schedule::create_pricing_schedule_router;
use provider::create_provider_router;
use provider_runtime::create_provider_runtime_router;
use rate_card::create_rate_card_router;
use request_patch::create_request_patch_router;
use request_record::create_request_record_router;
use stat::routes as create_stat_router;
use statistics::create_statistics_router;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tower_http::services::{ServeDir, ServeFile};

mod auth;
mod error;
mod metrics;

mod account_balance;
mod api_key;
mod cost_analysis;
mod credit_account;
mod fx_rate;
mod logical_model;
mod model;
mod model_diagnostics;
mod portable_config;
mod pricing_adjustment;
mod pricing_schedule;
mod prometheus;
mod provider;
mod provider_runtime;
mod rate_card;
mod request_patch;
mod request_record;
mod stat;
mod statistics;
mod system;

pub(crate) use error::ManagerApiError;
pub(crate) use prometheus::create_prometheus_router;
pub use prometheus::log_anonymous_access_warning;
pub use system::create_system_router;

pub fn create_application_router(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    base_path: &str,
) -> StateRouter {
    let application = create_state_router()
        .merge(create_system_router())
        .merge(create_account_balance_router())
        .merge(create_manager_router(
            Arc::clone(&app_state),
            Arc::clone(&client_identity_resolver),
        ))
        .merge(create_proxy_router_for_app_state(
            client_identity_resolver,
            &app_state,
        ));
    let mut router = if base_path == "/" {
        create_state_router().merge(application)
    } else {
        create_state_router().nest(base_path, application)
    };
    if let Some(exporter) = app_state.prometheus_exporter() {
        router = router.merge(create_prometheus_router(Arc::clone(exporter)));
    }
    router
}

pub fn create_manager_router(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
) -> StateRouter {
    create_manager_router_with_public_dir(app_state, client_identity_resolver, "public")
}

pub(crate) fn create_manager_router_with_public_dir(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    public_dir: impl AsRef<Path>,
) -> StateRouter {
    let public_dir = PathBuf::from(public_dir.as_ref());
    let serve_dir =
        ServeDir::new(&public_dir).fallback(ServeFile::new(public_dir.join("index.html")));
    let serve_vendor_dir = ServeDir::new(public_dir.join("assets"));

    let ui_router = create_state_router()
        .nest_service("/ui", serve_dir.clone())
        .nest_service("/ui/assets", serve_vendor_dir);

    let auth_router = create_auth_router(Arc::clone(&app_state));
    let api_router = create_state_router().nest(
        "/api",
        create_state_router()
            .merge(create_request_record_router())
            .merge(create_cost_analysis_router())
            .merge(create_credit_account_router())
            .merge(create_fx_rate_router())
            .merge(create_provider_router())
            .merge(create_provider_runtime_router())
            .merge(create_portable_config_router())
            .merge(create_rate_card_router())
            .merge(create_pricing_schedule_router())
            .merge(create_pricing_adjustment_router())
            .merge(create_api_key_management_router())
            .merge(create_logical_model_router())
            .merge(create_model_controller_router())
            .merge(create_model_diagnostics_router())
            .merge(create_request_patch_router())
            .merge(create_metrics_router())
            .merge(create_stat_router())
            .merge(create_statistics_router())
            .layer(middleware::from_fn_with_state(
                app_state,
                authorization_access_middleware,
            ))
            .merge(auth_router),
    );

    create_state_router().nest(
        "/manager",
        create_state_router()
            .merge(api_router)
            .merge(ui_router)
            .fallback(handle_404)
            .layer(middleware::from_fn_with_state(
                client_identity_resolver,
                manager_client_identity_middleware,
            ))
            .layer(middleware::from_fn(manager_web_security_middleware)),
    )
}

pub async fn handle_404() -> impl IntoResponse {
    (http::StatusCode::NOT_FOUND, "not found")
}

async fn manager_client_identity_middleware(
    State(resolver): State<Arc<ClientIdentityResolver>>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    match resolve_http_request(&resolver, &request, "manager") {
        Ok(identity) => {
            request.extensions_mut().insert(identity);
            next.run(request).await
        }
        Err(ClientIdentityRequestError::MissingConnectInfo) => {
            ManagerApiError::InternalServerError(Some("client identity unavailable".to_string()))
                .into_response()
        }
        Err(ClientIdentityRequestError::InvalidForwardingMetadata) => {
            ManagerApiError::ParamInvalid(Some("invalid client forwarding metadata".to_string()))
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    #[tokio::test]
    async fn fallback_is_not_found() {
        assert_eq!(
            handle_404().await.into_response().status(),
            http::StatusCode::NOT_FOUND
        );
    }
}
