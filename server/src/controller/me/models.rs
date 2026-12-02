use std::sync::Arc;

use axum::{
    extract::{Path, Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde::Deserialize;

use crate::{
    controller::web_auth::{invalid_request, no_store, self_account_error, self_subject},
    service::{app_state::AppState, self_account::SelfModelQuery},
    utils::HttpResult,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModelsQuery {
    search: Option<String>,
    provider_ids: Option<String>,
    billing: Option<String>,
    only_logical: Option<bool>,
    limit: Option<i64>,
    offset: Option<i64>,
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<ModelsQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let query = match query {
        Ok(Query(value)) => value,
        Err(_) => return invalid_request(),
    };
    let provider_ids = match query.provider_ids {
        None => Vec::new(),
        Some(value) if value.is_empty() => return invalid_request(),
        Some(value) => {
            let mut parsed = Vec::new();
            for id in value.split(',') {
                let Ok(id) = id.parse::<i64>() else {
                    return invalid_request();
                };
                if id <= 0 || parsed.contains(&id) {
                    return invalid_request();
                }
                parsed.push(id);
            }
            parsed
        }
    };
    let billing = match query.billing {
        None => None,
        Some(value) => match crate::service::self_account::ModelBillingClass::parse(&value) {
            Some(value) => Some(value),
            None => return invalid_request(),
        },
    };
    match state
        .self_account()
        .list_models(
            &subject,
            SelfModelQuery {
                search: query.search,
                provider_ids,
                billing,
                only_logical: query.only_logical.unwrap_or(false),
                limit: query.limit.unwrap_or(20),
                offset: query.offset.unwrap_or(0),
            },
        )
        .await
    {
        Ok(page) => no_store(HttpResult::new(page).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(super) async fn prices(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(model_id): Path<String>,
    query: Result<Query<std::collections::BTreeMap<String, String>>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    match query {
        Ok(Query(value)) if value.is_empty() => {}
        _ => return invalid_request(),
    }
    let Some(model_id) = model_id.parse::<i64>().ok().filter(|value| *value > 0) else {
        return self_account_error(crate::service::self_account::SelfAccountError::NotFound);
    };
    match state.self_account().model_prices(&subject, model_id).await {
        Ok(prices) => no_store(HttpResult::new(prices).into_response()),
        Err(error) => self_account_error(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConnectionQuery {
    name: String,
}

pub(super) async fn connection(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<ConnectionQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match query {
        Ok(Query(v)) => v.name,
        Err(_) => return invalid_request(),
    };
    match state.self_account().model_connection(&subject, &name).await {
        Ok(v) => no_store(HttpResult::new(v).into_response()),
        Err(e) => self_account_error(e),
    }
}
