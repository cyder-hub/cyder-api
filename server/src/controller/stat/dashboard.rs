use std::sync::Arc;

use axum::extract::{RawQuery, State};
use chrono::{TimeZone, Utc};
use cyder_database::query_v2::{ProviderRuntimeV2, RequestStatV2, SystemOverviewV2};
use serde::Serialize;

use crate::{
    controller::error::ManagerApiError,
    service::{
        admin::transform_diagnostics::TransformDiagnosticsSummary, app_state::AppState,
        runtime::RuntimeStateBackendOperatorStatus,
    },
    utils::HttpResult,
};

use super::{
    reject_query,
    task_supervision::{TaskSupervisionResponse, project_task_supervision},
};

#[derive(Serialize, Debug)]
pub(super) struct DashboardResponse {
    overview: SystemOverviewV2,
    today: RequestStatV2,
    provider_runtime: Vec<ProviderRuntimeV2>,
    runtime_state_backend: RuntimeStateBackendOperatorStatus,
    transform_diagnostics: TransformDiagnosticsSummary,
    task_supervision: TaskSupervisionResponse,
    generated_at: i64,
}

pub(super) async fn system_dashboard(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<DashboardResponse>, ManagerApiError> {
    reject_query(raw_query.as_deref())?;
    let now = Utc::now();
    let generated_at = now.timestamp_millis();
    let timezone = app_state.cost_analysis_timezone().timezone();
    let local_midnight = now
        .with_timezone(&timezone)
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .ok_or(ManagerApiError::DatabaseFatal(None))?;
    let today_start = timezone
        .from_local_datetime(&local_midnight)
        .earliest()
        .ok_or(ManagerApiError::DatabaseFatal(None))?
        .timestamp_millis();

    let overview = app_state.metrics().system_overview_stats().await?;
    let today = app_state
        .metrics()
        .request_stats(today_start, generated_at)
        .await?;
    let provider_runtime = app_state
        .metrics()
        .provider_runtime(today_start, generated_at)
        .await?;
    let runtime_state_backend = app_state.runtime_state_backend_operator_status().await;
    let transform_diagnostics = app_state
        .admin()
        .transform_diagnostics
        .dashboard_summary(generated_at)
        .await?;
    let task_supervision = project_task_supervision(app_state.task_supervision_snapshot())
        .map_err(|error| error.into_manager_error())?;

    Ok(HttpResult::new(DashboardResponse {
        overview,
        today,
        provider_runtime,
        runtime_state_backend,
        transform_diagnostics,
        task_supervision,
        generated_at,
    }))
}
