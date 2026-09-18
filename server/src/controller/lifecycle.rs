use std::sync::Arc;

use axum::extract::{Json, Path, State, rejection::JsonRejection};
use cyder_database::logical_model_lifecycle::{
    LifecycleApplyResult, LifecyclePreview, QuickPublishRepositoryOutcome,
};
use cyder_domain::logical_model::{
    LogicalModel,
    lifecycle::{LifecycleStateFingerprint, LifecycleStateProjectionV3},
};
use serde::{Deserialize, Serialize};

use crate::{service::app_state::AppState, utils::HttpResult};

use super::ManagerApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QuickPublishRequest {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TargetSwitchPreviewRequest {
    target_model_id: i64,
    expected_revision: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TargetSwitchApplyRequest {
    target_model_id: i64,
    expected_revision: i64,
    contract_version: u16,
    state_fingerprint: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LifecycleApplyRequest {
    contract_version: u16,
    state_fingerprint: String,
}

#[derive(Debug, Serialize)]
pub(super) struct LifecyclePreviewResponse {
    projection: LifecycleStateProjectionV3,
    state_fingerprint: LifecycleStateFingerprint,
    requires_expanded_confirmation: bool,
}

impl From<LifecyclePreview> for LifecyclePreviewResponse {
    fn from(preview: LifecyclePreview) -> Self {
        let requires_expanded_confirmation = preview.projection.requires_expanded_confirmation();
        Self {
            projection: preview.projection,
            state_fingerprint: preview.state_fingerprint,
            requires_expanded_confirmation,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum QuickPublishResponse {
    Created {
        logical_model: LogicalModel,
    },
    Unchanged {
        logical_model: LogicalModel,
    },
    SwitchRequiresConfirmation {
        logical_model: LogicalModel,
        preview: LifecyclePreviewResponse,
    },
}

impl From<QuickPublishRepositoryOutcome> for QuickPublishResponse {
    fn from(outcome: QuickPublishRepositoryOutcome) -> Self {
        match outcome {
            QuickPublishRepositoryOutcome::Created { logical_model } => {
                Self::Created { logical_model }
            }
            QuickPublishRepositoryOutcome::Unchanged { logical_model } => {
                Self::Unchanged { logical_model }
            }
            QuickPublishRepositoryOutcome::SwitchRequiresConfirmation {
                logical_model,
                preview,
            } => Self::SwitchRequiresConfirmation {
                logical_model,
                preview: preview.into(),
            },
        }
    }
}

pub(super) async fn quick_publish(
    State(app_state): State<Arc<AppState>>,
    Path(model_id): Path<i64>,
    payload: Result<Json<QuickPublishRequest>, JsonRejection>,
) -> Result<HttpResult<QuickPublishResponse>, ManagerApiError> {
    require_positive_id(model_id, "model_id")?;
    let payload = lifecycle_json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .quick_publish(model_id, payload.name)
            .await?
            .into(),
    ))
}

pub(super) async fn preview_target_switch(
    State(app_state): State<Arc<AppState>>,
    Path(logical_model_id): Path<i64>,
    payload: Result<Json<TargetSwitchPreviewRequest>, JsonRejection>,
) -> Result<HttpResult<LifecyclePreviewResponse>, ManagerApiError> {
    require_positive_id(logical_model_id, "logical_model_id")?;
    let payload = lifecycle_json_payload(payload)?;
    require_positive_id(payload.target_model_id, "target_model_id")?;
    require_non_negative_revision(payload.expected_revision)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .preview_target_switch(
                logical_model_id,
                payload.target_model_id,
                payload.expected_revision,
            )
            .await?
            .into(),
    ))
}

pub(super) async fn apply_target_switch(
    State(app_state): State<Arc<AppState>>,
    Path(logical_model_id): Path<i64>,
    payload: Result<Json<TargetSwitchApplyRequest>, JsonRejection>,
) -> Result<HttpResult<LifecycleApplyResult>, ManagerApiError> {
    require_positive_id(logical_model_id, "logical_model_id")?;
    let payload = lifecycle_json_payload(payload)?;
    require_positive_id(payload.target_model_id, "target_model_id")?;
    require_non_negative_revision(payload.expected_revision)?;
    let fingerprint = parse_fingerprint(payload.contract_version, &payload.state_fingerprint)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .apply_target_switch(
                logical_model_id,
                payload.target_model_id,
                payload.expected_revision,
                payload.contract_version,
                fingerprint,
            )
            .await?,
    ))
}

pub(super) async fn preview_logical_model_deletion(
    State(app_state): State<Arc<AppState>>,
    Path(logical_model_id): Path<i64>,
) -> Result<HttpResult<LifecyclePreviewResponse>, ManagerApiError> {
    require_positive_id(logical_model_id, "logical_model_id")?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .preview_delete_logical_model(logical_model_id)
            .await?
            .into(),
    ))
}

pub(super) async fn apply_logical_model_deletion(
    State(app_state): State<Arc<AppState>>,
    Path(logical_model_id): Path<i64>,
    payload: Result<Json<LifecycleApplyRequest>, JsonRejection>,
) -> Result<HttpResult<LifecycleApplyResult>, ManagerApiError> {
    require_positive_id(logical_model_id, "logical_model_id")?;
    let payload = lifecycle_json_payload(payload)?;
    let fingerprint = parse_fingerprint(payload.contract_version, &payload.state_fingerprint)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .apply_delete_logical_model(logical_model_id, payload.contract_version, fingerprint)
            .await?,
    ))
}

pub(super) async fn preview_model_deletion(
    State(app_state): State<Arc<AppState>>,
    Path(model_id): Path<i64>,
) -> Result<HttpResult<LifecyclePreviewResponse>, ManagerApiError> {
    require_positive_id(model_id, "model_id")?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .preview_delete_model(model_id)
            .await?
            .into(),
    ))
}

pub(super) async fn apply_model_deletion(
    State(app_state): State<Arc<AppState>>,
    Path(model_id): Path<i64>,
    payload: Result<Json<LifecycleApplyRequest>, JsonRejection>,
) -> Result<HttpResult<LifecycleApplyResult>, ManagerApiError> {
    require_positive_id(model_id, "model_id")?;
    let payload = lifecycle_json_payload(payload)?;
    let fingerprint = parse_fingerprint(payload.contract_version, &payload.state_fingerprint)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .apply_delete_model(model_id, payload.contract_version, fingerprint)
            .await?,
    ))
}

pub(super) async fn preview_provider_deletion(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
) -> Result<HttpResult<LifecyclePreviewResponse>, ManagerApiError> {
    require_positive_id(provider_id, "provider_id")?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .preview_delete_provider(provider_id)
            .await?
            .into(),
    ))
}

pub(super) async fn apply_provider_deletion(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    payload: Result<Json<LifecycleApplyRequest>, JsonRejection>,
) -> Result<HttpResult<LifecycleApplyResult>, ManagerApiError> {
    require_positive_id(provider_id, "provider_id")?;
    let payload = lifecycle_json_payload(payload)?;
    let fingerprint = parse_fingerprint(payload.contract_version, &payload.state_fingerprint)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .lifecycle
            .apply_delete_provider(provider_id, payload.contract_version, fingerprint)
            .await?,
    ))
}

fn lifecycle_json_payload<T>(
    payload: Result<Json<T>, JsonRejection>,
) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid lifecycle JSON body: {}",
            error.body_text()
        )))
    })
}

fn require_positive_id(value: i64, field: &'static str) -> Result<(), ManagerApiError> {
    if value > 0 {
        Ok(())
    } else {
        Err(ManagerApiError::ParamInvalid(Some(format!(
            "{field} must be a positive identifier"
        ))))
    }
}

fn require_non_negative_revision(value: i64) -> Result<(), ManagerApiError> {
    if value >= 0 {
        Ok(())
    } else {
        Err(ManagerApiError::ParamInvalid(Some(
            "expected_revision must be non-negative".to_string(),
        )))
    }
}

fn parse_fingerprint(
    contract_version: u16,
    value: &str,
) -> Result<LifecycleStateFingerprint, ManagerApiError> {
    LifecycleStateFingerprint::parse_for_contract(contract_version, value)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))
}

#[cfg(test)]
mod tests;
