use std::sync::Arc;

use super::MetricsError;
use crate::service::app_state::AppState;
use crate::service::metrics::provider_runtime::{ProviderRuntimeItem, ProviderRuntimeSummary};
use cyder_database::metrics::MetricUsageAggregate;
use cyder_database::metrics::query_request_window_aggregates;
use cyder_database::stat::{
    DashboardOverviewStats as DbDashboardOverviewStats,
    DashboardTodayStats as DbDashboardTodayStats, SystemOverviewStats, TodayRequestRecordStats,
    get_dashboard_overview_stats, get_dashboard_today_stats, get_system_overview_stats,
    get_today_request_record_stats, start_of_today_timestamp_ms,
};

use super::{service::MetricsService, types::MetricsScopeType};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetricsDashboardTodayStats {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub success_rate: Option<f64>,
    pub usage: MetricUsageAggregate,
    pub avg_time_to_first_response_body_ms: Option<f64>,
    pub time_to_first_response_body_sample_count: i64,
    pub avg_ttft_ms: Option<f64>,
    pub ttft_sample_count: i64,
    pub avg_total_latency_ms: Option<f64>,
    pub total_latency_sample_count: i64,
    pub active_provider_count: i64,
    pub active_model_count: i64,
    pub active_api_key_count: i64,
}

#[derive(Debug)]
pub struct MetricsDashboardResourcesReadModel {
    pub overview: DbDashboardOverviewStats,
    pub today: MetricsDashboardTodayStats,
    pub runtime: ProviderRuntimeSummary,
    pub runtime_items: Vec<ProviderRuntimeItem>,
}

impl From<DbDashboardTodayStats> for MetricsDashboardTodayStats {
    fn from(value: DbDashboardTodayStats) -> Self {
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

impl MetricsService {
    pub async fn system_overview_stats(&self) -> Result<SystemOverviewStats, MetricsError> {
        Ok(get_system_overview_stats(self.database()).await?)
    }

    pub async fn today_request_record_stats(
        &self,
        timezone: Option<&str>,
    ) -> Result<TodayRequestRecordStats, MetricsError> {
        Ok(get_today_request_record_stats(self.database(), timezone).await?)
    }

    pub async fn build_dashboard_resources(
        &self,
        app_state: &Arc<AppState>,
        timezone: Option<&str>,
        evaluated_at: i64,
    ) -> Result<MetricsDashboardResourcesReadModel, MetricsError> {
        let overview = get_dashboard_overview_stats(self.database()).await?;
        let today = self.dashboard_today_stats(timezone, evaluated_at).await?;
        let window = self.default_provider_runtime_window();
        let mut runtime_items = self
            .build_provider_runtime_items(window, true, evaluated_at)
            .await?;
        let runtime = self
            .provider_runtime_summary_from_items(
                app_state,
                window,
                &mut runtime_items,
                true,
                evaluated_at,
            )
            .await?;
        Ok(MetricsDashboardResourcesReadModel {
            overview,
            today,
            runtime,
            runtime_items,
        })
    }

    pub async fn dashboard_today_stats(
        &self,
        timezone: Option<&str>,
        evaluated_at: i64,
    ) -> Result<MetricsDashboardTodayStats, MetricsError> {
        if !self.config().enabled {
            return self
                .dashboard_today_request_record_fallback(timezone, "metrics_disabled")
                .await;
        }

        let start_time_ms = start_of_today_timestamp_ms(timezone)?;
        let end_time_ms = evaluated_at;
        let global_aggregates = query_request_window_aggregates(
            self.database(),
            start_time_ms,
            end_time_ms,
            Some(MetricsScopeType::Global.as_str()),
            Some("global"),
        )
        .await?;

        let Some(global) = global_aggregates.into_iter().next() else {
            if self.config().request_record_query_fallback_enabled {
                return self
                    .dashboard_today_request_record_fallback(timezone, "rollup_empty")
                    .await;
            }
            return Ok(MetricsDashboardTodayStats::default());
        };

        Ok(MetricsDashboardTodayStats {
            request_count: global.request_count,
            success_count: global.success_count,
            error_count: global.error_count + global.cancelled_count,
            success_rate: calculate_success_rate(global.request_count, global.success_count),
            usage: global.usage,
            avg_time_to_first_response_body_ms: average_or_none(
                global.time_to_first_response_body_sum_ms,
                global.time_to_first_response_body_count,
            ),
            time_to_first_response_body_sample_count: global.time_to_first_response_body_count,
            avg_ttft_ms: average_or_none(global.ttft_sum_ms, global.ttft_count),
            ttft_sample_count: global.ttft_count,
            avg_total_latency_ms: average_or_none(
                global.total_latency_sum_ms,
                global.total_latency_count,
            ),
            total_latency_sample_count: global.total_latency_count,
            active_provider_count: active_scope_count(
                self.database(),
                start_time_ms,
                end_time_ms,
                MetricsScopeType::Provider.as_str(),
            )
            .await?,
            active_model_count: active_scope_count(
                self.database(),
                start_time_ms,
                end_time_ms,
                MetricsScopeType::Model.as_str(),
            )
            .await?,
            active_api_key_count: active_scope_count(
                self.database(),
                start_time_ms,
                end_time_ms,
                MetricsScopeType::ApiKey.as_str(),
            )
            .await?,
        })
    }

    async fn dashboard_today_request_record_fallback(
        &self,
        timezone: Option<&str>,
        reason: &'static str,
    ) -> Result<MetricsDashboardTodayStats, MetricsError> {
        if !self.config().request_record_query_fallback_enabled {
            return Ok(MetricsDashboardTodayStats::default());
        }

        let fallback = get_dashboard_today_stats(self.database(), timezone).await?;
        if fallback.request_count > 0 {
            crate::warn_event!(
                "metrics.dashboard_today_request_record_fallback",
                reason = reason,
                request_count = fallback.request_count
            );
        }
        Ok(fallback.into())
    }
}

async fn active_scope_count(
    database: &cyder_database::runtime::DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type: &str,
) -> Result<i64, MetricsError> {
    Ok(
        query_request_window_aggregates(
            database,
            start_time_ms,
            end_time_ms,
            Some(scope_type),
            None,
        )
        .await?
        .into_iter()
        .filter(|item| item.request_count > 0)
        .count() as i64,
    )
}

fn calculate_success_rate(request_count: i64, success_count: i64) -> Option<f64> {
    if request_count > 0 {
        Some(success_count as f64 / request_count as f64)
    } else {
        None
    }
}

fn average_or_none(sum: i64, count: i64) -> Option<f64> {
    if count > 0 {
        Some(sum as f64 / count as f64)
    } else {
        None
    }
}
