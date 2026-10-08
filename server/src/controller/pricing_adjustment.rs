use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    routing::{delete, get, post},
};
use serde::Deserialize;

use crate::service::admin::rate_card::{
    CreatePricingAdjustmentInput, PricingAdjustmentDetail, PricingAdjustmentListPage,
    PricingAdjustmentPhase,
};
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::utils::HttpResult;

use super::ManagerApiError;

#[derive(Debug, Deserialize, Default)]
struct ListQuery {
    model_id: Option<i64>,
    phase: Option<PricingAdjustmentPhase>,
    active_at: Option<i64>,
    page: Option<usize>,
    page_size: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRequest {
    model_id: i64,
    name: String,
    description: Option<String>,
    factor_ppm: i64,
    starts_at: i64,
    ends_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StopRequest {
    stopped_at: i64,
}

fn json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Pricing Adjustment payload: {}",
            error.body_text()
        )))
    })
}

async fn list_adjustments(
    State(app_state): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
) -> Result<HttpResult<PricingAdjustmentListPage>, ManagerApiError> {
    let mut items = app_state
        .admin()
        .rate_card
        .list_adjustments(query.model_id)
        .await?;
    if let Some(phase) = query.phase {
        items.retain(|item| item.phase == phase);
    }
    if let Some(active_at) = query.active_at {
        items.retain(|item| {
            item.starts_at <= active_at && active_at < item.stopped_at.unwrap_or(item.ends_at)
        });
    }
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    if page == 0 || !(1..=200).contains(&page_size) {
        return Err(ManagerApiError::ParamInvalid(Some(
            "page must be positive and page_size must be 1..=200".into(),
        )));
    }
    let total = items.len();
    let start = page.saturating_sub(1).saturating_mul(page_size);
    let items = items.into_iter().skip(start).take(page_size).collect();
    Ok(HttpResult::new(PricingAdjustmentListPage {
        page,
        page_size,
        total,
        items,
    }))
}

async fn create_adjustment(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRequest>, JsonRejection>,
) -> Result<HttpResult<PricingAdjustmentDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_adjustment_audited(
                &actor,
                CreatePricingAdjustmentInput {
                    model_id: request.model_id,
                    name: request.name,
                    description: request.description,
                    factor_ppm: request.factor_ppm,
                    starts_at: request.starts_at,
                    ends_at: request.ends_at,
                },
            )
            .await?,
    ))
}

async fn stop_adjustment(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<StopRequest>, JsonRejection>,
) -> Result<HttpResult<PricingAdjustmentDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .stop_adjustment_audited(&actor, id, request.stopped_at)
            .await?,
    ))
}

async fn delete_adjustment(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<()>, ManagerApiError> {
    app_state
        .admin()
        .rate_card
        .delete_adjustment_audited(&actor, id)
        .await?;
    Ok(HttpResult::new(()))
}

pub(super) fn create_pricing_adjustment_router() -> StateRouter {
    create_state_router()
        .route("/pricing-adjustment/list", get(list_adjustments))
        .route("/pricing-adjustment", post(create_adjustment))
        .route("/pricing-adjustment/{id}/stop", post(stop_adjustment))
        .route("/pricing-adjustment/{id}", delete(delete_adjustment))
}
