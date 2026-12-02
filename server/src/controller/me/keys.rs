//! Browser User Key routes. The URL never chooses a User owner.

use std::sync::Arc;

use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    controller::web_auth::{body, invalid_request, no_store, self_account_error, self_subject},
    service::{
        app_state::AppState,
        self_account::{CreateSelfKey, SelfKeyError},
    },
    utils::HttpResult,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyPageQuery {
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateKeyRequest {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    expires_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpectedRevision {
    expected_revision: i64,
}

fn key_error(error: SelfKeyError) -> Response {
    match error {
        SelfKeyError::Scope(error) => self_account_error(error),
        SelfKeyError::Invalid => invalid_request(),
        SelfKeyError::Conflict => no_store((
            StatusCode::CONFLICT,
            Json(json!({"code":1430,"symbol":"SELF_KEY_CONFLICT","msg":"Key state changed; reload before retrying"})),
        ).into_response()),
        SelfKeyError::LimitExceeded => no_store((
            StatusCode::CONFLICT,
            Json(json!({"code":1431,"symbol":"SELF_KEY_LIMIT","msg":"User Key limit reached"})),
        ).into_response()),
        SelfKeyError::CommittedButUnpublished => no_store((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"code":1432,"symbol":"SELF_KEY_COMMITTED_UNPUBLISHED","msg":"Key change committed but runtime publication failed; check current state before another command","committed":true})),
        ).into_response()),
        SelfKeyError::Unavailable => no_store((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"code":1433,"symbol":"SELF_KEY_UNAVAILABLE","msg":"Key service unavailable"})),
        ).into_response()),
    }
}

fn key_id(path: Path<String>) -> Result<i64, Response> {
    path.0
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| self_account_error(crate::service::self_account::SelfAccountError::NotFound))
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<KeyPageQuery>, QueryRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    let query = match query {
        Ok(Query(query)) => query,
        Err(_) => return invalid_request(),
    };
    match state
        .self_account()
        .list_keys(
            &subject,
            query.limit.unwrap_or(50),
            query.offset.unwrap_or(0),
        )
        .await
    {
        Ok(page) => no_store(HttpResult::new(page).into_response()),
        Err(error) => key_error(error),
    }
}

pub(super) async fn issue(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Result<Json<CreateKeyRequest>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .self_account()
        .issue_key(
            &subject,
            CreateSelfKey {
                name: request.name,
                description: request.description,
                expires_at: request.expires_at,
            },
        )
        .await
    {
        Ok(issued) => no_store(HttpResult::new(issued).into_response()),
        Err(error) => key_error(error),
    }
}

pub(super) async fn rotate(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    path: Path<String>,
    request: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    let key_id = match key_id(path) {
        Ok(key_id) => key_id,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .self_account()
        .rotate_key(&subject, key_id, request.expected_revision)
        .await
    {
        Ok(issued) => no_store(HttpResult::new(issued).into_response()),
        Err(error) => key_error(error),
    }
}

pub(super) async fn revoke(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    path: Path<String>,
    request: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    let key_id = match key_id(path) {
        Ok(key_id) => key_id,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .self_account()
        .revoke_key(&subject, key_id, request.expected_revision)
        .await
    {
        Ok(()) => no_store(HttpResult::new(()).into_response()),
        Err(error) => key_error(error),
    }
}
