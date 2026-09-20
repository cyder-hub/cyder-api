use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, State, rejection::JsonRejection},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use {
    crate::service::app_state::{AppState, StateRouter, create_state_router},
    crate::utils::{HttpResult, auth::ManagerAuthContext},
    cyder_database::api_key::{
        ApiKeyDetail, ApiKeyDetailWithSecret, ApiKeyReveal, ApiKeySummary, CreateApiKeyPayload,
        UpdateApiKeyMetadataPayload,
    },
    cyder_domain::api_key::ApiKeyGovernanceSnapshot,
};

use super::{ManagerApiError, auth::authorize_secret_governance_command};

#[derive(Debug, Clone, Serialize)]
struct ApiKeyRuntimeSnapshotResponse {
    api_key_id: i64,
    current_concurrency: u32,
    current_minute_bucket: Option<i64>,
    current_minute_request_count: u32,
    day_bucket: Option<i64>,
    daily_request_count: i64,
    daily_known_token_lower_bound: i64,
    daily_token_usage_gap_count: i64,
    month_bucket: Option<i64>,
    monthly_known_token_lower_bound: i64,
    monthly_token_usage_gap_count: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetApiKeySecretPayload {
    api_key: String,
}

impl From<ApiKeyGovernanceSnapshot> for ApiKeyRuntimeSnapshotResponse {
    fn from(value: ApiKeyGovernanceSnapshot) -> Self {
        Self {
            api_key_id: value.api_key_id,
            current_concurrency: value.current_concurrency,
            current_minute_bucket: value.current_minute_bucket,
            current_minute_request_count: value.current_minute_request_count,
            day_bucket: value.day_bucket,
            daily_request_count: value.daily_request_count,
            daily_known_token_lower_bound: value.daily_known_token_lower_bound,
            daily_token_usage_gap_count: value.daily_token_usage_gap_count,
            month_bucket: value.month_bucket,
            monthly_known_token_lower_bound: value.monthly_known_token_lower_bound,
            monthly_token_usage_gap_count: value.monthly_token_usage_gap_count,
        }
    }
}

async fn create_api_key(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    payload: Result<Json<CreateApiKeyPayload>, JsonRejection>,
) -> Result<HttpResult<ApiKeyDetailWithSecret>, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}"))).into_response()
    })?;
    let created = app_state
        .admin()
        .api_key
        .create_api_key(payload)
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(HttpResult::new(created))
}

async fn list_api_keys(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ApiKeySummary>>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().api_key.list_api_keys().await?,
    ))
}

async fn get_api_key_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ApiKeyDetail>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().api_key.get_api_key_detail(id).await?,
    ))
}

async fn update_api_key(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(payload): Json<UpdateApiKeyMetadataPayload>,
) -> Result<HttpResult<ApiKeyDetail>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .api_key
            .update_api_key(id, payload)
            .await?,
    ))
}

async fn rotate_api_key(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ApiKeyReveal>, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .api_key
            .rotate_api_key(id)
            .await
            .map_err(|error| ManagerApiError::from(error).into_response())?,
    ))
}

// Temporary recovery surface for restoring a known downstream credential after
// rebuilding the database. Remove this endpoint with the Portable Config recovery flow.
async fn set_api_key_secret(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    Path(id): Path<i64>,
    payload: Result<Json<SetApiKeySecretPayload>, JsonRejection>,
) -> Result<HttpResult<ApiKeyReveal>, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}"))).into_response()
    })?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .api_key
            .set_api_key_secret(id, payload.api_key)
            .await
            .map_err(|error| ManagerApiError::from(error).into_response())?,
    ))
}

async fn reveal_api_key(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ApiKeyReveal>, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .api_key
            .reveal_api_key(id)
            .await
            .map_err(|error| ManagerApiError::from(error).into_response())?,
    ))
}

async fn delete_api_key(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    Path(id): Path<i64>,
) -> Result<HttpResult<()>, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    app_state
        .admin()
        .api_key
        .delete_api_key(id)
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(HttpResult::new(()))
}

async fn get_api_key_runtime_snapshot(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ApiKeyRuntimeSnapshotResponse>, ManagerApiError> {
    app_state.admin().api_key.ensure_api_key_exists(id).await?;
    let snapshot = app_state
        .api_key_governance()
        .get_api_key_governance_snapshot(id)
        .await?;
    Ok(HttpResult::new(snapshot.into()))
}

async fn list_api_key_runtime_snapshots(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ApiKeyRuntimeSnapshotResponse>>, ManagerApiError> {
    let snapshots = app_state
        .api_key_governance()
        .list_api_key_governance_snapshots()
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(HttpResult::new(snapshots))
}

pub(super) fn create_api_key_management_router() -> StateRouter {
    create_state_router().nest(
        "/api_key",
        create_state_router()
            .route("/", post(create_api_key))
            .route("/list", get(list_api_keys))
            .route("/runtime/list", get(list_api_key_runtime_snapshots))
            .route(
                "/{id}",
                get(get_api_key_detail)
                    .put(update_api_key)
                    .delete(delete_api_key),
            )
            .route("/{id}/rotate", post(rotate_api_key))
            .route("/{id}/secret", post(set_api_key_secret))
            .route("/{id}/reveal", post(reveal_api_key))
            .route("/{id}/runtime", get(get_api_key_runtime_snapshot)),
    )
}

#[cfg(test)]
mod tests;
