use std::sync::Arc;

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    controller::error::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        cost_analysis::{
            CostAnalysisError, CostAnalysisReconciliationResult, CostAnalysisStatus,
            DashboardPeriodOverviewRequest, DashboardPeriodOverviewResponse, UsdBackfillRunV2,
            UsdBackfillStartError,
        },
    },
    utils::HttpResult,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconciliationRequest {
    start_time: i64,
    end_time: i64,
    limit: Option<usize>,
}

async fn status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<CostAnalysisStatus>, ManagerApiError> {
    app_state
        .cost_analysis()
        .status()
        .await
        .map(HttpResult::new)
        .map_err(|_| ManagerApiError::DatabaseFatal(None))
}

async fn reconcile(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<ReconciliationRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisReconciliationResult>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    app_state
        .cost_analysis()
        .reconcile_range(
            payload.start_time,
            payload.end_time,
            payload.limit.unwrap_or(500),
        )
        .await
        .map(HttpResult::new)
        .map_err(|_| ManagerApiError::DatabaseFatal(None))
}

async fn dashboard_period(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<DashboardPeriodOverviewRequest>, JsonRejection>,
) -> Result<HttpResult<DashboardPeriodOverviewResponse>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    app_state
        .cost_analysis()
        .dashboard_period_overview(payload)
        .await
        .map(HttpResult::new)
        .map_err(|error| match error {
            CostAnalysisError::InvalidRequest(message) => {
                ManagerApiError::ParamInvalid(Some(message))
            }
            CostAnalysisError::QueryScopeTooLarge => ManagerApiError::ParamInvalid(Some(
                "dashboard period contains too many buckets".into(),
            )),
            CostAnalysisError::Storage | CostAnalysisError::ProjectionIntegrity => {
                ManagerApiError::DatabaseFatal(None)
            }
        })
}

async fn usd_backfill_start(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<UsdBackfillRunV2>, ManagerApiError> {
    app_state
        .start_usd_backfill()
        .await
        .map(HttpResult::new)
        .map_err(|error| match error {
            UsdBackfillStartError::NoWork => {
                ManagerApiError::ParamInvalid(Some("USD backfill has no work".into()))
            }
            UsdBackfillStartError::ShuttingDown => {
                ManagerApiError::InternalServerError(Some("shutdown in progress".into()))
            }
            UsdBackfillStartError::AlreadyRunning => {
                ManagerApiError::DatabaseDup(Some("USD backfill is already running".into()))
            }
            UsdBackfillStartError::Storage(_) => ManagerApiError::DatabaseFatal(None),
        })
}

async fn usd_backfill_status(
    State(app_state): State<Arc<AppState>>,
) -> HttpResult<Option<UsdBackfillRunV2>> {
    HttpResult::new(app_state.cost_analysis().usd_backfill_status().await)
}

pub(super) fn create_cost_analysis_router() -> StateRouter {
    create_state_router().nest(
        "/cost-analysis",
        create_state_router()
            .route("/status", get(status))
            .route("/dashboard-period", post(dashboard_period))
            .route("/reconciliation/run", post(reconcile))
            .route(
                "/usd-backfill",
                post(usd_backfill_start).get(usd_backfill_status),
            )
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}
