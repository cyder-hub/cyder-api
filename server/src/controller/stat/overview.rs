use std::sync::Arc;

use axum::extract::{RawQuery, State};
use chrono::{TimeZone, Utc};
use cyder_database::{query_v2::RequestStatV2, user::UserRepository};
use serde::Serialize;

use crate::{
    controller::error::ManagerApiError,
    service::{app_state::AppState, runtime::RuntimeStateBackendOperatorStatus},
    utils::HttpResult,
};

use super::{
    dashboard::ManagerSystemOverview,
    reject_query,
    task_supervision::{TaskSupervisionResponse, project_task_supervision},
};

#[derive(Serialize, Debug)]
pub(super) struct SystemOverviewResponse {
    #[serde(flatten)]
    stats: ManagerSystemOverview,
    runtime_state_backend: RuntimeStateBackendOperatorStatus,
    task_supervision: TaskSupervisionResponse,
}

pub(super) async fn system_overview_stats(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<SystemOverviewResponse>, ManagerApiError> {
    reject_query(raw_query.as_deref())?;
    let stats = app_state.metrics().system_overview_stats().await?;
    let users = UserRepository::resource_counts(app_state.metrics().database()).await?;
    let runtime_state_backend = app_state.runtime_state_backend_operator_status().await;
    let task_supervision = project_task_supervision(app_state.task_supervision_snapshot())
        .map_err(|error| error.into_manager_error())?;
    Ok(HttpResult::new(SystemOverviewResponse {
        stats: ManagerSystemOverview::from_source(stats, users.users, users.enabled_users),
        runtime_state_backend,
        task_supervision,
    }))
}

pub(super) async fn today_request_record_stats(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<RequestStatV2>, ManagerApiError> {
    let now = Utc::now();
    let timezone = app_state.cost_analysis_timezone().timezone();
    let local_midnight = now
        .with_timezone(&timezone)
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .ok_or(ManagerApiError::DatabaseFatal(None))?;
    let from_ms = timezone
        .from_local_datetime(&local_midnight)
        .earliest()
        .ok_or(ManagerApiError::DatabaseFatal(None))?
        .timestamp_millis();
    let stats = app_state
        .metrics()
        .request_stats(from_ms, now.timestamp_millis())
        .await?;
    Ok(HttpResult::new(stats))
}
