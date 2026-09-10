use std::sync::Arc;

use axum::{
    extract::{
        Json, Path, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    service::admin::logical_model::LogicalModelAvailabilityView,
    service::app_state::{AppState, StateRouter, create_state_router},
    utils::HttpResult,
};
use cyder_database::logical_model::{
    LogicalModelListFilter, LogicalModelRenamePreview, StoredLogicalModelDetail,
};
use cyder_domain::{
    enums::ModelKind,
    logical_model::{
        CreateLogicalModelInput, LogicalPublicNameImpactFingerprint, LogicalPublicNameRegistry,
        RenameLogicalModelInput, UpdateLogicalModelInput,
    },
};

use super::ManagerApiError;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListLogicalModelsQuery {
    q: Option<String>,
    is_enabled: Option<bool>,
    model_kind: Option<ModelKind>,
    target_model_id: Option<i64>,
}

impl From<ListLogicalModelsQuery> for LogicalModelListFilter {
    fn from(value: ListLogicalModelsQuery) -> Self {
        Self {
            q: value.q,
            is_enabled: value.is_enabled,
            model_kind: value.model_kind,
            target_model_id: value.target_model_id,
        }
    }
}

async fn create_logical_model(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateLogicalModelInput>, JsonRejection>,
) -> Result<HttpResult<StoredLogicalModelDetail>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    Ok(HttpResult::new(
        app_state.admin().logical_model.create(payload).await?,
    ))
}

async fn list_logical_models(
    State(app_state): State<Arc<AppState>>,
    query: Result<Query<ListLogicalModelsQuery>, QueryRejection>,
) -> Result<HttpResult<Vec<StoredLogicalModelDetail>>, ManagerApiError> {
    let Query(query) = query.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid query parameters: {error}")))
    })?;
    Ok(HttpResult::new(
        app_state.admin().logical_model.list(query.into()).await?,
    ))
}

async fn get_logical_model(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<StoredLogicalModelDetail>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().logical_model.get(id).await?,
    ))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LogicalModelAvailabilityQuery {
    api_key_id: Option<i64>,
}

async fn get_logical_model_availability(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    query: Result<Query<LogicalModelAvailabilityQuery>, QueryRejection>,
) -> Result<HttpResult<LogicalModelAvailabilityView>, ManagerApiError> {
    let Query(query) = query.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid query parameters: {error}")))
    })?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .logical_model
            .availability(id, query.api_key_id)
            .await?,
    ))
}

async fn update_logical_model(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateLogicalModelInput>, JsonRejection>,
) -> Result<HttpResult<StoredLogicalModelDetail>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    Ok(HttpResult::new(
        app_state.admin().logical_model.update(id, payload).await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameLogicalModelApplyRequest {
    public_name: String,
    expected_revision: i64,
    contract_version: u16,
    state_fingerprint: String,
}

async fn get_public_name_registry(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<LogicalPublicNameRegistry>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .logical_model
            .public_name_registry()
            .await?,
    ))
}

async fn preview_logical_model_rename(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<RenameLogicalModelInput>, JsonRejection>,
) -> Result<HttpResult<LogicalModelRenamePreview>, ManagerApiError> {
    let Json(input) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .logical_model
            .preview_rename(id, input)
            .await?,
    ))
}

async fn apply_logical_model_rename(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<RenameLogicalModelApplyRequest>, JsonRejection>,
) -> Result<HttpResult<StoredLogicalModelDetail>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    let state_fingerprint =
        LogicalPublicNameImpactFingerprint::parse_hex(&payload.state_fingerprint)
            .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .logical_model
            .apply_rename(
                id,
                RenameLogicalModelInput {
                    name: payload.public_name,
                    expected_revision: payload.expected_revision,
                },
                payload.contract_version,
                state_fingerprint,
            )
            .await?,
    ))
}

pub(super) fn create_logical_model_router() -> StateRouter {
    create_state_router().nest(
        "/logical_model",
        create_state_router()
            .route("/", post(create_logical_model))
            .route("/list", get(list_logical_models))
            .route("/public-name-registry", get(get_public_name_registry))
            .route("/{id}", get(get_logical_model).put(update_logical_model))
            .route("/{id}/availability", get(get_logical_model_availability))
            .route("/{id}/rename/preview", post(preview_logical_model_rename))
            .route("/{id}/rename/apply", post(apply_logical_model_rename))
            .route(
                "/{id}/target-switch/preview",
                post(super::lifecycle::preview_target_switch),
            )
            .route(
                "/{id}/target-switch/apply",
                post(super::lifecycle::apply_target_switch),
            )
            .route(
                "/{id}/deletion/preview",
                post(super::lifecycle::preview_logical_model_deletion),
            )
            .route(
                "/{id}/deletion/apply",
                post(super::lifecycle::apply_logical_model_deletion),
            ),
    )
}

#[cfg(test)]
mod tests;
