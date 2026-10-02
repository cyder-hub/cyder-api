use std::{collections::BTreeMap, sync::Arc};

use axum::{
    extract::{Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use chrono::Utc;
use cyder_domain::statistics::StatisticsTimezone;

use crate::{
    controller::web_auth::{invalid_request, no_store, self_account_error, self_subject},
    service::{app_state::AppState, self_account::SelfAccountError},
    utils::HttpResult,
};

pub(super) async fn overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<BTreeMap<String, String>>, QueryRejection>,
) -> Response {
    if !matches!(query, Ok(Query(ref value)) if value.is_empty()) {
        return invalid_request();
    }
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    match state
        .self_account()
        .overview(&subject, state.manager_auth_browser_origin())
        .await
    {
        Ok(value) => no_store(HttpResult::new(value).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(super) async fn statistics(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<BTreeMap<String, String>>, QueryRejection>,
) -> Response {
    if !matches!(query, Ok(Query(ref value)) if value.is_empty()) {
        return invalid_request();
    }
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    let timezone = match StatisticsTimezone::from_server_config(state.timezone()) {
        Ok(timezone) => timezone,
        Err(_) => return self_account_error(SelfAccountError::Unavailable),
    };
    let snapshot_ms = Utc::now().timestamp_millis().max(1);
    let key = format!(
        "self-home:{}:{}:{}:{}",
        subject.user_id(),
        subject.credential_epoch(),
        timezone.name(),
        snapshot_ms / 1_000
    );
    let service = state.self_account().clone();
    let result = state
        .metrics()
        .cached_statistics(key, || async move {
            let view = service
                .home_statistics(&subject, timezone, snapshot_ms)
                .await
                .map_err(|error| error.to_string())?;
            serde_json::to_value(view).map_err(|error| error.to_string())
        })
        .await;
    match result {
        Ok(value) => no_store(HttpResult::new((*value).clone()).into_response()),
        Err(_) => self_account_error(SelfAccountError::Unavailable),
    }
}
