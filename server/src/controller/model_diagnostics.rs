use std::sync::Arc;

use axum::{
    Json,
    extract::{Extension, Path, State, rejection::JsonRejection},
    routing::{get, post},
};
use chrono::Utc;
use cyder_domain::{
    channel::ChannelApiId,
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind, DiagnosticIntent},
};
use serde::{Deserialize, Serialize};

use crate::{
    service::{
        admin::model_diagnostics::{DiagnosticSettingsView, UpdateDiagnosticSettingsInput},
        app_state::{AppState, StateRouter, create_state_router},
        model_diagnostics::{
            DiagnosticConsumerIdentityError, DiagnosticConsumerIdentityResolver,
            DiagnosticConsumerIdentityUnavailable, DiagnosticCredentialError,
            planner::{
                DiagnosticApiCaseSelection, DiagnosticPlan, DiagnosticPlanBuildError,
                DiagnosticPlanInput, build_plan,
            },
        },
    },
    utils::{HttpResult, auth::ManagerAuthContext},
};

use super::ManagerApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateDiagnosticSettingsRequest {
    expected_revision: i64,
    #[serde(deserialize_with = "required_nullable")]
    default_api_key_id: Option<i64>,
}

fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

fn json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid model diagnostic settings payload: {}",
            error.body_text()
        )))
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanDiagnosticRequest {
    intent: DiagnosticIntent,
    entry_kind: DiagnosticEntryKind,
    model_id: Option<i64>,
    provider_credential_id: Option<i64>,
    reference_model_id: Option<i64>,
    host_model_id: Option<i64>,
    #[serde(default)]
    api_ids: Vec<ChannelApiId>,
    #[serde(default)]
    case_ids: Vec<DiagnosticCaseId>,
    #[serde(default)]
    api_case_selections: Vec<DiagnosticApiCaseSelection>,
    preview_fingerprint: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecuteDiagnosticRequest {
    execution_credential: String,
}

#[derive(Debug, Serialize)]
struct ExecuteDiagnosticResponse {
    case_id: DiagnosticCaseId,
    result: crate::proxy::model_diagnostics::runner::DiagnosticCaseExecutionResponse,
}

pub(super) fn plan_error(error: DiagnosticPlanBuildError) -> ManagerApiError {
    match error {
        DiagnosticPlanBuildError::PreviewStale => ManagerApiError::DiagnosticPlanStale,
        DiagnosticPlanBuildError::TargetNotFound => {
            ManagerApiError::NotFound(Some(error.to_string()))
        }
        DiagnosticPlanBuildError::Consumer(error) => consumer_identity_error(error),
        DiagnosticPlanBuildError::CatalogUnavailable
        | DiagnosticPlanBuildError::CredentialUnavailable
        | DiagnosticPlanBuildError::CredentialSigning => {
            ManagerApiError::StoreError(Some(error.to_string()))
        }
        DiagnosticPlanBuildError::InvalidSelection(_)
        | DiagnosticPlanBuildError::NoExecutableCases
        | DiagnosticPlanBuildError::TooManyItems => {
            ManagerApiError::ParamInvalid(Some(error.to_string()))
        }
    }
}

fn consumer_identity_error(error: DiagnosticConsumerIdentityError) -> ManagerApiError {
    match error {
        DiagnosticConsumerIdentityError::Unavailable(unavailable) => {
            use crate::service::admin::model_diagnostics::DiagnosticApiKeyAvailability;
            let availability = match unavailable {
                DiagnosticConsumerIdentityUnavailable::NotConfigured => {
                    DiagnosticApiKeyAvailability::Unconfigured
                }
                DiagnosticConsumerIdentityUnavailable::Missing => {
                    DiagnosticApiKeyAvailability::Missing
                }
                DiagnosticConsumerIdentityUnavailable::Disabled => {
                    DiagnosticApiKeyAvailability::Disabled
                }
                DiagnosticConsumerIdentityUnavailable::Expired => {
                    DiagnosticApiKeyAvailability::Expired
                }
            };
            ManagerApiError::DiagnosticApiKeyUnavailable { availability }
        }
        DiagnosticConsumerIdentityError::Persistence(error) => error.into(),
    }
}

async fn plan_diagnostics(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    Extension(manager): Extension<ManagerAuthContext>,
    payload: Result<Json<PlanDiagnosticRequest>, JsonRejection>,
) -> Result<HttpResult<DiagnosticPlan>, ManagerApiError> {
    let request = json(payload)?;
    let plan = build_plan(
        &app_state,
        DiagnosticPlanInput {
            manager_id: manager.manager_id,
            provider_id,
            intent: request.intent,
            entry_kind: request.entry_kind,
            model_id: request.model_id,
            provider_credential_id: request.provider_credential_id,
            reference_model_id: request.reference_model_id,
            host_model_id: request.host_model_id,
            api_ids: request.api_ids,
            case_ids: request.case_ids,
            api_case_selections: request.api_case_selections,
            preview_fingerprint: request.preview_fingerprint,
        },
    )
    .await
    .map_err(plan_error)?;
    Ok(HttpResult::new(plan))
}

fn credential_error(error: DiagnosticCredentialError) -> ManagerApiError {
    ManagerApiError::DiagnosticCredentialInvalid {
        reason: error.to_string(),
    }
}

async fn execute_diagnostic(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<crate::service::operation_audit::VerifiedOperationActor>,
    Path(provider_id): Path<i64>,
    Extension(manager): Extension<ManagerAuthContext>,
    payload: Result<Json<ExecuteDiagnosticRequest>, JsonRejection>,
) -> Result<HttpResult<ExecuteDiagnosticResponse>, ManagerApiError> {
    if actor.permission() != cyder_domain::user::UserOperation::DiagnosticsExecute {
        return Err(ManagerApiError::Forbidden(None));
    }
    let request = json(payload)?;
    let credential = app_state
        .model_diagnostics()
        .authority()
        .verify(
            &request.execution_credential,
            manager.manager_id,
            Utc::now().timestamp(),
        )
        .map_err(credential_error)?;
    if credential.provider_id != provider_id {
        return Err(ManagerApiError::DiagnosticCredentialInvalid {
            reason: "diagnostic execution credential targets another Provider".to_string(),
        });
    }
    let catalog = app_state
        .catalog()
        .get_models_catalog()
        .await
        .map_err(|error| ManagerApiError::StoreError(Some(error.to_string())))?;
    let provider_current = catalog.providers.iter().any(|provider| {
        provider.id == credential.provider_id
            && provider.version_id == credential.provider_version_id
            && provider.channel_type == credential.api.channel_type
    });
    let model_current = catalog.models.iter().any(|model| {
        model.id == credential.model_id
            && model.version_id == credential.model_version_id
            && model.provider_id == credential.provider_id
    });
    if !provider_current || !model_current || credential.api.definition().is_err() {
        return Err(ManagerApiError::DiagnosticPlanStale);
    }
    if let Some(tool_id) = credential.hosted_tool_model_id {
        let tool_current = catalog.models.iter().any(|model| {
            model.id == tool_id
                && Some(model.version_id) == credential.hosted_tool_model_version_id
                && model.provider_id == credential.provider_id
        });
        let host_still_binds_tool = catalog.models.iter().any(|model| {
            model.id == credential.model_id && model.default_image_tool_model_id == Some(tool_id)
        });
        if !tool_current || !host_still_binds_tool {
            return Err(ManagerApiError::DiagnosticPlanStale);
        }
    }
    let provider_credential =
        cyder_database::provider::ProviderApiKeyRepository::get_summary_by_id(
            app_state.database(),
            credential.provider_id,
            credential.credential_id,
        )
        .await
        .map_err(|_| ManagerApiError::DiagnosticPlanStale)?;
    if provider_credential.updated_at != credential.credential_updated_at {
        return Err(ManagerApiError::DiagnosticPlanStale);
    }
    let consumer = app_state
        .model_diagnostics()
        .resolve(Utc::now().timestamp_millis())
        .await
        .map_err(consumer_identity_error)?;
    if consumer.api_key.id != credential.consumer_api_key_id
        || consumer.api_key.revision != credential.consumer_api_key_revision
    {
        return Err(ManagerApiError::DiagnosticPlanStale);
    }
    let _permit = app_state
        .model_diagnostics()
        .authority()
        .try_acquire()
        .ok_or(ManagerApiError::DiagnosticBusy)?;
    let case_id = credential.case_id;
    let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
        Arc::clone(&app_state),
        credential,
        crate::proxy::model_diagnostics::execution::DiagnosticRequestCancellation::new(),
    )
    .await;
    Ok(HttpResult::new(ExecuteDiagnosticResponse {
        case_id,
        result,
    }))
}

async fn get_settings(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<DiagnosticSettingsView>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().model_diagnostics.get_settings().await?,
    ))
}

async fn update_settings(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<crate::service::operation_audit::VerifiedOperationActor>,
    payload: Result<Json<UpdateDiagnosticSettingsRequest>, JsonRejection>,
) -> Result<HttpResult<DiagnosticSettingsView>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .model_diagnostics
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: request.expected_revision,
                    default_api_key_id: request.default_api_key_id,
                },
            )
            .await?,
    ))
}

pub(super) fn create_model_diagnostics_router() -> StateRouter {
    create_state_router()
        .route(
            "/model-diagnostics/settings",
            get(get_settings).put(update_settings),
        )
        .route(
            "/provider/{provider_id}/diagnostics/plan",
            post(plan_diagnostics),
        )
        .route(
            "/provider/{provider_id}/diagnostics/execute",
            post(execute_diagnostic),
        )
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Method, Request, StatusCode, header},
    };
    use cyder_database::TestDatabase;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{
        config::ClientIdentityConfig, controller::create_application_router,
        ingress::client_identity::ClientIdentityResolver,
        service::app_state::create_test_app_state,
    };

    use super::*;

    fn upgrade_to_user_schema(database: &TestDatabase) {
        drop(
            cyder_database::startup::StartupDatabaseConnection::establish(
                database.database_url(),
                std::time::Duration::from_secs(5),
            )
            .expect("diagnostic fixture should migrate to User schema"),
        );
    }

    #[tokio::test]
    async fn execution_routes_reject_a_different_grant_before_credentials_or_storage() {
        use cyder_domain::user::{UserOperation, UserRole};
        let database =
            TestDatabase::new_sqlite_default("phase3-diagnostic-execution-permission.sqlite").await;
        upgrade_to_user_schema(&database);
        let app_state = create_test_app_state(database.clone()).await;
        database.execute_batch("CREATE TRIGGER execution_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
        let actor =
            crate::service::admin::model::audit_tests::actor(UserOperation::PricingManagement);
        for (path, payload, provider) in [
            (
                "/provider/7/diagnostics/execute",
                json!({"execution_credential":"unprocessed"}),
                false,
            ),
            (
                "/provider/7/check",
                json!({"model_id":8,"provider_credential_id":9}),
                true,
            ),
        ] {
            let manager = ManagerAuthContext {
                manager_id: 7,
                role: UserRole::Manager,
                manager_subject: "operator".into(),
                login_instance_id: 1,
                access_jti: String::new(),
                historical_session_version: None,
                issued_at: 100,
                expires_at: 200,
                credential_epoch: uuid::Uuid::new_v4(),
                token: "synthetic-unprocessed-token".into(),
                secret_governance_approved: false,
            };
            let router = if provider {
                crate::controller::provider::create_provider_router()
            } else {
                create_model_diagnostics_router()
            };
            let response = router
                .layer(Extension(actor.clone()))
                .layer(Extension(manager))
                .with_state(app_state.clone())
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(path)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(payload.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_response(response, StatusCode::FORBIDDEN, 1006).await;
        }
        #[derive(diesel::QueryableByName)]
        struct Count {
            #[diesel(sql_type=diesel::sql_types::BigInt)]
            value: i64,
        }
        let count =
            cyder_database::test_support::SqliteFixtureConnection::connect(database.database_url())
                .unwrap()
                .get_result::<Count>("SELECT COUNT(*) AS value FROM operation_audit")
                .unwrap()
                .value;
        assert_eq!(count, 0);
    }

    #[test]
    fn settings_payload_requires_explicit_nullable_key_and_rejects_unknown_fields() {
        let selected: UpdateDiagnosticSettingsRequest = serde_json::from_value(
            serde_json::json!({"expected_revision": 0, "default_api_key_id": 7}),
        )
        .unwrap();
        assert_eq!(selected.default_api_key_id, Some(7));
        let cleared: UpdateDiagnosticSettingsRequest = serde_json::from_value(
            serde_json::json!({"expected_revision": 1, "default_api_key_id": null}),
        )
        .unwrap();
        assert_eq!(cleared.default_api_key_id, None);
        assert!(
            serde_json::from_value::<UpdateDiagnosticSettingsRequest>(
                serde_json::json!({"expected_revision": 0})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<UpdateDiagnosticSettingsRequest>(serde_json::json!({
                "expected_revision": 0,
                "default_api_key_id": null,
                "consumer_api_key": "must-not-be-accepted"
            }))
            .is_err()
        );
    }

    #[test]
    fn plan_and_execute_payloads_are_closed_and_do_not_accept_targets_or_request_bodies() {
        let plan: PlanDiagnosticRequest = serde_json::from_value(serde_json::json!({
            "intent":"PREVIEW",
            "entry_kind":"MODEL_QUICK",
            "model_id":7,
            "provider_credential_id":8
        }))
        .unwrap();
        assert_eq!(plan.model_id, Some(7));
        let advanced: PlanDiagnosticRequest = serde_json::from_value(serde_json::json!({
            "intent":"PREVIEW",
            "entry_kind":"MODEL_ADVANCED",
            "model_id":7,
            "api_case_selections":[
                {"api_id":"chat_completions","case_ids":["CONVERSATION_TEXT_NON_STREAMING"]},
                {"api_id":"embeddings","case_ids":["EMBEDDING_BASIC"]}
            ]
        }))
        .unwrap();
        assert_eq!(advanced.api_case_selections.len(), 2);
        assert!(
            serde_json::from_value::<PlanDiagnosticRequest>(serde_json::json!({
                "intent":"PREVIEW",
                "entry_kind":"MODEL_QUICK",
                "model_id":7,
                "request_body":{"model":"forged"}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<ExecuteDiagnosticRequest>(serde_json::json!({
                "execution_credential":"opaque",
                "credential_id":999
            }))
            .is_err()
        );
    }

    #[test]
    fn unavailable_consumer_identity_uses_the_typed_manager_error() {
        use crate::service::admin::model_diagnostics::DiagnosticApiKeyAvailability;

        for (unavailable, expected) in [
            (
                DiagnosticConsumerIdentityUnavailable::NotConfigured,
                DiagnosticApiKeyAvailability::Unconfigured,
            ),
            (
                DiagnosticConsumerIdentityUnavailable::Missing,
                DiagnosticApiKeyAvailability::Missing,
            ),
            (
                DiagnosticConsumerIdentityUnavailable::Disabled,
                DiagnosticApiKeyAvailability::Disabled,
            ),
            (
                DiagnosticConsumerIdentityUnavailable::Expired,
                DiagnosticApiKeyAvailability::Expired,
            ),
        ] {
            assert!(matches!(
                consumer_identity_error(unavailable.into()),
                ManagerApiError::DiagnosticApiKeyUnavailable { availability }
                    if availability == expected
            ));
        }
    }

    #[test]
    fn manager_model_diagnostics_openapi_is_parseable_and_matches_routes() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-model-diagnostics.openapi.yaml"
        ))
        .expect("manager model diagnostics OpenAPI should parse");
        let paths = document["paths"].as_mapping().unwrap();
        for path in [
            "/api/admin/model-diagnostics/settings",
            "/api/admin/provider/{provider_id}/diagnostics/plan",
            "/api/admin/provider/{provider_id}/diagnostics/execute",
        ] {
            assert!(paths.contains_key(serde_yaml::Value::String(path.to_string())));
        }
    }

    fn diagnostic_request(method: Method, path: &str, body: Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(format!("/api/admin{path}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap()
    }

    async fn send(
        app_state: &Arc<AppState>,
        mut request: Request<Body>,
    ) -> axum::response::Response {
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([192, 0, 2, 10], 31_000))));
        let response = create_application_router(
            Arc::clone(app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(
            !response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
        assert!(
            !response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
        );
        response
    }

    async fn assert_response(
        response: axum::response::Response,
        expected_status: StatusCode,
        expected_code: i64,
    ) -> Value {
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, expected_status, "{body}");
        assert_eq!(body["code"], expected_code, "{body}");
        body
    }

    #[tokio::test]
    async fn diagnostic_routes_require_access_bearer_even_with_a_valid_session_cookie() {
        let database = TestDatabase::new_sqlite_default("model-diagnostic-auth.sqlite").await;
        upgrade_to_user_schema(&database);
        let app_state = create_test_app_state(database).await;
        let tokens = app_state
            .auth()
            .bootstrap_admin("model diagnostic manager password")
            .await
            .unwrap();

        for (method, path) in [
            (Method::GET, "/model-diagnostics/settings"),
            (Method::PUT, "/model-diagnostics/settings"),
            (Method::POST, "/provider/7/diagnostics/plan"),
            (Method::POST, "/provider/7/diagnostics/execute"),
        ] {
            for (name, value, code) in [
                ("x-cyder-auth", "1".to_string(), 1410),
                (
                    "cookie",
                    format!("cyder_session_dev={}", tokens.mediator_token),
                    1410,
                ),
                (
                    "cookie",
                    format!("__Secure-cyder_session={}", tokens.mediator_token),
                    1410,
                ),
                ("authorization", "Bearer invalid".to_string(), 1410),
                (
                    "authorization",
                    format!("Bearer {}", tokens.mediator_token),
                    1410,
                ),
            ] {
                let mut request = diagnostic_request(method.clone(), path, json!({}));
                request.headers_mut().insert(
                    axum::http::HeaderName::from_static(name),
                    value.parse().unwrap(),
                );
                assert_response(
                    send(&app_state, request).await,
                    StatusCode::UNAUTHORIZED,
                    code,
                )
                .await;
            }
            assert_response(
                send(&app_state, diagnostic_request(method, path, json!({}))).await,
                StatusCode::UNAUTHORIZED,
                1410,
            )
            .await;
        }
    }

    #[tokio::test]
    async fn diagnostic_routes_accept_access_bearer_without_auth_browser_headers() {
        let database = TestDatabase::new_sqlite_default("model-diagnostic-bearer.sqlite").await;
        upgrade_to_user_schema(&database);
        let app_state = create_test_app_state(database).await;
        let tokens = app_state
            .auth()
            .bootstrap_admin("model diagnostic manager password")
            .await
            .unwrap();

        // Exercise both a non-browser client and the browser request that originally failed.
        // Missing saved targets and invalid execution credentials must reach domain validation.
        for revision in 0..2 {
            for (method, path, payload, status, code) in [
                (
                    Method::GET,
                    "/model-diagnostics/settings",
                    json!({}),
                    StatusCode::OK,
                    0,
                ),
                (
                    Method::PUT,
                    "/model-diagnostics/settings",
                    json!({"expected_revision": 0, "default_api_key_id": null}),
                    StatusCode::OK,
                    0,
                ),
                (
                    Method::POST,
                    "/provider/7/diagnostics/plan",
                    json!({"intent": "PREVIEW", "entry_kind": "ALL_MODELS"}),
                    StatusCode::NOT_FOUND,
                    1002,
                ),
                (
                    Method::POST,
                    "/provider/7/diagnostics/plan",
                    json!({"intent": "PREPARE", "entry_kind": "ALL_MODELS"}),
                    StatusCode::NOT_FOUND,
                    1002,
                ),
                (
                    Method::POST,
                    "/provider/7/diagnostics/execute",
                    json!({"execution_credential": "invalid"}),
                    StatusCode::CONFLICT,
                    1226,
                ),
            ] {
                let mut request = diagnostic_request(method.clone(), path, payload);
                request.headers_mut().insert(
                    header::AUTHORIZATION,
                    format!("Bearer {}", tokens.access_token).parse().unwrap(),
                );
                if revision == 1 {
                    request
                        .headers_mut()
                        .insert(header::HOST, "manager.example.test:442".parse().unwrap());
                    request.headers_mut().insert(
                        header::ORIGIN,
                        "https://manager.example.test:442".parse().unwrap(),
                    );
                    request
                        .headers_mut()
                        .insert("sec-fetch-site", "same-origin".parse().unwrap());
                }
                let response = assert_response(send(&app_state, request).await, status, code).await;
                if method == Method::PUT {
                    assert_eq!(
                        response["data"]["revision"], 0,
                        "clearing the already-empty selection is a no-op"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn diagnostic_routes_do_not_allow_cross_origin_browser_preflight() {
        let database = TestDatabase::new_sqlite_default("model-diagnostic-cors.sqlite").await;
        upgrade_to_user_schema(&database);
        let app_state = create_test_app_state(database).await;
        for (method, path) in [
            ("PUT", "/model-diagnostics/settings"),
            ("POST", "/provider/7/diagnostics/plan"),
            ("POST", "/provider/7/diagnostics/execute"),
        ] {
            let request = Request::builder()
                .method(Method::OPTIONS)
                .uri(format!("/api/admin{path}"))
                .header(header::ORIGIN, "https://cross-origin.invalid")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, method)
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "authorization,content-type",
                )
                .body(Body::empty())
                .unwrap();
            assert_response(
                send(&app_state, request).await,
                StatusCode::UNAUTHORIZED,
                1410,
            )
            .await;
        }
    }
}

#[cfg(test)]
pub(crate) fn router_for_current_compat_test(
    state: Arc<AppState>,
    manager: ManagerAuthContext,
) -> axum::Router {
    create_model_diagnostics_router()
        .layer(Extension(manager))
        .layer(Extension(crate::service::admin::model::audit_tests::actor(
            cyder_domain::user::UserOperation::DiagnosticsExecute,
        )))
        .with_state(state)
}
