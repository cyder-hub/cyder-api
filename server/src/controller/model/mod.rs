use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    extract::{Json, Path, State, rejection::JsonRejection},
    routing::{delete, get, post, put},
};
use serde::Deserialize;

use crate::{
    controller::ManagerApiError,
    service::{
        admin::model::{
            BillingProfileView, CapabilityModelView, CreateBillingProfileInput, CreateModelInput,
            ModelDetail, UpdateBillingProfileInput, UpdateModelInput,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    model::{
        BillingScene, CapabilityModelDraft, ModelAccountingProfileDraft, ModelCapability,
        ModelCapabilitySet,
    },
};

mod batch;

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BillingProfilePayload {
    scene: BillingScene,
    accounting_mode: AccountingMode,
    rate_card_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InsertModelRequest {
    provider_id: i64,
    public_name: String,
    upstream_model_name: String,
    capabilities: Vec<ModelCapability>,
    #[serde(default)]
    default_image_tool_model_id: Option<i64>,
    #[serde(default = "default_true")]
    is_enabled: bool,
    #[serde(default = "default_true")]
    direct_access_enabled: bool,
    #[serde(default)]
    billing_profiles: Vec<BillingProfilePayload>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateModelRequest {
    expected_revision: i64,
    public_name: String,
    upstream_model_name: String,
    capabilities: Vec<ModelCapability>,
    default_image_tool_model_id: Option<i64>,
    is_enabled: bool,
    direct_access_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateBillingProfileRequest {
    expected_revision: i64,
    accounting_mode: AccountingMode,
    rate_card_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteModelRequest {
    expected_revision: i64,
}

fn json_error(resource: &str, error: JsonRejection) -> ManagerApiError {
    ManagerApiError::ParamInvalid(Some(format!(
        "invalid {resource} payload: {}",
        error.body_text()
    )))
}

fn capabilities(values: Vec<ModelCapability>) -> Result<ModelCapabilitySet, ManagerApiError> {
    ModelCapabilitySet::try_from_vec(values)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))
}

async fn insert_model(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    payload: Result<Json<InsertModelRequest>, JsonRejection>,
) -> Result<HttpResult<CapabilityModelView>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| json_error("Model", error))?;
    let created = app_state
        .admin()
        .model
        .create_model_audited(
            &actor,
            CreateModelInput {
                provider_id: request.provider_id,
                public_name: request.public_name,
                upstream_model_name: request.upstream_model_name,
                is_enabled: request.is_enabled,
                direct_access_enabled: request.direct_access_enabled,
                capabilities: capabilities(request.capabilities)?,
                default_image_tool_model_id: request.default_image_tool_model_id,
                billing_profiles: request
                    .billing_profiles
                    .into_iter()
                    .map(|profile| CreateBillingProfileInput {
                        scene: profile.scene,
                        accounting_mode: profile.accounting_mode,
                        rate_card_id: profile.rate_card_id,
                    })
                    .collect(),
            },
        )
        .await?;
    Ok(HttpResult::new(created))
}

async fn update_model(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateModelRequest>, JsonRejection>,
) -> Result<HttpResult<CapabilityModelView>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| json_error("Model", error))?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .update_model_audited(
                &actor,
                id,
                UpdateModelInput {
                    expected_revision: request.expected_revision,
                    draft: CapabilityModelDraft {
                        public_name: request.public_name,
                        upstream_model_name: request.upstream_model_name,
                        is_enabled: request.is_enabled,
                        direct_access_enabled: request.direct_access_enabled,
                        capabilities: capabilities(request.capabilities)?,
                        default_image_tool_model_id: request.default_image_tool_model_id,
                    },
                },
            )
            .await?,
    ))
}

async fn list_models(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<CapabilityModelView>>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().model.list_models().await?,
    ))
}

async fn get_model_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelDetail>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().model.get_model_detail(id).await?,
    ))
}

async fn update_billing_profile(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((id, scene)): Path<(i64, BillingScene)>,
    payload: Result<Json<UpdateBillingProfileRequest>, JsonRejection>,
) -> Result<HttpResult<BillingProfileView>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| json_error("Model Billing Profile", error))?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .update_billing_profile_audited(
                &actor,
                id,
                scene,
                UpdateBillingProfileInput {
                    expected_revision: request.expected_revision,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: request.accounting_mode,
                        rate_card_id: request.rate_card_id,
                    },
                },
            )
            .await?,
    ))
}

async fn delete_model(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(id): Path<i64>,
    payload: Result<Json<DeleteModelRequest>, JsonRejection>,
) -> Result<HttpResult<()>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| json_error("Model deletion", error))?;
    app_state
        .admin()
        .model
        .delete_model_audited(&actor, id, request.expected_revision)
        .await?;
    Ok(HttpResult::new(()))
}

pub(super) fn create_model_controller_router() -> StateRouter {
    create_state_router().nest(
        "/model",
        create_state_router()
            .merge(batch::router())
            .route("/", post(insert_model))
            .route("/list", get(list_models))
            .route(
                "/{id}",
                get(get_model_detail).put(update_model).delete(delete_model),
            )
            .route("/{id}/billing-profile/{scene}", put(update_billing_profile)),
    )
}

#[cfg(test)]
mod tests;
