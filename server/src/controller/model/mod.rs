use axum::{
    extract::{Json, Path, State, rejection::JsonRejection}, // Added State
    routing::{get, post, put},
};
use cyder_database::model_source_binding::ModelSourceConfigMutationPreview;
use serde::Deserialize;
use std::sync::Arc;
use {
    crate::controller::ManagerApiError,
    crate::service::{
        admin::model::{
            CreateModelInput, ModelBillingReadiness, ModelDetail, ModelRateCardBindingSummary,
            ModelRateCardMutationResult, ModelRateCardSummary, ModelRateCardWarning,
            ModelSourceConfigSummary, ModelSourceExplain, ModelSourceSnapshotOwner,
            PublishRateCardDraftAndBindCommand, QuickCreateRateCardAndBindCommand,
            SetModelRateCardCommand, UnbindModelRateCardCommand, UpdateModelInput,
            project_model_billing_readiness,
        },
        admin::rate_card::RateCardSummary,
        app_state::{AppState, StateRouter, create_state_router},
    },
    crate::utils::HttpResult, // Import HttpResult
    cyder_domain::cost::rate_card::BindingExpectation,
    cyder_domain::enums::{BillingMode, ModelKind},
    cyder_domain::logical_model::LogicalPublicNameImpactFingerprint,
    cyder_domain::model::{Model, ModelSourceConfig, ModelSummaryItem},
}; // Added Arc

use super::rate_card::{RateCardHttpError, json_payload, parse_positive_i64};

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InsertModelRequest {
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    #[serde(default = "default_true")]
    pub is_enabled: bool,
    pub source_config: Option<ModelSourceConfig>,
}

#[derive(Debug, serde::Serialize)]
struct ModelResponse {
    #[serde(flatten)]
    model: Model,
    source_config: ModelSourceConfigSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

#[derive(Debug, serde::Serialize)]
struct ModelSummaryResponse {
    #[serde(flatten)]
    summary: ModelSummaryItem,
    source_config: ModelSourceConfigSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

#[derive(Debug, serde::Serialize)]
struct ModelDetailResponse {
    #[serde(flatten)]
    detail: ModelDetail,
    source_config: ModelSourceConfigSummary,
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

async fn insert_model(
    State(app_state): State<Arc<AppState>>,
    Json(request): Json<InsertModelRequest>,
) -> Result<HttpResult<ModelResponse>, ManagerApiError> {
    let created_model = app_state
        .admin()
        .model
        .create_model_with_source_config(
            CreateModelInput {
                provider_id: request.provider_id,
                model_name: request.model_name,
                real_model_name: request.real_model_name,
                model_kind: request.model_kind,
                billing_mode: request.billing_mode,
                is_enabled: request.is_enabled,
            },
            request.source_config,
        )
        .await?;
    let source_config = app_state
        .admin()
        .model
        .get_model_source_config_summary(created_model.id)
        .await?;

    Ok(HttpResult::new(ModelResponse {
        billing_readiness: project_model_billing_readiness(
            created_model.billing_mode,
            false,
            false,
        ),
        model: created_model,
        source_config,
        rate_card: None,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateModelRequest {
    // pub provider_id: Option<i64>, // Removed: Provider ID is not updatable this way
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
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
    let updated_model = app_state
        .admin()
        .model
        .update_model(
            id,
            UpdateModelInput {
                model_name: request.model_name,
                real_model_name: request.real_model_name,
                billing_mode: request.billing_mode,
                is_enabled: request.is_enabled,
                is_direct_access_enabled: request.is_direct_access_enabled,
            },
        )
        .await?;

    Ok(HttpResult::new(updated_model))
}

async fn list_models(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ModelResponse>>, ManagerApiError> {
    let models = app_state.admin().model.list_models().await?;
    let owners = models
        .iter()
        .map(|model| ModelSourceSnapshotOwner {
            model_id: model.id,
            provider_id: model.provider_id,
            model_kind: model.model_kind,
            source_selection_mode: model.source_selection_mode.clone(),
        })
        .collect::<Vec<_>>();
    let summaries = app_state
        .admin()
        .model
        .load_source_config_summaries(&owners)
        .await?;
    let mut rate_cards = app_state
        .admin()
        .model
        .load_rate_card_summaries(&models.iter().map(|model| model.id).collect::<Vec<_>>())
        .await?;
    let needs_fx = models.iter().any(|model| {
        model.billing_mode == BillingMode::Metered
            && rate_cards
                .get(&model.id)
                .is_some_and(|rate_card| rate_card.current_version.is_some())
    });
    let fx_ready = if needs_fx {
        global_fx_ready(&app_state).await?
    } else {
        false
    };
    let response = models
        .into_iter()
        .map(|model| {
            let source_config = summaries.get(&model.id).cloned().ok_or_else(|| {
                ManagerApiError::DatabaseFatal(Some(format!(
                    "source config summary for model {} was not loaded",
                    model.id
                )))
            })?;
            let rate_card = rate_cards.remove(&model.id);
            let billing_readiness = project_model_billing_readiness(
                model.billing_mode,
                rate_card
                    .as_ref()
                    .is_some_and(|rate_card| rate_card.current_version.is_some()),
                fx_ready,
            );
            Ok(ModelResponse {
                rate_card,
                billing_readiness,
                model,
                source_config,
            })
        })
        .collect::<Result<Vec<_>, ManagerApiError>>()?;
    Ok(HttpResult::new(response))
}

async fn list_model_summaries(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ModelSummaryResponse>>, ManagerApiError> {
    let summaries = app_state.admin().model.list_model_summaries().await?;
    let owners = summaries
        .iter()
        .map(|summary| ModelSourceSnapshotOwner {
            model_id: summary.id,
            provider_id: summary.provider_id,
            model_kind: summary.model_kind,
            source_selection_mode: summary.source_selection_mode.clone(),
        })
        .collect::<Vec<_>>();
    let source_configs = app_state
        .admin()
        .model
        .load_source_config_summaries(&owners)
        .await?;
    let mut rate_cards = app_state
        .admin()
        .model
        .load_rate_card_summaries(
            &summaries
                .iter()
                .map(|summary| summary.id)
                .collect::<Vec<_>>(),
        )
        .await?;
    let needs_fx = summaries.iter().any(|summary| {
        summary.billing_mode == BillingMode::Metered
            && rate_cards
                .get(&summary.id)
                .is_some_and(|rate_card| rate_card.current_version.is_some())
    });
    let fx_ready = if needs_fx {
        global_fx_ready(&app_state).await?
    } else {
        false
    };
    let response = summaries
        .into_iter()
        .map(|summary| {
            let source_config = source_configs.get(&summary.id).cloned().ok_or_else(|| {
                ManagerApiError::DatabaseFatal(Some(format!(
                    "source config summary for model {} was not loaded",
                    summary.id
                )))
            })?;
            let rate_card = rate_cards.remove(&summary.id);
            let billing_readiness = project_model_billing_readiness(
                summary.billing_mode,
                rate_card
                    .as_ref()
                    .is_some_and(|rate_card| rate_card.current_version.is_some()),
                fx_ready,
            );
            Ok(ModelSummaryResponse {
                rate_card,
                billing_readiness,
                summary,
                source_config,
            })
        })
        .collect::<Result<Vec<_>, ManagerApiError>>()?;
    Ok(HttpResult::new(response))
}

async fn get_model_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelDetailResponse>, ManagerApiError> {
    let detail = app_state.admin().model.get_model_detail(id).await?;
    let source_config = app_state
        .admin()
        .model
        .get_model_source_config_summary(id)
        .await?;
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
        source_config,
        rate_card,
    }))
}

async fn get_model_source_config(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelSourceConfigSummary>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .get_model_source_config_summary(id)
            .await?,
    ))
}

async fn preview_model_source_config_replacement(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<ModelSourceConfig>, JsonRejection>,
) -> Result<HttpResult<ModelSourceConfigMutationPreview>, ManagerApiError> {
    let Json(source_config) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Model Source Config payload: {}",
            error.body_text()
        )))
    })?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .preview_model_source_config_replacement(id, source_config)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyModelSourceConfigRequest {
    source_config: ModelSourceConfig,
    contract_version: u16,
    state_fingerprint: String,
}

async fn apply_model_source_config_replacement(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<ApplyModelSourceConfigRequest>, JsonRejection>,
) -> Result<HttpResult<ModelSourceConfigSummary>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Model Source Config Apply payload: {}",
            error.body_text()
        )))
    })?;
    let state_fingerprint =
        LogicalPublicNameImpactFingerprint::parse_hex(&payload.state_fingerprint)
            .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    app_state
        .admin()
        .model
        .apply_model_source_config_replacement(
            id,
            payload.source_config,
            payload.contract_version,
            state_fingerprint,
        )
        .await?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .get_model_source_config_summary(id)
            .await?,
    ))
}

async fn explain_model_source_config(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelSourceExplain>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .explain_model_source_config(id)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetModelRateCardRequest {
    rate_card_id: i64,
    expected_binding: BindingExpectation,
    #[serde(default)]
    allow_no_effective_version: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnbindModelRateCardRequest {
    expected_binding: BindingExpectation,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuickCreateModelRateCardRequest {
    expected_binding: BindingExpectation,
    name: String,
    description: Option<String>,
    currency_code: String,
    uncached_input_amount_picos: i64,
    output_amount_picos: i64,
    cache_write_amount_picos: Option<i64>,
    cache_read_amount_picos: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishModelRateCardRequest {
    rate_card_id: i64,
    expected_card_revision: i64,
    expected_draft_revision: i64,
    expected_binding: BindingExpectation,
}

#[derive(Debug, serde::Serialize)]
struct ModelRateCardMutationResponse {
    model_id: i64,
    previous_rate_card_id: Option<i64>,
    binding: Option<ModelRateCardBindingSummary>,
    binding_changed: bool,
    warnings: Vec<ModelRateCardWarning>,
    rate_card: Option<RateCardSummary>,
}

impl From<ModelRateCardMutationResult> for ModelRateCardMutationResponse {
    fn from(value: ModelRateCardMutationResult) -> Self {
        Self {
            model_id: value.model_id,
            previous_rate_card_id: value.previous_rate_card_id,
            binding: value.binding,
            binding_changed: value.binding_changed,
            warnings: value.warnings,
            rate_card: value.rate_card.map(|detail| detail.summary),
        }
    }
}

async fn set_model_rate_card_binding(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<SetModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .set_rate_card_binding(SetModelRateCardCommand {
                model_id: id,
                rate_card_id: request.rate_card_id,
                expected_binding: request.expected_binding,
                allow_no_effective_version: request.allow_no_effective_version,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

async fn unbind_model_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<UnbindModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .unbind_rate_card(UnbindModelRateCardCommand {
                model_id: id,
                expected_binding: request.expected_binding,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

async fn quick_create_model_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<QuickCreateModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .quick_create_rate_card_and_bind(QuickCreateRateCardAndBindCommand {
                model_id: id,
                expected_binding: request.expected_binding,
                name: request.name,
                description: request.description,
                currency_code: request.currency_code,
                uncached_input_amount_picos: request.uncached_input_amount_picos,
                output_amount_picos: request.output_amount_picos,
                cache_write_amount_picos: request.cache_write_amount_picos,
                cache_read_amount_picos: request.cache_read_amount_picos,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

async fn publish_model_rate_card_and_bind(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<PublishModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model
            .publish_rate_card_draft_and_bind(PublishRateCardDraftAndBindCommand {
                model_id: id,
                rate_card_id: request.rate_card_id,
                expected_card_revision: request.expected_card_revision,
                expected_draft_revision: request.expected_draft_revision,
                expected_binding: request.expected_binding,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

pub(super) fn create_model_controller_router() -> StateRouter {
    create_state_router().nest(
        "/model",
        create_state_router()
            .route("/", post(insert_model))
            .route("/summary/list", get(list_model_summaries))
            .route("/list", get(list_models))
            .route("/{id}/source-config", get(get_model_source_config))
            .route(
                "/{id}/source-config/preview",
                post(preview_model_source_config_replacement),
            )
            .route(
                "/{id}/source-config/apply",
                post(apply_model_source_config_replacement),
            )
            .route(
                "/{id}/source-config/explain",
                get(explain_model_source_config),
            )
            .route(
                "/{id}/rate-card-binding",
                put(set_model_rate_card_binding).delete(unbind_model_rate_card),
            )
            .route(
                "/{id}/rate-card/quick-create",
                post(quick_create_model_rate_card),
            )
            .route(
                "/{id}/rate-card/publish-and-bind",
                post(publish_model_rate_card_and_bind),
            )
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
