use std::sync::Arc;

use axum::{
    extract::{Json, Path, State, rejection::JsonRejection},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};

use crate::{
    controller::ManagerApiError,
    service::{
        admin::model::{
            CreateModelInput, ModelBillingReadiness, ModelChannelSummary, ModelDetail,
            ModelRateCardMutationResult, ModelRateCardSummary, UpdateModelInput,
            project_model_billing_readiness,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
};
use cyder_domain::{
    enums::{BillingMode, ModelKind},
    model::{Model, ModelSummaryItem},
};

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InsertModelRequest {
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    #[serde(default = "default_true")]
    pub is_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateModelRequest {
    pub expected_revision: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
}

#[derive(Debug, Serialize)]
struct ModelResponse<T> {
    #[serde(flatten)]
    model: T,
    channel: ModelChannelSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

#[derive(Debug, Serialize)]
struct ModelDetailResponse {
    #[serde(flatten)]
    detail: ModelDetail,
    channel: ModelChannelSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

async fn global_fx_ready(app_state: &AppState) -> Result<bool, ManagerApiError> {
    app_state
        .admin()
        .fx_rate
        .status()
        .await
        .map(|status| status.latest_fact_id.is_some())
        .map_err(|_| {
            ManagerApiError::DatabaseFatal(Some(
                "failed to load global FX readiness for Model response".to_string(),
            ))
        })
}

async fn project_response<T>(
    app_state: &AppState,
    model_id: i64,
    billing_mode: BillingMode,
    model: T,
) -> Result<ModelResponse<T>, ManagerApiError> {
    let channel = app_state
        .admin()
        .model
        .explain_model_channel(model_id)
        .await?;
    let rate_card = app_state
        .admin()
        .model
        .load_rate_card_summaries(&[model_id])
        .await?
        .remove(&model_id);
    let rate_card_ready = rate_card
        .as_ref()
        .is_some_and(|rate_card| rate_card.current_version.is_some());
    let fx_ready = if billing_mode == BillingMode::Metered && rate_card_ready {
        global_fx_ready(app_state).await?
    } else {
        false
    };
    Ok(ModelResponse {
        model,
        channel,
        rate_card,
        billing_readiness: project_model_billing_readiness(billing_mode, rate_card_ready, fx_ready),
    })
}

async fn insert_model(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<InsertModelRequest>, JsonRejection>,
) -> Result<HttpResult<ModelResponse<Model>>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Model payload: {}",
            error.body_text()
        )))
    })?;
    let created = app_state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id: request.provider_id,
            public_name: request.public_name,
            upstream_model_name: request.upstream_model_name,
            model_kind: request.model_kind,
            billing_mode: request.billing_mode,
            is_enabled: request.is_enabled,
        })
        .await?;
    let response = project_response(&app_state, created.id, created.billing_mode, created).await?;
    Ok(HttpResult::new(response))
}

async fn update_model(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateModelRequest>, JsonRejection>,
) -> Result<HttpResult<Model>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Model payload: {}",
            error.body_text()
        )))
    })?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .update_model(
                id,
                UpdateModelInput {
                    expected_revision: request.expected_revision,
                    public_name: request.public_name,
                    upstream_model_name: request.upstream_model_name,
                    billing_mode: request.billing_mode,
                    is_enabled: request.is_enabled,
                    direct_access_enabled: request.direct_access_enabled,
                },
            )
            .await?,
    ))
}

async fn list_models(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ModelResponse<Model>>>, ManagerApiError> {
    let models = app_state.admin().model.list_models().await?;
    let mut response = Vec::with_capacity(models.len());
    for model in models {
        response.push(project_response(&app_state, model.id, model.billing_mode, model).await?);
    }
    Ok(HttpResult::new(response))
}

async fn list_model_summaries(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ModelResponse<ModelSummaryItem>>>, ManagerApiError> {
    let models = app_state.admin().model.list_model_summaries().await?;
    let mut response = Vec::with_capacity(models.len());
    for model in models {
        response.push(project_response(&app_state, model.id, model.billing_mode, model).await?);
    }
    Ok(HttpResult::new(response))
}

async fn get_model_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelDetailResponse>, ManagerApiError> {
    let detail = app_state.admin().model.get_model_detail(id).await?;
    let channel = app_state.admin().model.explain_model_channel(id).await?;
    let rate_card = app_state
        .admin()
        .model
        .load_rate_card_summaries(&[id])
        .await?
        .remove(&id);
    let rate_card_ready = rate_card
        .as_ref()
        .is_some_and(|rate_card| rate_card.current_version.is_some());
    let fx_ready = if detail.model.billing_mode == BillingMode::Metered && rate_card_ready {
        global_fx_ready(&app_state).await?
    } else {
        false
    };
    Ok(HttpResult::new(ModelDetailResponse {
        billing_readiness: project_model_billing_readiness(
            detail.model.billing_mode,
            rate_card_ready,
            fx_ready,
        ),
        detail,
        channel,
        rate_card,
    }))
}

async fn get_model_channel(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelChannelSummary>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().model.explain_model_channel(id).await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateModelRateCardRequest {
    expected_revision: i64,
    billing_mode: BillingMode,
    current_rate_card_id: Option<i64>,
}

async fn update_model_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResult>, ManagerApiError> {
    let Json(request) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Model Rate Card payload: {}",
            error.body_text()
        )))
    })?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .update_rate_card_governance(
                id,
                request.expected_revision,
                request.billing_mode,
                request.current_rate_card_id,
            )
            .await?,
    ))
}

pub(super) fn create_model_controller_router() -> StateRouter {
    create_state_router().nest(
        "/model",
        create_state_router()
            .route("/", post(insert_model))
            .route("/summary/list", get(list_model_summaries))
            .route("/list", get(list_models))
            .route("/{id}/channel", get(get_model_channel))
            .route("/{id}/rate-card", put(update_model_rate_card))
            .route("/{id}", put(update_model))
            .route("/{id}/detail", get(get_model_detail))
            .route(
                "/{id}/logical-model/quick-publish",
                post(super::lifecycle::quick_publish),
            )
            .route(
                "/{id}/deletion/preview",
                post(super::lifecycle::preview_model_deletion),
            )
            .route(
                "/{id}/deletion/apply",
                post(super::lifecycle::apply_model_deletion),
            ),
    )
}

#[cfg(test)]
mod tests;
