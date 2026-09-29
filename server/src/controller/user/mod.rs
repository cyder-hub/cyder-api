//! Manager-only User routes attached to the authenticated Manager tree.

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    service::{
        admin::user::{
            AdjustUserWalletRequest, CreateUserKeyRequest, CreateUserRequest, UpdateUserKeyRequest,
            UpdateUserRequest,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::{HttpResult, auth::ManagerAuthContext},
};
use cyder_domain::credit::CreditReplenishmentPlanPayload;

#[cfg(not(test))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateLoginUserRequest {
    username: String,
    nickname: String,
    currency_code: Option<cyder_domain::credit::AccountCurrency>,
    opening_balance_micros: i64,
    approval_ticket: String,
}

#[cfg(not(test))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetLoginUserPasswordRequest {
    expected_credential_revision: i64,
    approval_ticket: String,
}

use super::{ManagerApiError, auth::authorize_secret_governance_command};

fn payload<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    input.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}"))).into_response()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserListQuery {
    name: Option<String>,
    key_prefix: Option<String>,
    key_last4: Option<String>,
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
struct PlanWriteRequest {
    expected_revision: i64,
    plan: CreditReplenishmentPlanPayload,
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

#[cfg(test)]
async fn create_user(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    body: Result<Json<CreateUserRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserView>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .create_user(request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

#[cfg(not(test))]
async fn user_defaults(State(state): State<Arc<AppState>>) -> Response {
    super::web_auth::no_store(
        HttpResult::new(serde_json::json!({
            "default_currency": state.admin().user.default_currency(),
        }))
        .into_response(),
    )
}

#[cfg(not(test))]
async fn reset_login_user_password(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    Path(user_id): Path<i64>,
    body: Result<Json<ResetLoginUserPasswordRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let ticket = super::web_auth::parse_uuid(&request.approval_ticket)?;
    state
        .auth()
        .consume_admin_approval(
            &auth.token,
            crate::service::auth::AdminReauthScope::UserPasswordReset,
            ticket,
        )
        .await
        .map_err(super::web_auth::session_error)?;
    let reset = state
        .admin()
        .user
        .reset_login_user_password(user_id, request.expected_credential_revision)
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(super::web_auth::no_store(
        HttpResult::new(reset).into_response(),
    ))
}

#[cfg(not(test))]
async fn create_user(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    body: Result<Json<CreateLoginUserRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let ticket = super::web_auth::parse_uuid(&request.approval_ticket)?;
    state
        .auth()
        .consume_admin_approval(
            &auth.token,
            crate::service::auth::AdminReauthScope::UserCreate,
            ticket,
        )
        .await
        .map_err(super::web_auth::session_error)?;
    let created = state
        .admin()
        .user
        .create_login_user(crate::service::auth::CreateLoginUser {
            username: request.username,
            nickname: request.nickname,
            currency: request.currency_code,
            opening_balance_micros: request.opening_balance_micros,
        })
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
        key_prefix: query.key_prefix,
        key_last4: query.key_last4,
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
    Path(user_id): Path<i64>,
    body: Result<Json<UpdateUserRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .update_user(user_id, request)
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
    Path(user_id): Path<i64>,
    body: Result<Json<AdjustUserWalletRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserWalletAdjustmentView>, Response> {
    let request = payload(body)?;
    state
        .admin()
        .user
        .adjust_wallet(user_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn get_plan(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
) -> Result<
    HttpResult<Option<crate::service::admin::credit_account::CreditReplenishmentPlanView>>,
    ManagerApiError,
> {
    Ok(HttpResult::new(state.admin().user.get_plan(user_id).await?))
}

async fn replace_plan(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
    body: Result<Json<PlanWriteRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::credit_account::CreditReplenishmentPlanView>, Response>
{
    let request = payload(body)?;
    state
        .admin()
        .user
        .replace_plan(user_id, request.expected_revision, request.plan)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn disable_plan(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::credit_account::CreditReplenishmentPlanView>, Response>
{
    let request = payload(body)?;
    state
        .admin()
        .user
        .disable_plan(user_id, request.expected_revision)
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
    Extension(auth): Extension<ManagerAuthContext>,
    Path(user_id): Path<i64>,
    body: Result<Json<CreateUserKeyRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .issue_key(user_id, request)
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

async fn get_key_owner(
    State(state): State<Arc<AppState>>,
    Path(key_id): Path<i64>,
) -> Result<HttpResult<i64>, ManagerApiError> {
    Ok(HttpResult::new(
        state.admin().user.get_key_owner(key_id).await?,
    ))
}

async fn update_key(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<UpdateUserKeyRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyDetail>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .update_key(user_id, key_id, request)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn rotate_key(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .rotate_key(user_id, key_id, request.expected_revision)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn set_key_secret(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<SetSecretRequest>, JsonRejection>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .replace_key_secret(user_id, key_id, request.expected_revision, request.api_key)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn reveal_key(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<crate::service::admin::user::UserKeyIssued>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    state
        .admin()
        .user
        .reveal_key(user_id, key_id)
        .await
        .map(HttpResult::new)
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn revoke_key(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<ManagerAuthContext>,
    Path((user_id, key_id)): Path<(i64, i64)>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<HttpResult<()>, Response> {
    authorize_secret_governance_command(&state, &auth)?;
    let request = payload(body)?;
    state
        .admin()
        .user
        .revoke_key(user_id, key_id, request.expected_revision)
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
                .route("/keys/{key_id}/owner", get(get_key_owner))
                .route("/{user_id}", get(get_user).put(update_user))
                .route("/{user_id}/wallet", get(get_wallet))
                .route("/{user_id}/wallet/adjustments", post(adjust_wallet))
                .route("/{user_id}/plan", get(get_plan).put(replace_plan))
                .route("/{user_id}/plan/disable", post(disable_plan))
                .route("/{user_id}/keys", get(list_keys).post(issue_key))
                .route("/{user_id}/keys/{key_id}", get(get_key).put(update_key))
                .route("/{user_id}/keys/{key_id}/rotate", post(rotate_key))
                .route("/{user_id}/keys/{key_id}/secret", post(set_key_secret))
                .route("/{user_id}/keys/{key_id}/reveal", post(reveal_key))
                .route("/{user_id}/keys/{key_id}/revoke", post(revoke_key)),
        );
    #[cfg(not(test))]
    let router = router.route("/user/defaults", get(user_defaults)).route(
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
    fn user_login_openapi_has_defaults_one_time_password_and_revision_reset() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../../docs/openapi/manager-user.openapi.yaml"
        ))
        .unwrap();
        assert!(document["paths"]["/api/admin/user/defaults"]["get"].is_mapping());
        assert!(document["paths"]["/api/admin/user"]["post"].is_mapping());
        assert!(document["paths"]["/api/admin/user/{user_id}/password/reset"]["post"].is_mapping());
        assert!(document["paths"]["/ai/manager/api/user"].is_null());
        assert!(
            document["components"]["schemas"]["User"]["properties"]["has_password"].is_mapping()
        );
        assert!(
            document["components"]["schemas"]["CreateUser"]["properties"]["password"].is_null()
        );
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
        reveal.extensions_mut().insert(ManagerAuthContext {
            manager_id: 1,
            manager_subject: "manager".into(),
            login_instance_id: 1,
            access_jti: "fixture".into(),
            session_version: 1,
            issued_at: 1,
            expires_at: i64::MAX,
            credential_epoch: uuid::Uuid::nil(),
            token: "invalid".into(),
            secret_governance_approved: false,
        });
        let response = router.oneshot(reveal).await.unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        state.evidence_writer().close_and_drain().await;
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn legacy_key_owner_resolves_the_user_without_exposing_a_global_key_list() {
        use cyder_domain::credit::AccountCurrency;
        use cyder_domain::enums::Action;

        let temp_dir = tempfile::tempdir().unwrap();
        let db_url = temp_dir
            .path()
            .join("user-foundation-controller-key-owner.sqlite")
            .to_string_lossy()
            .into_owned();
        drop(
            cyder_database::startup::StartupDatabaseConnection::establish(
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
                    default_action: Action::Allow,
                    is_enabled: true,
                    expires_at: None,
                    acl_rules: vec![],
                },
            )
            .await
            .unwrap();
        let router = create_user_router().with_state(Arc::clone(&state));
        let mounted = create_state_router()
            .nest("/ai/manager/api", create_user_router())
            .with_state(Arc::clone(&state));
        for path in [
            "/ai/manager/api/user?limit=20&offset=0",
            "/ai/manager/api/user/?limit=20&offset=0",
        ] {
            let response = mounted
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        let owner = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/user/keys/{}/owner", issued.key.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(owner.status(), StatusCode::OK);
        let body = axum::body::to_bytes(owner.into_body(), 1024).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains(&format!("\"data\":{}", user.user_id)));
        let missing = router
            .oneshot(
                Request::builder()
                    .uri("/user/keys/999999999/owner")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        state.evidence_writer().close_and_drain().await;
        database.runtime().close_and_drain().await;
    }
}
