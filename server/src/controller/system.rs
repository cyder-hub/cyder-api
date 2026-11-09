use std::{future::Future, sync::Arc};

use crate::service::{
    app_state::{AppState, StateRouter},
    lifecycle::ShutdownPhase,
};
use axum::{Json, extract::State, response::IntoResponse, routing::get};
use cyder_domain::request_evidence::EvidenceWriterLifecycle;
use serde::Serialize;

#[derive(Serialize)]
struct SystemStatusResponse {
    status: &'static str,
}

pub fn create_system_router() -> StateRouter {
    crate::service::app_state::create_state_router()
        .route("/health", get(health_handler))
        .route("/ready", get(ready_handler))
}

async fn health_handler() -> impl IntoResponse {
    Json(SystemStatusResponse { status: "ok" })
}

fn readiness_status(is_ready: bool) -> (&'static str, axum::http::StatusCode) {
    if is_ready {
        ("ok", axum::http::StatusCode::OK)
    } else {
        ("error", axum::http::StatusCode::SERVICE_UNAVAILABLE)
    }
}

fn dependencies_ready(
    database_ready: bool,
    evidence_writer_lifecycle: EvidenceWriterLifecycle,
) -> bool {
    database_ready && evidence_writer_lifecycle.accepting()
}

fn readiness_response(
    database_ready: bool,
    evidence_writer_lifecycle: EvidenceWriterLifecycle,
) -> (axum::http::StatusCode, Json<SystemStatusResponse>) {
    let is_ready = dependencies_ready(database_ready, evidence_writer_lifecycle);
    readiness_response_for_status(is_ready)
}

fn readiness_response_for_status(
    is_ready: bool,
) -> (axum::http::StatusCode, Json<SystemStatusResponse>) {
    let (overall_status, status_code) = readiness_status(is_ready);
    (
        status_code,
        Json(SystemStatusResponse {
            status: overall_status,
        }),
    )
}

async fn ready_handler(State(app_state): State<Arc<AppState>>) -> impl IntoResponse {
    ready_handler_with_probe(app_state, |app_state| async move {
        app_state.database().readiness_probe().await
    })
    .await
}

async fn ready_handler_with_probe<F, Fut>(
    app_state: Arc<AppState>,
    readiness_probe: F,
) -> (axum::http::StatusCode, Json<SystemStatusResponse>)
where
    F: FnOnce(Arc<AppState>) -> Fut,
    Fut: Future<Output = Result<(), cyder_database::error::PersistenceError>>,
{
    if app_state.lifecycle_snapshot().phase != ShutdownPhase::Running {
        log_shutdown_readiness();
        return readiness_response_for_status(false);
    }

    let database_ready = match readiness_probe(Arc::clone(&app_state)).await {
        Ok(()) => true,
        Err(_error) => {
            crate::warn_event!(
                "system.readiness_degraded",
                component = "database",
                reason = "probe_failed",
            );
            false
        }
    };
    if app_state.lifecycle_snapshot().phase != ShutdownPhase::Running {
        log_shutdown_readiness();
        return readiness_response_for_status(false);
    }

    let evidence_writer_lifecycle = app_state.evidence_writer().snapshot().lifecycle;
    if !app_state.evidence_writer().can_dispatch() {
        crate::warn_event!(
            "system.readiness_degraded",
            component = "evidence_writer",
            reason = "terminal_persistence_unavailable",
        );
        return readiness_response_for_status(false);
    }
    if !evidence_writer_lifecycle.accepting() {
        crate::warn_event!(
            "system.readiness_degraded",
            component = "evidence_writer",
            reason = evidence_writer_lifecycle.as_str(),
        );
    }

    readiness_response(database_ready, evidence_writer_lifecycle)
}

fn log_shutdown_readiness() {
    crate::warn_event!(
        "system.readiness_degraded",
        component = "lifecycle",
        reason = "shutdown_in_progress",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    #[tokio::test]
    async fn health_endpoint_stays_process_local() {
        assert_eq!(
            health_handler().await.into_response().status(),
            axum::http::StatusCode::OK
        );
    }
}
