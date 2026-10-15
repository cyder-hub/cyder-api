use crate::ingress::{
    client_identity::{ClientIdentityRequestError, ClientIdentityResolver, resolve_http_request},
    web_security::manager_web_security_middleware,
};
use crate::proxy::create_proxy_router_for_app_state;
use crate::service::app_state::{AppState, StateRouter, create_state_router};
#[cfg(test)]
use crate::utils::auth::authorization_access_middleware;
#[cfg(not(test))]
use crate::utils::auth::authorization_user_admin_middleware as authorization_access_middleware;
use account_balance::create_account_balance_router;
#[cfg(test)]
use auth::create_auth_router;
use axum::{
    body::Body,
    extract::{Request, State},
    http,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use fx_rate::create_fx_rate_router;
use logical_model::create_logical_model_router;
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
use user::create_user_router;
use user_group::create_user_group_router;
use user_key_policy::create_user_key_policy_router;
#[cfg(not(test))]
use web_auth::create_web_auth_router as create_auth_router;

#[cfg(test)]
mod auth;
#[cfg(not(test))]
use web_auth as auth;
mod error;
pub mod management_permissions;
mod me;
pub(crate) mod web_auth;

mod account_balance;
mod fx_rate;
mod logical_model;
mod model;
mod model_diagnostics;
#[cfg(test)]
pub(crate) use model_diagnostics::router_for_current_compat_test;
mod operation_audit;
mod operations;
mod performance;
mod performance_logs;
mod portable_config;
mod price_simulation;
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
mod user;
mod user_group;
mod user_key_policy;

pub(crate) use error::ManagerApiError;
pub(crate) use prometheus::create_prometheus_router;
pub use prometheus::log_anonymous_access_warning;
pub use system::create_system_router;

pub fn create_application_router(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
) -> StateRouter {
    create_application_router_with_public_dir(app_state, client_identity_resolver, "public")
}

pub(crate) fn create_application_router_with_public_dir(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    public_dir: impl AsRef<Path>,
) -> StateRouter {
    let ai = create_state_router()
        .merge(create_account_balance_router())
        .merge(create_proxy_router_for_app_state(
            Arc::clone(&client_identity_resolver),
            &app_state,
        ));
    let mut router =
        create_state_router()
            .nest("/ai", ai)
            .merge(create_web_router_with_public_dir(
                Arc::clone(&app_state),
                client_identity_resolver,
                public_dir,
            ));
    if let Some(exporter) = app_state.prometheus_exporter() {
        router = router.merge(create_prometheus_router(Arc::clone(exporter)));
    }
    router.fallback(handle_404)
}

pub(crate) fn create_web_router_with_public_dir(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    public_dir: impl AsRef<Path>,
) -> StateRouter {
    let public_dir = PathBuf::from(public_dir.as_ref());
    let app_static =
        ServeDir::new(&public_dir).fallback(ServeFile::new(public_dir.join("index.html")));
    let app_router = create_state_router()
        .nest_service("/app", app_static)
        .layer(middleware::from_fn(reject_asset_html_fallback));
    let admin_router = create_state_router()
        .merge(create_request_record_router())
        .merge(operation_audit::create_operation_audit_router())
        .merge(operations::create_operations_router())
        .merge(create_user_router())
        .merge(create_user_group_router())
        .merge(create_user_key_policy_router())
        .merge(create_fx_rate_router())
        .merge(create_provider_router())
        .merge(create_provider_runtime_router())
        .merge(performance_logs::router())
        .merge(create_portable_config_router())
        .merge(create_rate_card_router())
        .merge(price_simulation::create_price_simulation_router())
        .merge(create_pricing_schedule_router())
        .merge(create_pricing_adjustment_router())
        .merge(create_logical_model_router())
        .merge(create_model_controller_router())
        .merge(create_model_diagnostics_router())
        .merge(create_request_patch_router())
        .merge(create_stat_router())
        .merge(create_statistics_router())
        .layer(middleware::from_fn_with_state(
            Arc::clone(&app_state),
            crate::utils::auth::authorization_user_admin_middleware,
        ));
    let authenticated_api = create_state_router()
        .nest("/admin", admin_router)
        .merge(web_auth::create_web_auth_router(Arc::clone(&app_state)))
        .merge(me::create_me_router(Arc::clone(&app_state)))
        .layer(middleware::from_fn_with_state(
            client_identity_resolver,
            manager_client_identity_middleware,
        ));
    let api_router = create_state_router()
        .merge(create_system_router())
        .merge(authenticated_api)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&app_state),
            performance::middleware,
        ));
    create_state_router()
        .nest("/api", api_router)
        .merge(app_router)
        .layer(middleware::from_fn(manager_web_security_middleware))
}

async fn reject_asset_html_fallback(request: Request<Body>, next: Next) -> Response {
    let path = request.uri().path().to_string();
    let response = next.run(request).await;
    let filename = path.rsplit('/').next().unwrap_or_default();
    let asset_path =
        path.starts_with("/app/assets/") || (filename.contains('.') && path != "/app/index.html");
    let html = response
        .headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"));
    if asset_path && html {
        http::StatusCode::NOT_FOUND.into_response()
    } else {
        response
    }
}

#[cfg(test)]
pub fn create_manager_router(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
) -> StateRouter {
    create_manager_router_with_public_dir(app_state, client_identity_resolver, "public")
}

#[cfg(test)]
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
    #[cfg(not(test))]
    let auth_router = auth_router.merge(me::create_me_router(Arc::clone(&app_state)));
    let api_router = create_state_router().nest(
        "/api",
        create_state_router()
            .merge(create_request_record_router())
            .merge(create_user_router())
            .merge(create_user_group_router())
            .merge(create_user_key_policy_router())
            .merge(create_fx_rate_router())
            .merge(create_provider_router())
            .merge(create_provider_runtime_router())
            .merge(create_portable_config_router())
            .merge(create_rate_card_router())
            .merge(price_simulation::create_price_simulation_router())
            .merge(create_pricing_schedule_router())
            .merge(create_pricing_adjustment_router())
            .merge(create_logical_model_router())
            .merge(create_model_controller_router())
            .merge(create_model_diagnostics_router())
            .merge(create_request_patch_router())
            .merge(create_stat_router())
            .merge(create_statistics_router())
            .layer(middleware::from_fn_with_state(
                Arc::clone(&app_state),
                authorization_access_middleware,
            ))
            .merge(auth_router),
    );

    create_state_router()
        .nest(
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
        .layer(middleware::from_fn_with_state(
            app_state,
            performance::middleware,
        ))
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

#[cfg(test)]
#[path = "tests/route_matrix.rs"]
mod route_matrix_tests;
