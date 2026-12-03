//! Sole-admin User governance routes attached to the management tree.

use crate::service::operation_audit::VerifiedOperationActor;

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::service::admin::user::{SaveUserPlanRequest, UserPlanView};
use crate::{
    service::{
        admin::user::{
            AdjustUserWalletRequest, CreateUserKeyRequest, UpdateUserKeyRequest, UpdateUserRequest,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::{HttpResult, auth::ManagementAuthContext},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateLoginUserRequest {
    username: String,
    nickname: String,
    currency_code: Option<cyder_domain::credit::AccountCurrency>,
    opening_balance_micros: i64,
    approval_ticket: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetLoginUserPasswordRequest {
    expected_credential_revision: i64,
    approval_ticket: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeUserRoleRequest {
    role: cyder_domain::user::UserRole,
    expected_revision: i64,
    expected_credential_revision: i64,
    approval_ticket: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearUserTotpRequest {
    expected_revision: i64,
    expected_credential_revision: i64,
    approval_ticket: String,
}

fn security_error(error: crate::service::auth::UserSecurityMutationError) -> Response {
    use crate::service::auth::UserSecurityMutationError;
    use axum::http::StatusCode;
    use cyder_database::user_auth::UserAuthRepositoryError;
    use serde_json::json;
    let (status, body) = match error {
        UserSecurityMutationError::Authorization(error) => {
            return super::web_auth::session_error(error);
        }
        UserSecurityMutationError::InvalidInput => (
            StatusCode::BAD_REQUEST,
            json!({"code":1540,"symbol":"USER_SECURITY_INVALID_INPUT","msg":"invalid User security command"}),
        ),
        UserSecurityMutationError::Repository(UserAuthRepositoryError::UserRevisionConflict) => (
            StatusCode::CONFLICT,
            json!({"code":1541,"symbol":"USER_SECURITY_REVISION_CONFLICT","conflict_kind":"BUSINESS_REVISION","msg":"User security state changed; refresh the User before a new command"}),
        ),
        UserSecurityMutationError::Repository(
            UserAuthRepositoryError::CredentialRevisionConflict,
        ) => (
            StatusCode::CONFLICT,
            json!({"code":1541,"symbol":"USER_SECURITY_REVISION_CONFLICT","conflict_kind":"CREDENTIAL_REVISION","msg":"User security state changed; refresh the User before a new command"}),
        ),
        UserSecurityMutationError::Repository(UserAuthRepositoryError::AdministratorTarget) => (
            StatusCode::FORBIDDEN,
            json!({"code":1542,"symbol":"USER_SECURITY_ADMIN_TARGET","msg":"administrator target is not permitted"}),
        ),
        UserSecurityMutationError::Repository(UserAuthRepositoryError::NotFound(_)) => (
            StatusCode::NOT_FOUND,
            json!({"code":1543,"symbol":"USER_SECURITY_NOT_FOUND","msg":"User was not found"}),
        ),
        UserSecurityMutationError::CommittedButUnpublished { result } => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":1544,"symbol":"USER_SECURITY_COMMITTED_UNPUBLISHED","msg":"command committed; inspect current state before a new command","committed":true,"result":result}),
        ),
        UserSecurityMutationError::OutcomeUnknown { user_id } => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":1545,"symbol":"USER_SECURITY_OUTCOME_UNKNOWN","msg":"command outcome is unknown; inspect current state before a new command","committed":null,"user_id":user_id}),
        ),
        UserSecurityMutationError::Repository(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":1546,"symbol":"USER_SECURITY_UNAVAILABLE","msg":"User security command unavailable; inspect current state before a new command"}),
        ),
    };
    super::web_auth::no_store((status, Json(body)).into_response())
}

async fn change_user_role(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path(user_id): Path<i64>,
    body: Result<Json<ChangeUserRoleRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let ticket = super::web_auth::parse_uuid(&request.approval_ticket)?;
    let result = state
        .admin()
        .user
        .mutate_user_security(
            &actor,
            &auth.token,
            ticket,
            user_id,
            cyder_domain::user::ExpectedUserRevisions {
                revision: request.expected_revision,
                credential_revision: request.expected_credential_revision,
            },
            crate::service::auth::UserSecurityCommand::ChangeRole(request.role),
        )
        .await
        .map_err(security_error)?;
    Ok(super::web_auth::no_store(
        HttpResult::new(result).into_response(),
    ))
}

async fn clear_user_totp(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path(user_id): Path<i64>,
    body: Result<Json<ClearUserTotpRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let ticket = super::web_auth::parse_uuid(&request.approval_ticket)?;
    let result = state
        .admin()
        .user
        .mutate_user_security(
            &actor,
            &auth.token,
            ticket,
            user_id,
            cyder_domain::user::ExpectedUserRevisions {
                revision: request.expected_revision,
                credential_revision: request.expected_credential_revision,
            },
            crate::service::auth::UserSecurityCommand::ClearTotp,
        )
        .await
        .map_err(security_error)?;
    Ok(super::web_auth::no_store(
        HttpResult::new(result).into_response(),
    ))
}

use super::ManagerApiError;
use super::web_auth::authorize_secret_governance_command;

fn payload<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    input.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}"))).into_response()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserListQuery {
    name: Option<String>,
    key_mask: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedRevision {
    expected_revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetSecretRequest {
    expected_revision: i64,
    api_key: String,
}

async fn user_defaults(State(state): State<Arc<AppState>>) -> Response {
    super::web_auth::no_store(
        HttpResult::new(serde_json::json!({
            "default_currency": state.admin().user.default_currency(),
        }))
        .into_response(),
    )
}

async fn reset_login_user_password(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path(user_id): Path<i64>,
    body: Result<Json<ResetLoginUserPasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let ticket = super::web_auth::parse_uuid(&request.approval_ticket)?;
    state
        .auth()
        .consume_user_approval(
            &auth.token,
            crate::service::auth::UserReauthScope::UserPasswordReset,
            ticket,
        )
        .await
        .map_err(super::web_auth::session_error)?;
    let reset = state
        .admin()
        .user
        .reset_login_user_password(&actor, user_id, request.expected_credential_revision)
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(super::web_auth::no_store(
        HttpResult::new(reset).into_response(),
    ))
}

async fn create_user(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagementAuthContext>,
    body: Result<Json<CreateLoginUserRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let ticket = super::web_auth::parse_uuid(&request.approval_ticket)?;
    state
        .auth()
        .consume_user_approval(
            &auth.token,
            crate::service::auth::UserReauthScope::UserCreate,
            ticket,
        )
        .await
        .map_err(super::web_auth::session_error)?;
    let created = state
        .admin()
        .user
        .create_login_user(
            &actor,
            crate::service::auth::CreateLoginUser {
                username: request.username,
                nickname: request.nickname,
                currency: request.currency_code,
                opening_balance_micros: request.opening_balance_micros,
            },
        )
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(super::web_auth::no_store(
        HttpResult::new(created).into_response(),
    ))
}

async fn list_users(
    State(state): State<Arc<AppState>>,
    Query(query): Query<UserListQuery>,
) -> Result<HttpResult<crate::service::admin::user::UserPage>, ManagerApiError> {
    let search = cyder_database::user::UserSearch {
        name: query.name,
        key_mask: query.key_mask,
        limit: query.limit.unwrap_or(50),
        offset: query.offset.unwrap_or(0),
    };
    Ok(HttpResult::new(
        state.admin().user.search_users(search).await?,
    ))
}

async fn get_user(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
) -> Result<HttpResult<crate::service::admin::user::UserView>, ManagerApiError> {
    Ok(HttpResult::new(state.admin().user.get_user(user_id).await?))
}

async fn update_user(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(user_id): Path<i64>,
    body: Result<Json<UpdateUserRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .update_user_audited(&actor, user_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn get_wallet(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
) -> Result<HttpResult<crate::service::admin::user::UserWalletView>, ManagerApiError> {
    Ok(HttpResult::new(
        state.admin().user.get_user(user_id).await?.wallet,
    ))
}

async fn adjust_wallet(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(user_id): Path<i64>,
    body: Result<Json<AdjustUserWalletRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserWalletAdjustmentView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .adjust_wallet_audited(actor, user_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn get_plan(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
) -> Result<HttpResult<Option<UserPlanView>>, ManagerApiError> {
    Ok(HttpResult::new(state.admin().user.get_plan(user_id).await?))
}

async fn replace_plan(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(user_id): Path<i64>,
    body: Result<Json<SaveUserPlanRequest>, JsonRejection>,
) -> Result<HttpResult<UserPlanView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .save_plan_audited(actor, user_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn disable_plan(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(user_id): Path<i64>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<UserPlanView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .set_plan_enabled_audited(actor, user_id, request.expected_revision, false)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn enable_plan(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(user_id): Path<i64>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<UserPlanView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .set_plan_enabled_audited(actor, user_id, request.expected_revision, true)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn list_keys(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
    Query(query): Query<KeyListQuery>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyPage>, ManagerApiError> {
    Ok(HttpResult::new(
        state
            .admin()
            .user
            .list_keys(
                user_id,
                query.limit.unwrap_or(50),
                query.offset.unwrap_or(0),
            )
            .await?,
    ))
}

async fn issue_key(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path(user_id): Path<i64>,
    body: Result<Json<CreateUserKeyRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .issue_key_audited(actor, user_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn get_key(
    State(state): State<Arc<AppState>>,
    Path((user_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyDetail>, ManagerApiError> {
    Ok(HttpResult::new(
        state.admin().user.get_key_detail(user_id, key_id).await?,
    ))
}

async fn update_key(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<UpdateUserKeyRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyDetail>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .update_key_audited(actor, user_id, key_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn rotate_key(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .rotate_key_audited(actor, user_id, key_id, request.expected_revision)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn set_key_secret(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<SetSecretRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .replace_key_secret_audited(
            actor,
            user_id,
            key_id,
            request.expected_revision,
            request.api_key,
        )
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn reveal_key(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagementAuthContext>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((user_id, key_id)): Path<(i64, i64)>,
) -> Result<Response, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    state
        .admin()
        .user
        .reveal_key_audited(&actor, user_id, key_id)
        .await
        .map(|value| HttpResult::new(value).into_response())
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn revoke_key(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Extension(auth): Extension<ManagementAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<()>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .revoke_key_audited(actor, user_id, key_id, request.expected_revision)
        .await
        .map(|_| HttpResult::new(()))
        .map_err(|error| ManagerApiError::from(error).into_response())
}

pub(super) fn create_user_router() -> StateRouter {
    let router = create_state_router()
        .route("/user/", get(list_users).post(create_user))
        .nest(
            "/user",
            create_state_router()
                .route("/", get(list_users).post(create_user))
                .route("/{user_id}", get(get_user).put(update_user))
                .route("/{user_id}/wallet", get(get_wallet))
                .route("/{user_id}/wallet/adjustments", post(adjust_wallet))
                .route("/{user_id}/plan", get(get_plan).put(replace_plan))
                .route("/{user_id}/plan/disable", post(disable_plan))
                .route("/{user_id}/plan/enable", post(enable_plan))
                .route("/{user_id}/keys", get(list_keys).post(issue_key))
                .route("/{user_id}/keys/{key_id}", get(get_key).put(update_key))
                .route("/{user_id}/keys/{key_id}/rotate", post(rotate_key))
                .route("/{user_id}/keys/{key_id}/secret", post(set_key_secret))
                .route("/{user_id}/keys/{key_id}/reveal", post(reveal_key))
                .route("/{user_id}/keys/{key_id}/revoke", post(revoke_key)),
        );
    let router = router
        .route("/user/{user_id}/role", post(change_user_role))
        .route("/user/{user_id}/totp/clear", post(clear_user_totp))
        .route("/user/defaults", get(user_defaults))
        .route(
            "/user/{user_id}/password/reset",
            post(reset_login_user_password),
        );
    router
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode},
    };
    use tower::ServiceExt;

    #[test]
    fn openapi_examples_parse_and_validate_current_business_contracts() {
        fn example(source: &str, schema: &str) -> serde_json::Value {
            let document: serde_json::Value = serde_yaml::from_str(source).unwrap();
            document["components"]["schemas"][schema]["example"].clone()
        }
        let _: UpdateUserRequest = serde_json::from_value(example(
            include_str!("../../../../docs/openapi/manager-user.openapi.yaml"),
            "UpdateUser",
        ))
        .unwrap();
        let membership: cyder_domain::user_group::MembershipDelta =
            serde_json::from_value(example(
                include_str!("../../../../docs/openapi/manager-user-group.openapi.yaml"),
                "PatchMembers",
            ))
            .unwrap();
        membership.validate().unwrap();
        let schedule: cyder_domain::cost::pricing_schedule::PricingSchedulePayload =
            serde_json::from_value(example(
                include_str!("../../../../docs/openapi/manager-pricing-schedule.openapi.yaml"),
                "SchedulePayload",
            ))
            .unwrap();
        cyder_domain::cost::pricing_schedule::ValidatedPricingSchedule::try_new(schedule).unwrap();
        let card = example(
            include_str!("../../../../docs/openapi/manager-rate-card.openapi.yaml"),
            "CreateRateCardRequest",
        );

        #[derive(serde::Deserialize)]
        struct PricingExample {
            #[serde(deserialize_with = "crate::service::rating_context::wire::deserialize")]
            pricing: cyder_domain::cost::rate_card::PricingPayload,
        }
        let pricing: PricingExample = serde_json::from_value(card.clone()).unwrap();
        cyder_domain::cost::rate_card::ValidatedPricingPayload::try_new(
            serde_json::from_value(card["scene"].clone()).unwrap(),
            serde_json::from_value(card["schedule_id"].clone()).unwrap(),
            pricing.pricing,
        )
        .unwrap();
    }

    #[test]
    fn user_login_openapi_has_defaults_one_time_password_and_revision_reset() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../../docs/openapi/manager-user.openapi.yaml"
        ))
        .unwrap();
        assert!(document["paths"]["/api/admin/user/defaults"]["get"].is_mapping());
        assert!(document["paths"]["/api/admin/user"]["post"].is_mapping());
        assert!(document["paths"]["/api/admin/user/{user_id}/password/reset"]["post"].is_mapping());
        assert!(document["paths"]["/ai/manager/api/user"].is_null());
        assert!(document["components"]["schemas"]["User"]["properties"]["has_password"].is_null());
        assert!(
            document["components"]["schemas"]["CreateUser"]["properties"]["password"].is_null()
        );
    }

    #[test]
    fn user_security_openapi_pins_dual_versions_safe_receipts_and_failure_contract() {
        let document: serde_json::Value = serde_yaml::from_str(include_str!(
            "../../../../docs/openapi/manager-user.openapi.yaml"
        ))
        .unwrap();
        for (path, scope, schema) in [
            (
                "/api/admin/user/{user_id}/role",
                "user_role_change",
                "ChangeUserRoleCommand",
            ),
            (
                "/api/admin/user/{user_id}/totp/clear",
                "user_totp_clear",
                "ClearUserTotpCommand",
            ),
        ] {
            assert_eq!(
                document["paths"][path]["post"]["x-cyder-secret-reauth"],
                scope
            );
            let schema = &document["components"]["schemas"][schema];
            assert_eq!(schema["additionalProperties"], false);
            for required in [
                "expected_revision",
                "expected_credential_revision",
                "approval_ticket",
            ] {
                assert!(
                    schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&required.into())
                );
            }
        }
        let result = &document["components"]["schemas"]["UserSecurityResult"];
        assert_eq!(result["additionalProperties"], false);
        assert_eq!(
            result["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            [
                "user_id",
                "role",
                "changed",
                "revision",
                "credential_revision",
                "revoked_sessions"
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(
            result["properties"]["role"]["enum"],
            serde_json::json!(["manager", "user"])
        );
        for (code, status) in [
            (1540, 400),
            (1541, 409),
            (1542, 403),
            (1543, 404),
            (1544, 503),
            (1545, 503),
            (1546, 503),
        ] {
            assert_eq!(
                document["x-cyder-security-command-errors"][code.to_string()]["status"],
                status
            );
        }
        assert_eq!(
            document["x-cyder-security-command-errors"]["1544"]["committed"],
            true
        );
        assert!(document["x-cyder-security-command-errors"]["1545"]["committed"].is_null());
    }

    #[tokio::test]
    async fn user_foundation_candidate_routes_have_no_user_delete_and_reject_invalid_secret_context()
     {
        let database = cyder_database::TestDatabase::new_sqlite_default(
            "user-foundation-controller-routes.sqlite",
        )
        .await;
        let state = crate::service::app_state::create_test_app_state(database.clone()).await;
        let router = create_user_router().with_state(Arc::clone(&state));
        let delete = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/user/7")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(delete.status(), StatusCode::METHOD_NOT_ALLOWED);
        let mut reveal = Request::builder()
            .method(Method::POST)
            .uri("/user/7/keys/8/reveal")
            .body(Body::empty())
            .unwrap();
        reveal.extensions_mut().insert(ManagementAuthContext {
            user_id: 1,
            role: cyder_domain::user::UserRole::Admin,

            token: "invalid".into(),
            secret_governance_approved: false,
        });
        reveal.extensions_mut().insert(
            VerifiedOperationActor::from_test_context(
                &cyder_database::user_auth::AuthRequestContext {
                    user_id: 7,
                    username: cyder_domain::user::Username::parse("controller_fixture").unwrap(),
                    nickname: String::new(),
                    role: cyder_domain::user::UserRole::Admin,
                    session_id: 1,
                    credential_epoch: uuid::Uuid::nil().to_string(),
                },
                cyder_domain::user::UserOperation::UserManagement,
            )
            .unwrap(),
        );
        let response = router.oneshot(reveal).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        state.evidence_writer().close_and_drain().await;
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn key_detail_requires_its_user_and_closes_the_owner_lookup() {
        use cyder_domain::credit::AccountCurrency;

        let temp_dir = tempfile::tempdir().unwrap();
        let db_url = temp_dir
            .path()
            .join("user-key-detail.sqlite")
            .to_string_lossy()
            .into_owned();
        drop(
            cyder_database::startup::StartupDatabaseConnection::establish_for_test(
                &db_url,
                std::time::Duration::from_secs(5),
            )
            .unwrap(),
        );
        let database = cyder_database::TestDatabase::from_existing_sqlite(
            temp_dir,
            db_url,
            5,
            cyder_database::DatabaseIoConfig::default(),
        )
        .await;
        let state = crate::service::app_state::create_test_app_state(database.clone()).await;
        let user = state
            .auth()
            .create_user(crate::service::auth::CreateLoginUser {
                username: "linked_owner".into(),
                nickname: "Linked Owner".into(),
                currency: Some(AccountCurrency::Cny),
                opening_balance_micros: 0,
            })
            .await
            .unwrap();
        let issued = state
            .admin()
            .user
            .issue_key(
                user.user_id,
                CreateUserKeyRequest {
                    name: "linked-key".into(),
                    description: None,
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        let router = create_user_router().with_state(Arc::clone(&state));
        let mounted = create_state_router()
            .nest("/api/admin", create_user_router())
            .with_state(Arc::clone(&state));
        for path in [
            "/api/admin/user?limit=20&offset=0",
            "/api/admin/user/?limit=20&offset=0",
        ] {
            let response = mounted
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        let detail = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/user/{}/keys/{}", user.user_id, issued.key.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(detail.status(), StatusCode::OK);
        let body = axum::body::to_bytes(detail.into_body(), 4096)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["data"]["key"]["id"], issued.key.id);
        assert_eq!(body["data"]["key"]["user_id"], user.user_id);
        for path in [
            format!("/user/{}/keys/{}", user.user_id + 1000, issued.key.id),
            format!("/user/keys/{}/owner", issued.key.id),
            "/user/keys/999999999/owner".into(),
        ] {
            let response = router
                .clone()
                .oneshot(Request::builder().uri(&path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
        state.evidence_writer().close_and_drain().await;
        database.runtime().close_and_drain().await;
    }
}
