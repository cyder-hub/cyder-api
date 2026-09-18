//! Temporary product boundary while channel configuration replaces Portable V2.
//!
//! Keep the original HTTP surface behind the ordinary Manager access guard,
//! but never extract a request body, passphrase, or configuration package.

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::json;

use crate::service::app_state::{StateRouter, create_state_router};

pub(super) fn create_portable_config_router() -> StateRouter {
    create_state_router().nest(
        "/portable-config",
        create_state_router()
            .route("/status", get(unavailable))
            .route("/inspect", post(unavailable))
            .route("/export", post(unavailable))
            .route("/import/preview", post(unavailable))
            .route("/import/apply", post(unavailable)),
    )
}

async fn unavailable() -> Response {
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "code": 1563,
            "symbol": "PORTABLE_CONFIG_UNAVAILABLE",
            "msg": "Portable Config is unavailable during channel development; it will be rebuilt in R10.10.",
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests;
