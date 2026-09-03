use std::sync::Arc;

#[cfg(test)]
use std::collections::HashSet;

use axum::extract::{RawQuery, State};
use chrono::Utc;
use serde::Serialize;

use crate::service::{
    admin::fx_rate::{FxRateStatus, FxSourceHealth},
    admin::transform_diagnostics::TransformDiagnosticsSummary,
    app_state::AppState,
    credit_replenishment::CreditReplenishmentWorkerHealth,
    metrics::{
        dashboard::MetricsDashboardTodayStats,
        provider_runtime::{
            ProviderRuntimeItem, ProviderRuntimeLevel, ProviderRuntimeSummary,
            ProviderRuntimeWindow,
        },
        runtime_overview::{
            DashboardOperationalSignalsReadModel, DashboardProviderSignalReadItem,
            DashboardTopProviderReadItem, operational_signals_from_runtime_items,
            top_providers_from_runtime_items,
        },
    },
    runtime::{RuntimeStateBackendOperatorStatus, credit::CreditRuntimeReconciliationHealth},
};
use crate::{controller::error::ManagerApiError, utils::HttpResult};
use cyder_database::{
    metrics::MetricUsageAggregate,
    stat::{DashboardOverviewStats as DbDashboardOverviewStats, DashboardTopModelItem},
};
use cyder_domain::enums::FxRateProvider;

use super::{
    configured_timezone, reject_query,
    task_supervision::{TaskSupervisionResponse, project_task_supervision},
};

#[derive(Serialize, Debug, Default)]
pub(super) struct DashboardOverviewStats {
    provider_count: i64,
    enabled_provider_count: i64,
    model_count: i64,
    enabled_model_count: i64,
    provider_key_count: i64,
    enabled_provider_key_count: i64,
    api_key_count: i64,
    enabled_api_key_count: i64,
}

impl From<DbDashboardOverviewStats> for DashboardOverviewStats {
    fn from(value: DbDashboardOverviewStats) -> Self {
        Self {
            provider_count: value.provider_count,
            enabled_provider_count: value.enabled_provider_count,
            model_count: value.model_count,
            enabled_model_count: value.enabled_model_count,
            provider_key_count: value.provider_key_count,
            enabled_provider_key_count: value.enabled_provider_key_count,
            api_key_count: value.api_key_count,
            enabled_api_key_count: value.enabled_api_key_count,
        }
    }
}

#[derive(Serialize, Debug, Default)]
pub(super) struct DashboardTodayStats {
    request_count: i64,
    success_count: i64,
    error_count: i64,
    success_rate: Option<f64>,
    usage: MetricUsageAggregate,
    avg_time_to_first_response_body_ms: Option<f64>,
    time_to_first_response_body_sample_count: i64,
    avg_ttft_ms: Option<f64>,
    ttft_sample_count: i64,
    avg_total_latency_ms: Option<f64>,
    total_latency_sample_count: i64,
    active_provider_count: i64,
    active_model_count: i64,
    active_api_key_count: i64,
}

impl From<MetricsDashboardTodayStats> for DashboardTodayStats {
    fn from(value: MetricsDashboardTodayStats) -> Self {
        Self {
            request_count: value.request_count,
            success_count: value.success_count,
            error_count: value.error_count,
            success_rate: value.success_rate,
            usage: value.usage,
            avg_time_to_first_response_body_ms: value.avg_time_to_first_response_body_ms,
            time_to_first_response_body_sample_count: value
                .time_to_first_response_body_sample_count,
            avg_ttft_ms: value.avg_ttft_ms,
            ttft_sample_count: value.ttft_sample_count,
            avg_total_latency_ms: value.avg_total_latency_ms,
            total_latency_sample_count: value.total_latency_sample_count,
            active_provider_count: value.active_provider_count,
            active_model_count: value.active_model_count,
            active_api_key_count: value.active_api_key_count,
        }
    }
}

#[derive(Serialize, Debug)]
pub(super) struct DashboardResponse {
    overview: DashboardOverviewStats,
    today: DashboardTodayStats,
    runtime: DashboardRuntimeSummary,
    runtime_state_backend: RuntimeStateBackendOperatorStatus,
    fx_rate: DashboardFxRateSignal,
    credit_replenishment: CreditReplenishmentWorkerHealth,
    credit_runtime: CreditRuntimeReconciliationHealth,
    operational_signals: DashboardOperationalSignals,
    top_providers: Vec<DashboardTopProviderItem>,
    top_models: Vec<DashboardTopModelItem>,
    transform_diagnostics: TransformDiagnosticsSummary,
    task_supervision: TaskSupervisionResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(super) struct DashboardFxRateSignal {
    health: FxSourceHealth,
    pub(super) attention_required: bool,
    automatic_enabled: bool,
    manual_override: bool,
    active_provider: FxRateProvider,
    last_success_at: Option<i64>,
    stale_age_ms: Option<i64>,
    latest_fact_id: Option<i64>,
    pub(super) action_target: &'static str,
}

impl From<FxRateStatus> for DashboardFxRateSignal {
    fn from(status: FxRateStatus) -> Self {
        let health = status.health;
        Self {
            health,
            attention_required: matches!(
                health,
                FxSourceHealth::Missing
                    | FxSourceHealth::Stale
                    | FxSourceHealth::FetchFailed
                    | FxSourceHealth::ManualOverride
            ),
            automatic_enabled: status.source_state.automatic_enabled,
            manual_override: status.source_state.manual_override,
            active_provider: status.source_state.active_provider,
            last_success_at: status.source_state.last_success_at,
            stale_age_ms: status.stale_age_ms,
            latest_fact_id: status.latest_fact_id,
            action_target: "/fx-rate",
        }
    }
}

#[derive(Serialize, Debug)]
pub(super) struct DashboardOperationsSection {
    operational_signals: DashboardOperationalSignals,
    top_providers: Vec<DashboardTopProviderItem>,
    top_models: Vec<DashboardTopModelItem>,
}

#[derive(Serialize, Debug)]
pub(super) struct DashboardRuntimeSummary {
    pub(super) window: ProviderRuntimeWindow,
    pub(super) generated_at: i64,
    total_provider_count: i64,
    enabled_provider_count: i64,
    total_source_count: i64,
    enabled_source_count: i64,
    pub(super) healthy_count: i64,
    pub(super) degraded_count: i64,
    pub(super) no_traffic_count: i64,
}

impl From<ProviderRuntimeSummary> for DashboardRuntimeSummary {
    fn from(value: ProviderRuntimeSummary) -> Self {
        Self {
            window: value.window,
            generated_at: value.generated_at,
            total_provider_count: value.total_provider_count,
            enabled_provider_count: value.enabled_provider_count,
            total_source_count: value.total_source_count,
            enabled_source_count: value.enabled_source_count,
            healthy_count: value.healthy_count,
            degraded_count: value.degraded_count,
            no_traffic_count: value.no_traffic_count,
        }
    }
}

#[derive(Serialize, Debug, Default)]
pub(super) struct DashboardOperationalSignals {
    degraded_providers: Vec<DashboardProviderSignalItem>,
    top_error_providers: Vec<DashboardProviderSignalItem>,
}

#[derive(Serialize, Debug)]
pub(super) struct DashboardProviderSignalItem {
    provider_id: i64,
    provider_key: String,
    provider_name: String,
    runtime_level: ProviderRuntimeLevel,
    request_count: i64,
    error_count: i64,
    success_rate: Option<f64>,
    avg_total_latency_ms: Option<f64>,
    last_error_at: Option<i64>,
    last_error_summary: Option<String>,
}

#[derive(Serialize, Debug)]
pub(super) struct DashboardTopProviderItem {
    provider_id: i64,
    provider_key: String,
    provider_name: String,
    request_count: i64,
    success_count: i64,
    error_count: i64,
    usage: MetricUsageAggregate,
    success_rate: Option<f64>,
    avg_time_to_first_response_body_ms: Option<f64>,
    time_to_first_response_body_sample_count: i64,
    avg_ttft_ms: Option<f64>,
    ttft_sample_count: i64,
    avg_total_latency_ms: Option<f64>,
    total_latency_sample_count: i64,
}

impl From<DashboardProviderSignalReadItem> for DashboardProviderSignalItem {
    fn from(value: DashboardProviderSignalReadItem) -> Self {
        Self {
            provider_id: value.provider_id,
            provider_key: value.provider_key,
            provider_name: value.provider_name,
            runtime_level: value.runtime_level,
            request_count: value.request_count,
            error_count: value.error_count,
            success_rate: value.success_rate,
            avg_total_latency_ms: value.avg_total_latency_ms,
            last_error_at: value.last_error_at,
            last_error_summary: value.last_error_summary,
        }
    }
}

impl From<DashboardTopProviderReadItem> for DashboardTopProviderItem {
    fn from(value: DashboardTopProviderReadItem) -> Self {
        Self {
            provider_id: value.provider_id,
            provider_key: value.provider_key,
            provider_name: value.provider_name,
            request_count: value.request_count,
            success_count: value.success_count,
            error_count: value.error_count,
            usage: value.usage,
            success_rate: value.success_rate,
            avg_time_to_first_response_body_ms: value.avg_time_to_first_response_body_ms,
            time_to_first_response_body_sample_count: value
                .time_to_first_response_body_sample_count,
            avg_ttft_ms: value.avg_ttft_ms,
            ttft_sample_count: value.ttft_sample_count,
            avg_total_latency_ms: value.avg_total_latency_ms,
            total_latency_sample_count: value.total_latency_sample_count,
        }
    }
}

impl From<DashboardOperationalSignalsReadModel> for DashboardOperationalSignals {
    fn from(value: DashboardOperationalSignalsReadModel) -> Self {
        Self {
            degraded_providers: value
                .degraded_providers
                .into_iter()
                .map(Into::into)
                .collect(),
            top_error_providers: value
                .top_error_providers
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[cfg(test)]
pub(super) fn runtime_summary_from_items(items: &[ProviderRuntimeItem]) -> DashboardRuntimeSummary {
    let provider_ids = items
        .iter()
        .map(|item| item.provider_id)
        .collect::<HashSet<_>>();
    let mut summary = DashboardRuntimeSummary {
        window: ProviderRuntimeWindow::OneHour,
        generated_at: 0,
        total_provider_count: provider_ids.len() as i64,
        enabled_provider_count: items
            .iter()
            .filter(|item| item.provider_is_enabled)
            .map(|item| item.provider_id)
            .collect::<HashSet<_>>()
            .len() as i64,
        total_source_count: items.len() as i64,
        enabled_source_count: items.iter().filter(|item| item.source_is_enabled).count() as i64,
        healthy_count: 0,
        degraded_count: 0,
        no_traffic_count: 0,
    };

    for item in items {
        match item.runtime_level {
            ProviderRuntimeLevel::Healthy => summary.healthy_count += 1,
            ProviderRuntimeLevel::Degraded => summary.degraded_count += 1,
            ProviderRuntimeLevel::NoTraffic => summary.no_traffic_count += 1,
        }
    }

    summary
}

async fn build_dashboard_operations_section(
    app_state: &Arc<AppState>,
    runtime_items: &[ProviderRuntimeItem],
    timezone: Option<&str>,
) -> Result<DashboardOperationsSection, ManagerApiError> {
    Ok(DashboardOperationsSection {
        operational_signals: DashboardOperationalSignals::from(
            operational_signals_from_runtime_items(runtime_items)?,
        ),
        top_providers: top_providers_from_runtime_items(runtime_items)?
            .into_iter()
            .map(Into::into)
            .collect(),
        top_models: app_state
            .metrics()
            .dashboard_top_models(5, timezone)
            .await?,
    })
}

pub(super) async fn system_dashboard(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<DashboardResponse>, ManagerApiError> {
    reject_query(raw_query.as_deref())?;
    let evaluated_at = Utc::now().timestamp_millis();
    let timezone = configured_timezone(&app_state);
    let timezone = timezone.as_deref();
    let resources = app_state
        .metrics()
        .build_dashboard_resources(&app_state, timezone, evaluated_at)
        .await?;
    let transform_diagnostics = app_state
        .admin()
        .transform_diagnostics
        .dashboard_summary(evaluated_at)
        .await?;
    let operations_section =
        build_dashboard_operations_section(&app_state, &resources.runtime_items, timezone).await?;
    let runtime_state_backend = resources.runtime.runtime_state_backend.clone();
    let fx_rate = app_state
        .admin()
        .fx_rate
        .status()
        .await
        .map(DashboardFxRateSignal::from)
        .map_err(|_| ManagerApiError::DatabaseFatal(None))?;
    let task_supervision = project_task_supervision(app_state.task_supervision_snapshot())
        .map_err(|error| error.into_manager_error())?;

    Ok(HttpResult::new(DashboardResponse {
        overview: DashboardOverviewStats::from(resources.overview),
        today: DashboardTodayStats::from(resources.today),
        runtime: DashboardRuntimeSummary::from(resources.runtime),
        runtime_state_backend,
        fx_rate,
        credit_replenishment: app_state.credit_replenishment().health(),
        credit_runtime: app_state.credit_runtime().reconciliation_health(),
        operational_signals: operations_section.operational_signals,
        top_providers: operations_section.top_providers,
        top_models: operations_section.top_models,
        transform_diagnostics,
        task_supervision,
    }))
}
