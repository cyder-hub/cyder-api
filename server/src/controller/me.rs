use std::sync::Arc;

use axum::{
    Json,
    extract::{DefaultBodyLimit, State, rejection::JsonRejection},
    http::HeaderMap,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    controller::web_auth::{
        authenticated_response, bearer, body, browser_boundary, no_store, parse_uuid, session_error,
    },
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        auth::AdminReauthScope,
    },
    utils::HttpResult,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
    #[serde(default)]
    approval_ticket: Option<String>,
}

async fn me(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    match state.auth().me(access).await {
        Ok(subject) => no_store(HttpResult::new(subject).into_response()),
        Err(error_value) => session_error(error_value),
    }
}

async fn change_password(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Result<Json<ChangePasswordRequest>, JsonRejection>,
) -> Response {
    let access = match bearer(&headers) {
        Ok(access) => access,
        Err(response) => return response,
    };
    let request = match body(request) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let approval = if let Some(ticket) = request.approval_ticket.as_deref() {
        let ticket = match parse_uuid(ticket) {
            Ok(ticket) => ticket,
            Err(response) => return response,
        };
        match state
            .auth()
            .consume_admin_approval(access, AdminReauthScope::ChangePassword, ticket)
            .await
        {
            Ok(approval) => Some(approval),
            Err(error_value) => return session_error(error_value),
        }
    } else {
        None
    };
    match state
        .auth()
        .change_own_password_after_reauth(
            access,
            &request.current_password,
            &request.new_password,
            approval,
        )
        .await
    {
        Ok(tokens) => authenticated_response(&state, tokens)
            .await
            .unwrap_or_else(|error| error),
        Err(error_value) => session_error(error_value),
    }
}

pub(crate) fn create_me_router(state: Arc<AppState>) -> StateRouter {
    create_state_router()
        .route("/me", get(me))
        .route("/me/password", post(change_password))
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn_with_state(state, browser_boundary))
}

#[cfg(test)]
mod contract_tests {
    #[test]
    fn self_account_openapi_matches_routes_and_password_command() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/self-account.openapi.yaml"
        ))
        .unwrap();
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert!(document["paths"]["/api/me"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/password"]["post"].is_mapping());
        assert_eq!(
            document["components"]["schemas"]["ChangePasswordRequest"]["additionalProperties"]
                .as_bool(),
            Some(false)
        );
        assert!(document["paths"]["/ai/manager/api/me"].is_null());
    }
}
