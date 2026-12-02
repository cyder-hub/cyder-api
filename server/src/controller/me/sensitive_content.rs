use std::sync::Arc;

use axum::{
    Json,
    extract::{DefaultBodyLimit, OriginalUri, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use cyder_domain::sensitive_content::{
    PolicyDraft, PolicyError, ProcessingError, SensitiveText, limits::*,
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    controller::web_auth::{invalid_request, no_store, self_account_error, self_subject},
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        self_account::SelfSensitiveContentError,
        sensitive_content::SensitiveContentError,
    },
    utils::HttpResult,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveRequest {
    expected_revision: i64,
    draft_policy: PolicyDraft,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewRequest {
    text: SensitiveText,
    draft_policy: PolicyDraft,
    provider_id: Option<i64>,
}

fn request_body<T>(request: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    request.map(|Json(value)| value).map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            no_store((StatusCode::PAYLOAD_TOO_LARGE, Json(json!({
                "code": 1443, "symbol": "SENSITIVE_CONTENT_LIMIT_EXCEEDED", "msg": "request body exceeds the route limit",
            }))).into_response())
        } else { invalid_request() }
    })
}
fn error(error: SelfSensitiveContentError) -> Response {
    let error = match error {
        SelfSensitiveContentError::Scope(scope) => return self_account_error(scope),
        SelfSensitiveContentError::Sensitive(error) => error,
    };
    let (status, code, symbol, message) = match error {
        SensitiveContentError::Invalid(
            PolicyError::TooManyRules
            | PolicyError::OriginalTooLarge
            | PolicyError::TargetTooLarge
            | PolicyError::AffixTooLarge,
        ) => (
            StatusCode::BAD_REQUEST,
            1443,
            "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
            "sensitive content limit exceeded",
        ),
        SensitiveContentError::Invalid(_) => (
            StatusCode::BAD_REQUEST,
            1440,
            "SENSITIVE_CONTENT_INVALID_POLICY",
            "invalid sensitive content policy",
        ),
        SensitiveContentError::RevisionConflict => (
            StatusCode::CONFLICT,
            1441,
            "SENSITIVE_CONTENT_REVISION_CONFLICT",
            "policy changed; reload before saving",
        ),
        SensitiveContentError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            1442,
            "SENSITIVE_CONTENT_POLICY_UNAVAILABLE",
            "policy unavailable; read back before another save",
        ),
        SensitiveContentError::Busy => (
            StatusCode::SERVICE_UNAVAILABLE,
            1444,
            "SENSITIVE_CONTENT_BUSY",
            "sensitive content processing is busy",
        ),
        SensitiveContentError::Processing(processing) => match processing {
            ProcessingError::Blocked => (
                StatusCode::BAD_REQUEST,
                1445,
                "SENSITIVE_CONTENT_BLOCKED",
                "sensitive content blocked",
            ),
            ProcessingError::RuleConflict => (
                StatusCode::BAD_REQUEST,
                1446,
                "SENSITIVE_CONTENT_RULE_CONFLICT",
                "sensitive content rules conflict",
            ),
            ProcessingError::ReplacementCollision => (
                StatusCode::BAD_REQUEST,
                1447,
                "SENSITIVE_CONTENT_REPLACEMENT_COLLISION",
                "replacement targets collide",
            ),
            ProcessingError::LimitExceeded(_) => (
                StatusCode::BAD_REQUEST,
                1443,
                "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
                "sensitive content limit exceeded",
            ),
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                1448,
                "SENSITIVE_CONTENT_PROCESSING_FAILED",
                "sensitive content processing failed",
            ),
        },
        SensitiveContentError::Cancelled | SensitiveContentError::ProcessingFailed => (
            StatusCode::INTERNAL_SERVER_ERROR,
            1448,
            "SENSITIVE_CONTENT_PROCESSING_FAILED",
            "sensitive content processing failed",
        ),
    };
    no_store(
        (
            status,
            Json(json!({"code": code, "symbol": symbol, "msg": message})),
        )
            .into_response(),
    )
}

async fn read(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    match state.self_account().sensitive_content(&subject).await {
        Ok(view) => no_store(HttpResult::new(view).into_response()),
        Err(value) => error(value),
    }
}
async fn save(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<SaveRequest>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match request_body(request) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if request.expected_revision < 0 {
        return invalid_request();
    }
    match state
        .self_account()
        .save_sensitive_content(&subject, request.expected_revision, request.draft_policy)
        .await
    {
        Ok(view) => no_store(HttpResult::new(view).into_response()),
        Err(value) => error(value),
    }
}
async fn preview(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    request: Result<Json<PreviewRequest>, JsonRejection>,
) -> Response {
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    if uri.query().is_some() {
        return invalid_request();
    }
    let request = match request_body(request) {
        Ok(value) => value,
        Err(response) => return response,
    };
    match state
        .self_account()
        .preview_sensitive_content(
            &subject,
            request.text,
            request.draft_policy,
            request.provider_id,
        )
        .await
    {
        Ok(view) => no_store(HttpResult::new(view).into_response()),
        Err(value) => error(value),
    }
}

pub(super) fn router() -> StateRouter {
    create_state_router()
        .route(
            "/me/sensitive-content",
            get(read).merge(put(save).layer(DefaultBodyLimit::max(POLICY_HTTP_BODY_BYTES))),
        )
        .route(
            "/me/sensitive-content/preview",
            post(preview).layer(DefaultBodyLimit::max(PREVIEW_HTTP_BODY_BYTES)),
        )
}

#[cfg(test)]
mod tests;
