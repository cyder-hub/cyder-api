use std::sync::Arc;

use axum::extract::{Query, State};
use chrono::Utc;
use cyder_database::statistics::facts::FactUsageMetric;
use serde::Deserialize;

use crate::{controller::error::ManagerApiError, service::app_state::AppState, utils::HttpResult};

#[derive(Deserialize, Debug)]
pub(super) struct UsageStatsParams {
    #[serde(default)]
    start_time: i64,
    #[serde(default = "default_end_time")]
    end_time: i64,
}

fn default_end_time() -> i64 {
    Utc::now().timestamp_millis()
}

pub(super) async fn system_usage_stats(
    State(app_state): State<Arc<AppState>>,
    Query(params): Query<UsageStatsParams>,
) -> Result<HttpResult<Vec<FactUsageMetric>>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .metrics()
            .usage_metrics(params.start_time, params.end_time)
            .await?,
    ))
}
