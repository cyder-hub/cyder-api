use std::sync::Arc;

use axum::extract::{Query, State};
use chrono::Utc;
use serde::Deserialize;

use crate::{
    controller::error::ManagerApiError,
    service::{
        app_state::AppState,
        metrics::usage::{
            UsageStatsGroupBy, UsageStatsInterval, UsageStatsMetric, UsageStatsPeriod,
            UsageStatsReadParams,
        },
    },
    utils::HttpResult,
};

#[derive(Deserialize, Debug)]
pub(super) struct UsageStatsParams {
    #[serde(default = "default_start_time")]
    start_time: i64,
    #[serde(default = "default_end_time")]
    end_time: i64,
    #[serde(default = "default_interval")]
    interval: UsageStatsInterval,
    provider_id: Option<i64>,
    model_id: Option<i64>,
    api_key_id: Option<i64>,
    provider_credential_id: Option<i64>,
    #[serde(default = "default_group_by")]
    group_by: UsageStatsGroupBy,
    #[serde(default = "default_metric")]
    metric: UsageStatsMetric,
    #[serde(default = "default_top_n")]
    top_n: usize,
    #[serde(default = "default_include_others")]
    include_others: bool,
}

const fn default_start_time() -> i64 {
    0
}

fn default_end_time() -> i64 {
    Utc::now().timestamp_millis()
}

const fn default_interval() -> UsageStatsInterval {
    UsageStatsInterval::Day
}

const fn default_group_by() -> UsageStatsGroupBy {
    UsageStatsGroupBy::Model
}

const fn default_metric() -> UsageStatsMetric {
    UsageStatsMetric::KnownTokenLowerBound
}

const fn default_top_n() -> usize {
    6
}

const fn default_include_others() -> bool {
    true
}

pub(super) async fn system_usage_stats(
    State(app_state): State<Arc<AppState>>,
    Query(params): Query<UsageStatsParams>,
) -> Result<HttpResult<Vec<UsageStatsPeriod>>, ManagerApiError> {
    let result = app_state
        .metrics()
        .usage_stats(UsageStatsReadParams {
            start_time: params.start_time,
            end_time: params.end_time,
            interval: params.interval,
            provider_id: params.provider_id,
            model_id: params.model_id,
            api_key_id: params.api_key_id,
            provider_credential_id: params.provider_credential_id,
            group_by: params.group_by,
            metric: params.metric,
            top_n: params.top_n,
            include_others: params.include_others,
        })
        .await?;
    Ok(HttpResult::new(result))
}
