use std::sync::Arc;

use axum::extract::State;
use serde::Serialize;

use crate::{
    controller::error::ManagerApiError,
    service::{app_state::AppState, runtime::RuntimeStateBackendOperatorStatus},
    utils::HttpResult,
};
use cyder_database::stat::{SystemOverviewStats, TodayRequestRecordStats};

use super::configured_timezone;

#[derive(Serialize, Debug)]
pub(super) struct SystemOverviewResponse {
    #[serde(flatten)]
    stats: SystemOverviewStats,
    runtime_state_backend: RuntimeStateBackendOperatorStatus,
}

pub(super) async fn system_overview_stats(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<SystemOverviewResponse>, ManagerApiError> {
    let stats = app_state.metrics().system_overview_stats().await?;
    let runtime_state_backend = app_state.runtime_state_backend_operator_status().await;
    Ok(HttpResult::new(SystemOverviewResponse {
        stats,
        runtime_state_backend,
    }))
}

pub(super) async fn today_request_record_stats(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<TodayRequestRecordStats>, ManagerApiError> {
    let timezone = configured_timezone(&app_state);
    let stats = app_state
        .metrics()
        .today_request_record_stats(timezone.as_deref())
        .await?;
    Ok(HttpResult::new(stats))
}
