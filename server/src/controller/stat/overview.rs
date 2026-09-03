use std::sync::Arc;

use axum::extract::{RawQuery, State};
use serde::Serialize;

use crate::{
    controller::error::ManagerApiError,
    service::{app_state::AppState, runtime::RuntimeStateBackendOperatorStatus},
    utils::HttpResult,
};
use cyder_database::stat::{SystemOverviewStats, TodayRequestRecordStats};

use super::{
    configured_timezone, reject_query,
    task_supervision::{TaskSupervisionResponse, project_task_supervision},
};

#[derive(Serialize, Debug)]
pub(super) struct SystemOverviewResponse {
    #[serde(flatten)]
    stats: SystemOverviewStats,
    runtime_state_backend: RuntimeStateBackendOperatorStatus,
    task_supervision: TaskSupervisionResponse,
}

pub(super) async fn system_overview_stats(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<SystemOverviewResponse>, ManagerApiError> {
    reject_query(raw_query.as_deref())?;
    let stats = app_state.metrics().system_overview_stats().await?;
    let runtime_state_backend = app_state.runtime_state_backend_operator_status().await;
    let task_supervision = project_task_supervision(app_state.task_supervision_snapshot())
        .map_err(|error| error.into_manager_error())?;
    Ok(HttpResult::new(SystemOverviewResponse {
        stats,
        runtime_state_backend,
        task_supervision,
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
