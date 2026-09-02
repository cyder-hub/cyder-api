use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use tower::ServiceExt;

use super::dashboard::{
    DashboardFxRateSignal, DashboardOverviewStats, DashboardRuntimeSummary,
    runtime_summary_from_items,
};
use crate::service::admin::fx_rate::{FxRateStatus, FxSourceHealth, FxSourceStateView};
use crate::service::metrics::provider_runtime::{
    ProviderRuntimeItem, ProviderRuntimeLevel, ProviderRuntimeStatusCodeStat,
    ProviderRuntimeWindow, first_runtime_backend_read_error,
};
use crate::service::metrics::runtime_overview::{
    operational_signals_from_runtime_items, top_providers_from_runtime_items,
};
use crate::service::metrics::usage::{
    UsageStatItem, UsageStatsGroupBy as UsageGroupBy, UsageStatsMetric as UsageMetric,
    top_group_keys,
};
use crate::{
    config::MetricsConfig,
    service::app_state::{AppState, create_test_app_state},
};
use cyder_database::TestDatabase;
use cyder_database::metrics::MetricUsageAggregate;
use cyder_database::stat::DashboardOverviewStats as DbDashboardOverviewStats;
use cyder_domain::enums::FxRateProvider;
use cyder_domain::enums::UpstreamProfileType;
use serde_json::to_value;

fn sample_runtime_item(
    provider_id: i64,
    runtime_level: ProviderRuntimeLevel,
    request_count: i64,
    error_count: i64,
) -> ProviderRuntimeItem {
    ProviderRuntimeItem {
        provider_id,
        provider_key: format!("p{}", provider_id),
        provider_name: format!("Provider {}", provider_id),
        provider_is_enabled: true,
        source_id: provider_id * 10 + 1,
        source_profile_type: UpstreamProfileType::Openai,
        source_base_url: "https://api.example.com/v1".to_string(),
        source_use_proxy: false,
        source_is_enabled: true,
        source_is_default: true,
        enabled_model_count: 1,
        enabled_provider_key_count: 1,
        runtime_level,
        runtime_state_backend_degraded: false,
        runtime_state_backend_error: None,
        request_count,
        success_count: request_count.saturating_sub(error_count),
        error_count,
        usage: MetricUsageAggregate::default(),
        success_rate: if request_count > 0 {
            Some((request_count - error_count) as f64 / request_count as f64)
        } else {
            None
        },
        avg_time_to_first_response_body_ms: Some(100.0),
        time_to_first_response_body_sample_count: 1,
        avg_ttft_ms: Some(80.0),
        ttft_sample_count: 1,
        avg_total_latency_ms: Some(300.0),
        total_latency_sample_count: 1,
        last_request_at: None,
        last_success_at: None,
        last_error_at: None,
        last_error_summary: None,
        status_code_breakdown: Vec::<ProviderRuntimeStatusCodeStat>::new(),
    }
}

fn sample_usage_item(
    group_key: &str,
    request_count: i64,
    success_count: i64,
    avg_total_latency_ms: Option<f64>,
    total_latency_sample_count: i64,
) -> UsageStatItem {
    UsageStatItem {
        group_key: group_key.to_string(),
        request_count,
        success_count,
        success_rate: if request_count > 0 {
            Some(success_count as f64 / request_count as f64)
        } else {
            None
        },
        avg_total_latency_ms,
        total_latency_sample_count,
        ..Default::default()
    }
}

#[test]
fn dashboard_runtime_summary_counts_each_level() {
    let items = vec![
        sample_runtime_item(1, ProviderRuntimeLevel::Healthy, 10, 0),
        sample_runtime_item(2, ProviderRuntimeLevel::Degraded, 10, 3),
        sample_runtime_item(3, ProviderRuntimeLevel::Degraded, 1, 1),
        sample_runtime_item(4, ProviderRuntimeLevel::Healthy, 1, 0),
        sample_runtime_item(5, ProviderRuntimeLevel::NoTraffic, 0, 0),
    ];

    let summary: DashboardRuntimeSummary = runtime_summary_from_items(&items);

    assert_eq!(summary.window, ProviderRuntimeWindow::OneHour);
    assert_eq!(summary.healthy_count, 2);
    assert_eq!(summary.degraded_count, 2);
    assert_eq!(summary.no_traffic_count, 1);
}

#[test]
fn dashboard_top_providers_are_sorted_by_request_count() {
    let items = vec![
        sample_runtime_item(1, ProviderRuntimeLevel::Healthy, 10, 0),
        sample_runtime_item(2, ProviderRuntimeLevel::Healthy, 30, 1),
        sample_runtime_item(3, ProviderRuntimeLevel::Healthy, 20, 2),
    ];

    let top = top_providers_from_runtime_items(&items).expect("top providers");

    let ids = top.iter().map(|item| item.provider_id).collect::<Vec<_>>();
    assert_eq!(ids, vec![2, 3, 1]);
}

#[test]
fn dashboard_operational_signals_include_degraded_providers() {
    let degraded = sample_runtime_item(1, ProviderRuntimeLevel::Degraded, 20, 5);
    let recovering = sample_runtime_item(2, ProviderRuntimeLevel::Degraded, 8, 2);
    let steady = sample_runtime_item(3, ProviderRuntimeLevel::Healthy, 30, 1);

    let signals =
        operational_signals_from_runtime_items(&[degraded, recovering, steady]).expect("signals");

    assert_eq!(
        signals
            .degraded_providers
            .iter()
            .map(|item| item.provider_id)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[test]
fn dashboard_runtime_backend_read_error_uses_item_error() {
    let mut healthy = sample_runtime_item(1, ProviderRuntimeLevel::Healthy, 10, 0);
    let mut degraded = sample_runtime_item(2, ProviderRuntimeLevel::Degraded, 0, 0);
    degraded.runtime_state_backend_degraded = true;
    degraded.runtime_state_backend_error = Some("redis snapshot failed".to_string());

    assert_eq!(
        first_runtime_backend_read_error(&[healthy.clone(), degraded]).as_deref(),
        Some("redis snapshot failed")
    );

    healthy.runtime_state_backend_error = None;
    assert!(first_runtime_backend_read_error(&[healthy]).is_none());
}

#[test]
fn top_group_keys_ranks_success_rate_by_actual_ratio() {
    let keys = top_group_keys(
        &[
            sample_usage_item("high-volume-mid-success", 100, 80, None, 0),
            sample_usage_item("low-volume-high-success", 10, 10, None, 0),
        ],
        UsageMetric::SuccessRate,
        1,
    );

    assert_eq!(keys, vec!["low-volume-high-success".to_string()]);
}

#[test]
fn top_group_keys_ranks_avg_latency_by_weighted_latency() {
    let keys = top_group_keys(
        &[
            sample_usage_item("slow", 20, 20, Some(800.0), 20),
            sample_usage_item("fast", 200, 200, Some(120.0), 200),
        ],
        UsageMetric::AvgLatency,
        1,
    );

    assert_eq!(keys, vec!["slow".to_string()]);
}

#[test]
fn top_group_keys_ranks_response_body_and_ttft_by_sample_weight() {
    let mut slow_body = sample_usage_item("slow-body", 10, 10, None, 0);
    slow_body.avg_time_to_first_response_body_ms = Some(800.0);
    slow_body.time_to_first_response_body_sample_count = 10;

    let mut fast_body = sample_usage_item("fast-body", 100, 100, None, 0);
    fast_body.avg_time_to_first_response_body_ms = Some(120.0);
    fast_body.time_to_first_response_body_sample_count = 100;

    let mut slow_ttft = sample_usage_item("slow-ttft", 10, 10, None, 0);
    slow_ttft.avg_ttft_ms = Some(700.0);
    slow_ttft.ttft_sample_count = 10;

    let mut fast_ttft = sample_usage_item("fast-ttft", 100, 100, None, 0);
    fast_ttft.avg_ttft_ms = Some(90.0);
    fast_ttft.ttft_sample_count = 100;

    assert_eq!(
        top_group_keys(
            &[slow_body, fast_body],
            UsageMetric::AvgTimeToFirstResponseBody,
            1,
        ),
        vec!["slow-body".to_string()]
    );
    assert_eq!(
        top_group_keys(&[slow_ttft, fast_ttft], UsageMetric::AvgTtft, 1),
        vec!["slow-ttft".to_string()]
    );
}

#[test]
fn usage_group_by_serializes_api_key() {
    let value = to_value(UsageGroupBy::ApiKey).expect("enum should serialize");
    assert_eq!(value.as_str(), Some("api_key"));
}

#[test]
fn usage_latency_metrics_serialize_for_query_contract() {
    assert_eq!(
        to_value(UsageMetric::AvgTimeToFirstResponseBody)
            .expect("body metric should serialize")
            .as_str(),
        Some("avg_time_to_first_response_body")
    );
    assert_eq!(
        to_value(UsageMetric::AvgTtft)
            .expect("ttft metric should serialize")
            .as_str(),
        Some("avg_ttft")
    );
}

#[test]
fn usage_stat_item_serializes_api_key_fields() {
    let value = to_value(UsageStatItem {
        api_key_id: Some(7),
        api_key_name: Some("gateway-key".to_string()),
        ..Default::default()
    })
    .expect("usage stat item should serialize");

    assert_eq!(value.get("api_key_id").and_then(|v| v.as_i64()), Some(7));
    assert_eq!(
        value.get("api_key_name").and_then(|v| v.as_str()),
        Some("gateway-key")
    );
    let legacy_api_key_id_field = ["system", "api", "key", "id"].join("_");
    let legacy_api_key_name_field = ["system", "api", "key", "name"].join("_");
    assert!(value.get(&legacy_api_key_id_field).is_none());
    assert!(value.get(&legacy_api_key_name_field).is_none());
}

#[test]
fn dashboard_overview_stats_serializes_api_key_counts() {
    let value = to_value(DashboardOverviewStats::from(DbDashboardOverviewStats {
        provider_count: 1,
        enabled_provider_count: 1,
        model_count: 2,
        enabled_model_count: 2,
        provider_key_count: 3,
        enabled_provider_key_count: 2,
        api_key_count: 4,
        enabled_api_key_count: 3,
    }))
    .expect("dashboard overview stats should serialize");

    assert_eq!(value.get("api_key_count").and_then(|v| v.as_i64()), Some(4));
    assert_eq!(
        value.get("enabled_api_key_count").and_then(|v| v.as_i64()),
        Some(3)
    );
    let legacy_api_key_count_field = ["system", "api", "key", "count"].join("_");
    let legacy_enabled_api_key_count_field = ["enabled", "system", "api", "key", "count"].join("_");
    assert!(value.get(&legacy_api_key_count_field).is_none());
    assert!(value.get(&legacy_enabled_api_key_count_field).is_none());
}

#[test]
fn dashboard_fx_signal_is_actionable_and_excludes_provider_error_details() {
    let signal = DashboardFxRateSignal::from(FxRateStatus {
        health: FxSourceHealth::FetchFailed,
        stale_after_ms: 604_800_000,
        stale_age_ms: Some(42),
        latest_fact_id: Some(7),
        latest_observation_id: Some(8),
        source_state: FxSourceStateView {
            automatic_enabled: true,
            active_provider: FxRateProvider::Ecb,
            pending_provider: None,
            manual_override: false,
            revision: 3,
            last_attempt_at: Some(10),
            last_success_at: Some(9),
            last_error_code: Some("FETCH_TIMEOUT".to_string()),
            updated_at: 10,
        },
    });
    assert!(signal.attention_required);
    assert_eq!(signal.action_target, "/fx-rate");
    let value = to_value(signal).unwrap();
    assert_eq!(value["health"], "FETCH_FAILED");
    assert_eq!(value["last_success_at"], 9);
    assert_eq!(value["stale_age_ms"], 42);
    let serialized = value.to_string();
    assert!(!serialized.contains("FETCH_TIMEOUT"));
    assert!(!serialized.contains("last_error"));

    let healthy = DashboardFxRateSignal::from(FxRateStatus {
        health: FxSourceHealth::Healthy,
        stale_after_ms: 604_800_000,
        stale_age_ms: Some(1),
        latest_fact_id: Some(7),
        latest_observation_id: Some(8),
        source_state: FxSourceStateView {
            automatic_enabled: true,
            active_provider: FxRateProvider::Ecb,
            pending_provider: None,
            manual_override: false,
            revision: 3,
            last_attempt_at: Some(10),
            last_success_at: Some(9),
            last_error_code: None,
            updated_at: 10,
        },
    });
    assert!(!healthy.attention_required);
}

async fn send_dashboard(app_state: &Arc<AppState>) -> axum::response::Response {
    super::routes()
        .with_state(Arc::clone(app_state))
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/system/dashboard")
                .body(Body::empty())
                .expect("dashboard request should build"),
        )
        .await
        .expect("dashboard router should respond")
}

async fn dashboard_json(response: axum::response::Response) -> serde_json::Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("dashboard response body should read");
    serde_json::from_slice(&body).expect("dashboard response should be JSON")
}

#[tokio::test]
async fn dashboard_embeds_fixed_one_hour_transform_summary_with_shared_end_time() {
    let database = TestDatabase::new_sqlite_default("dashboard-transform-contract.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let app_state = Arc::new(
        (*app_state)
            .clone()
            .with_metrics_config_for_test(MetricsConfig {
                provider_runtime_default_window_seconds: 900,
                ..MetricsConfig::default()
            }),
    );

    let response = send_dashboard(&app_state).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = dashboard_json(response).await;
    let data = &body["data"];
    assert_eq!(data["runtime"]["window"], "15m");
    assert_eq!(data["transform_diagnostics"]["window"], "1h");
    assert_eq!(
        data["runtime"]["generated_at"],
        data["transform_diagnostics"]["window_end"]
    );
    assert_eq!(
        data["transform_diagnostics"]["window_end"]
            .as_i64()
            .unwrap()
            - data["transform_diagnostics"]["window_start"]
                .as_i64()
                .unwrap(),
        3_600_000
    );
    assert_eq!(data["transform_diagnostics"]["scope_request_count"], 0);
    assert_eq!(
        data["transform_diagnostics"]["outcomes"]
            .as_array()
            .map(Vec::len),
        Some(9)
    );
}

#[tokio::test]
async fn dashboard_database_failure_is_safe_and_not_partial() {
    let database = TestDatabase::new_sqlite_default("dashboard-transform-db-failure.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    database.runtime().close_and_drain().await;

    let response = send_dashboard(&app_state).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = dashboard_json(response).await;
    assert_eq!(body["code"], 1100);
    assert_eq!(body["msg"], "database operation failed");
    assert!(body.get("data").is_none());
    assert!(!body.to_string().contains("transform_diagnostics"));
}
