use super::*;
use crate::service::admin::model::batch::{BATCH_REQUEST_BYTES, BatchRequest, BatchResponse};
use axum::http::StatusCode;

fn payload(
    request: Result<Json<BatchRequest>, JsonRejection>,
) -> Result<BatchRequest, ManagerApiError> {
    request.map(|value| value.0).map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ManagerApiError::ModelBatchTooLarge
        } else {
            ManagerApiError::ParamInvalid(Some("invalid model batch payload".into()))
        }
    })
}

async fn preview(
    State(state): State<Arc<AppState>>,
    request: Result<Json<BatchRequest>, JsonRejection>,
) -> Result<HttpResult<BatchResponse>, ManagerApiError> {
    let result = state
        .admin()
        .model
        .preview_batch(payload(request)?)
        .await
        .map_err(|message| ManagerApiError::ParamInvalid(Some(message.into())))?;
    Ok(HttpResult::new(result))
}

async fn apply(
    State(state): State<Arc<AppState>>,
    request: Result<Json<BatchRequest>, JsonRejection>,
) -> Result<HttpResult<BatchResponse>, ManagerApiError> {
    let result = state
        .admin()
        .model
        .apply_batch(payload(request)?)
        .await
        .map_err(|message| ManagerApiError::ParamInvalid(Some(message.into())))?;
    Ok(HttpResult::new(result))
}

pub(super) fn router() -> StateRouter {
    create_state_router()
        .route("/batch-update/preview", post(preview))
        .route("/batch-update", post(apply))
        .layer(axum::extract::DefaultBodyLimit::max(BATCH_REQUEST_BYTES))
}

#[cfg(test)]
mod tests;
