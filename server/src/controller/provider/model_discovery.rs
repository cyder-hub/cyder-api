use super::*;
use crate::service::model_discovery::service::{
    self, DISCOVERY_REQUEST_BYTES, DiscoveryError, ModelDiscoveryRequest, ModelDiscoveryResponse,
};

async fn read(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    request: Result<Json<ModelDiscoveryRequest>, JsonRejection>,
) -> Result<HttpResult<ModelDiscoveryResponse>, ManagerApiError> {
    let request = request
        .map_err(|error| {
            if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ManagerApiError::ModelDiscoveryTooLarge
            } else {
                ManagerApiError::ParamInvalid(Some("invalid model directory payload".into()))
            }
        })?
        .0;
    let result = service::discover(&state, id, request)
        .await
        .map_err(|error| match error {
            DiscoveryError::InvalidCredential => ManagerApiError::ParamInvalid(Some(
                "select an enabled saved credential belonging to this Provider and channel".into(),
            )),
            DiscoveryError::NotFound => {
                ManagerApiError::NotFound(Some("saved Provider or credential was not found".into()))
            }
            DiscoveryError::Busy => ManagerApiError::ModelDiscoveryBusy,
            DiscoveryError::Unavailable => ManagerApiError::ModelDiscoveryUnavailable,
        })?;
    Ok(HttpResult::new(result))
}

pub(super) fn router() -> StateRouter {
    create_state_router()
        .route("/{id}/model-discovery", post(read))
        .layer(axum::extract::DefaultBodyLimit::max(
            DISCOVERY_REQUEST_BYTES,
        ))
}

#[cfg(test)]
mod tests;
