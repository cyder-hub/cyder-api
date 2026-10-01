use super::*;
use crate::service::admin::model::import_models::{
    IMPORT_REQUEST_BYTES, ImportModelsRequest, ImportModelsResponse,
};

async fn import(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    request: Result<Json<ImportModelsRequest>, JsonRejection>,
) -> Result<HttpResult<ImportModelsResponse>, ManagerApiError> {
    let request = request
        .map_err(|error| {
            if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ManagerApiError::ModelImportTooLarge
            } else {
                ManagerApiError::ParamInvalid(Some("invalid default model import payload".into()))
            }
        })?
        .0;
    let result = state
        .admin()
        .model
        .import_models(id, request)
        .await
        .map_err(|message| ManagerApiError::ParamInvalid(Some(message.into())))?;
    Ok(HttpResult::new(result))
}

pub(super) fn router() -> StateRouter {
    create_state_router()
        .route("/{id}/models/import", post(import))
        .layer(axum::extract::DefaultBodyLimit::max(IMPORT_REQUEST_BYTES))
}

#[cfg(test)]
mod tests;
