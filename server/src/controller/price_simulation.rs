use super::ManagerApiError;
use crate::{
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        price_simulation::{
            self, DraftPriceSimulationRequest, ModelPriceSimulationRequest,
            PRICE_SIMULATION_BODY_BYTES, PriceSimulationError, PriceSimulationResponse,
        },
    },
    utils::HttpResult,
};
use axum::{
    extract::{Json, Path, State, rejection::JsonRejection},
    routing::post,
};
use std::sync::Arc;

fn error(value: PriceSimulationError) -> ManagerApiError {
    match value {
        PriceSimulationError::Invalid(message) => ManagerApiError::ParamInvalid(Some(message)),
        PriceSimulationError::ContextConflict => ManagerApiError::PriceSimulationContextConflict,
        PriceSimulationError::NotFound => {
            ManagerApiError::NotFound(Some("model or billing scene was not found".into()))
        }
        PriceSimulationError::Unavailable => ManagerApiError::PriceSimulationUnavailable,
    }
}

fn payload<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    value.map(|Json(value)| value).map_err(|error| {
        if error.status() == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
            ManagerApiError::PriceSimulationTooLarge
        } else {
            ManagerApiError::ParamInvalid(Some(format!(
                "invalid price simulation payload: {}",
                error.body_text()
            )))
        }
    })
}

async fn model(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    request: Result<Json<ModelPriceSimulationRequest>, JsonRejection>,
) -> Result<HttpResult<PriceSimulationResponse>, ManagerApiError> {
    Ok(HttpResult::new(
        price_simulation::simulate_model(state.catalog(), state.database(), id, payload(request)?)
            .await
            .map_err(error)?,
    ))
}

async fn draft(
    State(state): State<Arc<AppState>>,
    request: Result<Json<DraftPriceSimulationRequest>, JsonRejection>,
) -> Result<HttpResult<PriceSimulationResponse>, ManagerApiError> {
    Ok(HttpResult::new(
        price_simulation::simulate_draft(state.catalog(), payload(request)?)
            .await
            .map_err(error)?,
    ))
}

pub(super) fn create_price_simulation_router() -> StateRouter {
    create_state_router()
        .route("/model/{id}/price-simulation", post(model))
        .route("/rate-card/price-simulation", post(draft))
        .layer(axum::extract::DefaultBodyLimit::max(
            PRICE_SIMULATION_BODY_BYTES,
        ))
}

#[cfg(test)]
mod tests;
