use std::sync::Arc;

use axum::{
    Json,
    extract::{DefaultBodyLimit, OriginalUri, State, rejection::JsonRejection},
    http::HeaderMap,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use crate::{
    controller::web_auth::{
        authenticated_response, bearer, body, browser_boundary, invalid_request, no_store,
        parse_uuid, self_subject, session_error,
    },
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        auth::UserReauthScope,
    },
    utils::HttpResult,
};

mod credit;
mod home;
mod keys;
mod models;
mod performance_events;
mod records;
mod sensitive_content;
mod statistics;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
    #[serde(default)]
    approval_ticket: Option<String>,
}

#[derive(Serialize)]
struct MeResponse {
    #[serde(flatten)]
    subject: crate::service::auth::UserMeView,
    performance_log: crate::service::performance_log::client::ClientSettings,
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
    no_store(
        HttpResult::new(MeResponse {
            subject: subject.view(),
            performance_log: state.performance_log().client_settings(),
        })
        .into_response(),
    )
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
            .consume_user_approval(access, UserReauthScope::ChangePassword, ticket)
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
        .route("/me/statistics/context", get(statistics::context))
        .route("/me/statistics/today", get(statistics::today))
        .route("/me/statistics/lifetime", get(statistics::lifetime))
        .route("/me/statistics/resolve", post(statistics::resolve))
        .route("/me/statistics/current", post(statistics::current))
        .route("/me/statistics/previous", post(statistics::previous))
        .route("/me/statistics/models", post(statistics::models))
        .route("/me/credit-account", get(credit::summary))
        .route("/me/credit-account/transactions", get(credit::transactions))
        .route("/me/credit-account/cycles", get(credit::cycles))
        .route("/me/credit-account/changes", get(credit::changes))
        .route("/me/password", post(change_password))
        .route("/me/keys", get(keys::list).post(keys::issue))
        .route("/me/keys/{key_id}/rotate", post(keys::rotate))
        .route("/me/keys/{key_id}/revoke", post(keys::revoke))
        .route("/me/models", get(models::list))
        .route("/me/models/connection", get(models::connection))
        .route("/me/models/{model_id}/prices", get(models::prices))
        .route("/me/request-records", get(records::list))
        .route("/me/request-records/filters", get(records::options))
        .route("/me/request-records/{request_id}", get(records::detail))
        .layer(DefaultBodyLimit::max(4096))
        .merge(sensitive_content::router())
        .merge(performance_events::router())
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
        assert!(document["paths"]["/api/me/statistics/home"].is_null());
        assert!(document["paths"]["/api/me/statistics/usage"].is_null());
        assert!(document["paths"]["/api/me/statistics/context"]["get"].is_mapping());
        for (path, method) in [
            ("today", "get"),
            ("lifetime", "get"),
            ("resolve", "post"),
            ("current", "post"),
            ("previous", "post"),
            ("models", "post"),
        ] {
            assert!(
                document["paths"][format!("/api/me/statistics/{path}").as_str()][method]
                    .is_mapping()
            );
        }
        for schema in [
            "SelfStatisticsReadInput",
            "SelfStatisticsModelsInput",
            "SelfStatisticsCurrent",
            "SelfStatisticsPrevious",
            "SelfStatisticsModels",
            "SelfStatisticsToday",
            "SelfStatisticsLifetime",
        ] {
            assert_eq!(
                document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
                Some(false)
            );
            for hidden in ["user_id", "owner", "provider_id", "cost"] {
                assert!(document["components"]["schemas"][schema]["properties"][hidden].is_null());
            }
        }
        assert_eq!(
            document["components"]["schemas"]["SelfStatisticsTimePreset"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            8
        );
        assert!(
            document["components"]["schemas"]["SelfStatisticsCounts"]["properties"]["failed"]
                .is_null()
        );
        assert!(
            document["components"]["schemas"]["Overview"]["properties"]["visible_provider_count"]
                .is_null()
        );
        assert!(document["paths"]["/api/me/performance-events"]["post"].is_mapping());
        for name in [
            "ClientPerformanceBatch",
            "ClientPerformanceEvent",
            "ClientPerformanceSettings",
            "ClientPerformanceReceipt",
        ] {
            assert_eq!(
                document["components"]["schemas"][name]["additionalProperties"].as_bool(),
                Some(false)
            );
        }
        assert!(document["components"]["schemas"]["SelfStatisticsProjection"].is_null());
        for name in ["SelfStatisticsFilters", "SelfStatisticsPageInput"] {
            assert_eq!(
                document["components"]["schemas"][name]["additionalProperties"].as_bool(),
                Some(false)
            );
            for field in [
                "user_id",
                "owner",
                "provider_id",
                "cost",
                "cursor_received_at",
                "upper_request_record_id",
                "credential_epoch",
            ] {
                assert!(document["components"]["schemas"][name]["properties"][field].is_null());
            }
        }
        assert_eq!(
            document["components"]["schemas"]["SelfStatisticsPreset"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            6
        );
        assert_eq!(document["components"]["schemas"]["SelfStatisticsCurrent"]["properties"]["trend"]["maxItems"].as_u64(),Some(1000));
        let record_parameters = document["paths"]["/api/me/request-records"]["get"]["parameters"]
            .as_sequence()
            .unwrap();
        assert!(
            record_parameters
                .iter()
                .any(|value| value["name"].as_str() == Some("api_key_id")
                    && value["schema"]["minimum"].as_i64() == Some(1))
        );
        for denied in ["user_id", "owner", "credential_epoch"] {
            assert!(
                !record_parameters
                    .iter()
                    .any(|value| value["name"].as_str() == Some(denied))
            );
        }
        assert!(document["paths"]["/api/me/models/connection"]["get"].is_mapping());
        assert!(document["paths"]["/api/me/models/connection"]["post"].is_null());
        let query = document["paths"]["/api/me/models/connection"]["get"]["parameters"]
            .as_sequence()
            .unwrap();
        assert_eq!(query.len(), 1);
        assert_eq!(query[0]["name"].as_str(), Some("name"));
        for schema in [
            "SelfModelConnection",
            "SelfConnectionCell",
            "SelfConnectionShape",
            "SelfConnectionVersions",
        ] {
            assert_eq!(
                document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
                Some(false)
            );
            for hidden in [
                "api_key",
                "api_key_id",
                "user_id",
                "upstream_url",
                "channel_config",
                "credentials",
                "wallet",
            ] {
                assert!(document["components"]["schemas"][schema]["properties"][hidden].is_null());
            }
        }
        for (path, schema) in [
            ("/api/me/credit-account", "SelfCreditSummary"),
            ("/api/me/credit-account/cycles", "SelfCreditCycles"),
            ("/api/me/credit-account/changes", "SelfCreditChanges"),
            (
                "/api/me/credit-account/transactions",
                "SelfCreditTransactions",
            ),
        ] {
            assert!(document["paths"][path]["get"].is_mapping());
            assert!(document["paths"][path]["post"].is_null());
            assert_eq!(
                document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
                Some(false)
            );
        }
        for schema in [
            "SelfCreditSummary",
            "SelfCreditTransaction",
            "SelfCreditChange",
            "SelfCreditPlan",
            "SelfCreditCycle",
        ] {
            for denied in [
                "user_id",
                "credit_account_id",
                "operator",
                "reason",
                "manager_operation_id",
                "balance_after",
                "revision",
            ] {
                assert!(document["components"]["schemas"][schema]["properties"][denied].is_null());
            }
        }
        for (schema, fields) in [
            ("SelfCreditSummary", vec!["balance"]),
            ("SelfCreditPlan", vec!["amount", "cap_amount"]),
            ("SelfCreditTransaction", vec!["amount"]),
        ] {
            for field in fields {
                assert!(document["components"]["schemas"][schema]["properties"][field].is_null());
            }
        }
        assert_eq!(document["components"]["schemas"]["SelfCreditCycleEntry"]["properties"]["balance_before_picos"]["type"].as_str(),Some("string"));
        assert_eq!(document["components"]["schemas"]["SelfCreditTransaction"]["properties"]["kind"]["enum"].as_sequence().unwrap().len(), 6);
        assert_eq!(document["components"]["schemas"]["SelfCreditTransactions"]["properties"]["items"]["maxItems"].as_u64(), Some(100));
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

    #[test]
    fn self_errors_openapi_is_closed_and_distinguishes_history_from_console_reads() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/self-account.openapi.yaml"
        ))
        .unwrap();
        let schemas = &document["components"]["schemas"];
        assert_eq!(
            schemas["SelfErrorCategory"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            10
        );
        assert_eq!(
            schemas["SelfErrorAction"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            6
        );
        assert_eq!(
            schemas["SelfQueryReason"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            7
        );
        for (name, count) in [("SelfRecordError", 3), ("SelfQueryError", 2)] {
            assert_eq!(schemas[name]["additionalProperties"].as_bool(), Some(false));
            assert_eq!(
                schemas[name]["properties"].as_mapping().unwrap().len(),
                count
            );
            for hidden in [
                "request_id",
                "user_id",
                "provider_error",
                "upstream_url",
                "route",
                "notes",
                "operator",
                "raw_error",
                "retry_url",
            ] {
                assert!(
                    schemas[name]["properties"][hidden].is_null(),
                    "{name}/{hidden}"
                );
            }
        }
        let branches: Vec<serde_json::Value> = serde_yaml::from_value(
            schemas["RecordSummary"]["properties"]["error"]["anyOf"].clone(),
        )
        .unwrap();
        assert_eq!(branches.len(), 2);
        assert!(branches.contains(&serde_json::json!({"type": "null"})));
        assert!(branches.contains(&serde_json::json!({
            "$ref": "#/components/schemas/SelfRecordError"
        })));
    }
}

#[cfg(test)]
#[path = "me/history_identity_tests.rs"]
mod history_identity_tests;
