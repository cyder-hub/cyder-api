use std::sync::Arc;

use axum::{
    Json,
    extract::{
        OriginalUri, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use cyder_domain::statistics::StatisticsTimezone;

use crate::{
    controller::web_auth::{
        body, invalid_request, no_store, self_account_error, self_query_error, self_subject,
    },
    service::{
        app_state::AppState,
        metrics::query_cache::StatisticsQueryCacheError,
        self_account::{
            SelfAccountError,
            statistics::{
                SelfStatisticsContextInput, SelfStatisticsContextPlan, SelfStatisticsPlan,
                SelfStatisticsUsageInput,
            },
        },
    },
    utils::HttpResult,
};

fn parameters(state: &AppState) -> Result<(StatisticsTimezone, i64), Response> {
    let timezone = StatisticsTimezone::from_server_config(state.timezone())
        .map_err(|_| self_account_error(SelfAccountError::Unavailable))?;
    // A fixed one-second as_of makes coalesced reads share the exact range.
    // The response returns this boundary; it never claims a later cutoff.
    let as_of_ms = chrono::Utc::now().timestamp_millis().max(0) / 1000 * 1000;
    Ok((timezone, as_of_ms))
}

fn query_error(error: StatisticsQueryCacheError) -> Response {
    let (code, message) = match error {
        StatisticsQueryCacheError::Busy => (1426, "statistics are busy; try again shortly"),
        StatisticsQueryCacheError::Timeout => {
            (1427, "statistics query timed out; try again shortly")
        }
        StatisticsQueryCacheError::Backend(_) => {
            return self_account_error(SelfAccountError::Unavailable);
        }
    };
    self_query_error(StatusCode::SERVICE_UNAVAILABLE, code, message)
}

pub(super) async fn usage(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<SelfStatisticsUsageInput>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(error) => return error,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match body(request) {
        Ok(request) => request,
        Err(error) => return error,
    };
    let (timezone, as_of_ms) = match parameters(&state) {
        Ok(values) => values,
        Err(error) => return error,
    };
    let (plan, key) = match SelfStatisticsPlan::resolve(&subject, request, timezone, as_of_ms) {
        Ok(values) => values,
        Err(error) => return self_account_error(error),
    };
    let service = state.self_account();
    match state
        .metrics()
        .cached_statistics(key, || async move {
            let response = service
                .usage_statistics(plan)
                .await
                .map_err(|error| error.to_string())?;
            serde_json::to_value(response).map_err(|error| error.to_string())
        })
        .await
    {
        Ok(value) => no_store(HttpResult::new((*value).clone()).into_response()),
        Err(error) => query_error(error),
    }
}

pub(super) async fn context(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<SelfStatisticsContextInput>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(error) => return error,
    };
    let request = match query {
        Ok(Query(value)) => value,
        Err(_) => return invalid_request(),
    };
    let (timezone, as_of_ms) = match parameters(&state) {
        Ok(values) => values,
        Err(error) => return error,
    };
    let (plan, key) =
        match SelfStatisticsContextPlan::resolve(&subject, request, timezone, as_of_ms) {
            Ok(values) => values,
            Err(error) => return self_account_error(error),
        };
    let service = state.self_account();
    match state
        .metrics()
        .cached_statistics(key, || async move {
            let response = service
                .statistics_context(plan)
                .await
                .map_err(|error| error.to_string())?;
            serde_json::to_value(response).map_err(|error| error.to_string())
        })
        .await
    {
        Ok(value) => no_store(HttpResult::new((*value).clone()).into_response()),
        Err(error) => query_error(error),
    }
}

#[cfg(test)]
#[path = "statistics/budget_tests.rs"]
mod budget_tests;
#[cfg(test)]
#[path = "statistics/reads_tests.rs"]
mod reads_tests;
