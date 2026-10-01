use std::sync::Arc;

use axum::{
    Json,
    extract::{DefaultBodyLimit, OriginalUri, State, rejection::JsonRejection},
    http::HeaderMap,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    controller::web_auth::{
        authenticated_response, bearer, body, browser_boundary, invalid_request, no_store,
        parse_uuid, self_subject, session_error,
    },
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        auth::AdminReauthScope,
    },
    utils::HttpResult,
};

mod home;
mod keys;
mod models;
mod records;
mod sensitive_content;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
    #[serde(default)]
    approval_ticket: Option<String>,
}

async fn me(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if uri.query().is_some() {
        return invalid_request();
    }
    let subject = match self_subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(response) => return response,
    };
    no_store(HttpResult::new(subject.view()).into_response())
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
        .route("/me/overview", get(home::overview))
        .route("/me/statistics/home", get(home::statistics))
        .route("/me/password", post(change_password))
        .route("/me/keys", get(keys::list).post(keys::issue))
        .route("/me/keys/{key_id}/rotate", post(keys::rotate))
        .route("/me/keys/{key_id}/revoke", post(keys::revoke))
        .route("/me/models", get(models::list))
        .route("/me/models/{model_id}/prices", get(models::prices))
        .route("/me/request-records", get(records::list))
        .route("/me/request-records/filters", get(records::options))
        .route("/me/request-records/{request_id}", get(records::detail))
        .layer(DefaultBodyLimit::max(4096))
        .merge(sensitive_content::router())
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
        assert!(document["paths"]["/api/me/overview"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/statistics/home"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/password"]["post"].is_mapping());
        assert!(document["paths"]["/api/me/keys"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/keys"]["post"].is_mapping());
        assert!(document["paths"]["/api/me/keys/{key_id}/rotate"]["post"].is_mapping());
        assert!(document["paths"]["/api/me/keys/{key_id}/revoke"]["post"].is_mapping());
        assert!(document["paths"]["/api/me/models"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/models/{model_id}/prices"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/request-records"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/request-records/filters"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/request-records/{request_id}"]["get"].is_mapping());
        for (path, method) in [
            ("/api/me/sensitive-content", "get"),
            ("/api/me/sensitive-content", "put"),
            ("/api/me/sensitive-content/preview", "post"),
        ] {
            assert!(document["paths"][path][method].is_mapping());
        }
        assert_eq!(
            document["paths"]["/api/me/sensitive-content"]["put"]["x-cyder-body-limit-bytes"]
                .as_u64(),
            Some(1_048_576)
        );
        assert_eq!(document["paths"]["/api/me/sensitive-content/preview"]["post"]["x-cyder-body-limit-bytes"].as_u64(), Some(2_097_152));
        for name in [
            "SaveSensitivePolicy",
            "PreviewSensitivePolicy",
            "SensitiveDraft",
            "SensitiveExactDraft",
        ] {
            assert_eq!(
                document["components"]["schemas"][name]["additionalProperties"].as_bool(),
                Some(false)
            );
            for field in ["user_id", "owner", "final_target"] {
                assert!(document["components"]["schemas"][name]["properties"][field].is_null());
            }
        }
        assert_eq!(
            document["components"]["schemas"]["ChangePasswordRequest"]["additionalProperties"]
                .as_bool(),
            Some(false)
        );
        assert!(document["paths"]["/ai/manager/api/me"].is_null());
        for field in [
            "user_id",
            "owner",
            "role",
            "api_key",
            "is_enabled",
            "acl_rules",
        ] {
            assert!(
                document["components"]["schemas"]["CreateOwnKey"]["properties"][field].is_null(),
                "self Key creation must not accept {field}"
            );
        }
        assert!(document["components"]["schemas"]["Key"]["properties"]["api_key"].is_null());
    }
}
