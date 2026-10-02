use std::sync::Arc;

use axum::{
    extract::{Path, Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation, RequestRecordStatus},
    request_evidence::RequestRecordId,
};
use serde::Deserialize;

use crate::{
    controller::web_auth::{invalid_request, no_store, self_account_error, self_subject},
    service::{
        app_state::AppState,
        self_account::{SelfAccountError, SelfRecordFilters},
    },
    utils::HttpResult,
};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RequestSource {
    Standard,
    AdminDiagnostic,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordQuery {
    api_key_id: Option<i64>,
    model_id: Option<i64>,
    logical_model_id: Option<i64>,
    status: Option<RequestRecordStatus>,
    request_source: Option<RequestSource>,
    operation: Option<RequestOperation>,
    downstream_protocol: Option<DownstreamProtocol>,
    received_at_from: Option<i64>,
    received_at_to: Option<i64>,
    cursor: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OptionQuery {
    search: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<RecordQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let query = match query {
        Ok(Query(value)) => value,
        Err(_) => return invalid_request(),
    };
    let filters = SelfRecordFilters {
        api_key_id: query.api_key_id,
        model_id: query.model_id,
        logical_model_id: query.logical_model_id,
        status: query.status.map(|value| value.as_str().to_owned()),
        request_source: query.request_source.map(|value| match value {
            RequestSource::Standard => "STANDARD".to_owned(),
            RequestSource::AdminDiagnostic => "ADMIN_DIAGNOSTIC".to_owned(),
        }),
        operation: query.operation.map(|value| value.as_str().to_owned()),
        downstream_protocol: query.downstream_protocol.map(|value| match value {
            DownstreamProtocol::Openai => "OPENAI".to_owned(),
            DownstreamProtocol::Responses => "RESPONSES".to_owned(),
            DownstreamProtocol::Anthropic => "ANTHROPIC".to_owned(),
            DownstreamProtocol::Gemini => "GEMINI".to_owned(),
        }),
        received_at_from: query.received_at_from,
        received_at_to: query.received_at_to,
        cursor: query.cursor,
        limit: query.limit.unwrap_or(20),
    };
    match state.self_account().list_records(&subject, filters).await {
        Ok(page) => no_store(HttpResult::new(page).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(super) async fn options(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<OptionQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let query = match query {
        Ok(Query(value)) => value,
        Err(_) => return invalid_request(),
    };
    match state
        .self_account()
        .record_options(
            &subject,
            query.search.unwrap_or_default(),
            query.limit.unwrap_or(20),
            query.offset.unwrap_or(0),
        )
        .await
    {
        Ok(page) => no_store(HttpResult::new(page).into_response()),
        Err(error) => self_account_error(error),
    }
}

pub(super) async fn detail(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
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
    let Ok(request_id) = RequestRecordId::parse(&request_id) else {
        return self_account_error(SelfAccountError::NotFound);
    };
    match state
        .self_account()
        .record_detail(&subject, request_id.as_str().to_owned())
        .await
    {
        Ok(record) => no_store(HttpResult::new(record).into_response()),
        Err(error) => self_account_error(error),
    }
}
