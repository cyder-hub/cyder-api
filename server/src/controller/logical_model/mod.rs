use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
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
    service::{
        admin::logical_model::{
            CreateLogicalModelInput, LogicalModelAvailabilityView, LogicalModelView,
            UpdateLogicalModelInput,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
};
use cyder_domain::{
    logical_model::LogicalPublicNameRegistry,
    logical_model::capability::CapabilityLogicalModelDraft,
    model::{LogicalCapabilityPolicy, ModelCapabilitySet},
};

use super::ManagerApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateLogicalModelPayload {
    public_name: String,
    description: Option<String>,
    target_model_id: i64,
    #[serde(default = "default_true")]
    is_enabled: bool,
    capability_policy: LogicalCapabilityPolicy,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateLogicalModelPayload {
    expected_revision: i64,
    public_name: String,
    description: Option<String>,
    target_model_id: i64,
    is_enabled: bool,
    capability_policy: LogicalCapabilityPolicy,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteLogicalModelPayload {
    expected_revision: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListLogicalModelsQuery {
    q: Option<String>,
    is_enabled: Option<bool>,
    target_model_id: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LogicalModelAvailabilityQuery {
    api_key_id: Option<i64>,
}

fn json_error(error: JsonRejection) -> ManagerApiError {
    ManagerApiError::ParamInvalid(Some(format!(
        "invalid Logical Model payload: {}",
        error.body_text()
    )))
}

async fn create_logical_model(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    payload: Result<Json<CreateLogicalModelPayload>, JsonRejection>,
) -> Result<HttpResult<LogicalModelView>, ManagerApiError> {
    let Json(payload) = payload.map_err(json_error)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .logical_model
            .create_audited(
                &actor,
                CreateLogicalModelInput {
                    public_name: payload.public_name,
                    description: payload.description,
                    target_model_id: payload.target_model_id,
                    is_enabled: payload.is_enabled,
                    capability_policy: payload.capability_policy,
                },
            )
            .await?,
    ))
}

async fn list_logical_models(
    State(app_state): State<Arc<AppState>>,
    query: Result<Query<ListLogicalModelsQuery>, QueryRejection>,
) -> Result<HttpResult<Vec<LogicalModelView>>, ManagerApiError> {
    let Query(query) = query.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid query parameters: {error}")))
    })?;
    let q = query.q.map(|value| value.to_lowercase());
    let items = app_state
        .admin()
        .logical_model
        .list()
        .await?
        .into_iter()
        .filter(|item| {
            q.as_ref()
                .is_none_or(|q| item.public_name.to_lowercase().contains(q))
                && query
                    .is_enabled
                    .is_none_or(|value| item.is_enabled == value)
                && query
                    .target_model_id
                    .is_none_or(|value| item.target_model_id == value)
        })
        .collect();
    Ok(HttpResult::new(items))
}

async fn get_logical_model(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<LogicalModelView>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().logical_model.get(id).await?,
    ))
}

async fn update_logical_model(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateLogicalModelPayload>, JsonRejection>,
) -> Result<HttpResult<LogicalModelView>, ManagerApiError> {
    let Json(payload) = payload.map_err(json_error)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .logical_model
            .update_audited(
                &actor,
                id,
                UpdateLogicalModelInput {
                    expected_revision: payload.expected_revision,
                    draft: CapabilityLogicalModelDraft {
                        public_name: payload.public_name,
                        target_model_id: payload.target_model_id,
                        is_enabled: payload.is_enabled,
                        capability_policy: payload.capability_policy,
                        description: payload.description,
                    },
                },
            )
            .await?,
    ))
}

async fn delete_logical_model(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(id): Path<i64>,
    payload: Result<Json<DeleteLogicalModelPayload>, JsonRejection>,
) -> Result<HttpResult<()>, ManagerApiError> {
    let Json(payload) = payload.map_err(json_error)?;
    app_state
        .admin()
        .logical_model
        .delete_audited(&actor, id, payload.expected_revision)
        .await?;
    Ok(HttpResult::new(()))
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
            .availability(app_state.user_model_access(), id, query.api_key_id)
            .await?,
    ))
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

pub(super) fn create_logical_model_router() -> StateRouter {
    create_state_router().nest(
        "/logical_model",
        create_state_router()
            .route("/", post(create_logical_model))
            .route("/list", get(list_logical_models))
            .route("/public-name-registry", get(get_public_name_registry))
            .route(
                "/{id}",
                get(get_logical_model)
                    .put(update_logical_model)
                    .delete(delete_logical_model),
            )
            .route("/{id}/availability", get(get_logical_model_availability)),
    )
}

#[cfg(test)]
mod tests;
