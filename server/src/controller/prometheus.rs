use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
    routing::get,
};

use crate::service::{
    app_state::AppState,
    metrics::process::{PrometheusEncodeFailure, PrometheusExporter},
};

const OPENMETRICS_CONTENT_TYPE: &str = "application/openmetrics-text; version=1.0.0; charset=utf-8";

pub fn log_anonymous_access_warning(app_state: &AppState, target_addr: &str) -> bool {
    app_state
        .prometheus_exporter()
        .is_some_and(|exporter| exporter.log_anonymous_access_warning(target_addr))
}

pub(crate) fn create_prometheus_router<S>(exporter: Arc<PrometheusExporter>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new().route(
        "/metrics",
        get(move |headers: HeaderMap| {
            let exporter = Arc::clone(&exporter);
            async move { scrape(headers, exporter).await }
        }),
    )
}

async fn scrape(headers: HeaderMap, exporter: Arc<PrometheusExporter>) -> Response<Body> {
    if exporter.requires_authorization() {
        let authorized = bearer_candidate(&headers)
            .is_some_and(|candidate| exporter.authorize_bearer(candidate));
        if !authorized {
            exporter.record_unauthorized();
            return response(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                Some((header::WWW_AUTHENTICATE, "Bearer")),
            );
        }
    }

    match exporter.encode_with_limits().await {
        Ok(body) => response(
            StatusCode::OK,
            body,
            Some((header::CONTENT_TYPE, OPENMETRICS_CONTENT_TYPE)),
        ),
        Err(PrometheusEncodeFailure::Overloaded | PrometheusEncodeFailure::Timeout) => {
            response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
        }
        Err(PrometheusEncodeFailure::EncodeError) => {
            response(StatusCode::INTERNAL_SERVER_ERROR, "internal error", None)
        }
    }
}

fn bearer_candidate(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let value = value.to_str().ok()?;
    let mut tokens = value.split_ascii_whitespace();
    let scheme = tokens.next()?;
    let candidate = tokens.next()?;
    if tokens.next().is_some() || !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    Some(candidate)
}

fn response(
    status: StatusCode,
    body: impl Into<Body>,
    extra_header: Option<(header::HeaderName, &'static str)>,
) -> Response<Body> {
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Some((name, value)) = extra_header {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

#[cfg(test)]
mod tests;
