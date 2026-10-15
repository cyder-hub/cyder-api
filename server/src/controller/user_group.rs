//! Fixed admin/manager group model access controls.

use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    response::{IntoResponse, Response},
    routing::get,
};
use cyder_database::user_group::GroupDraft;
use cyder_domain::user_group::{GroupAction, GroupModelRule};
use serde::Deserialize;

use crate::{
    service::app_state::{AppState, StateRouter, create_state_router},
    utils::HttpResult,
};

use super::ManagerApiError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateGroupRequest {
    name: String,
    description: Option<String>,
    default_action: Option<GroupAction>,
    is_enabled: Option<bool>,
    #[serde(default)]
    rules: Vec<GroupModelRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateGroupRequest {
    expected_revision: i64,
    name: String,
    description: Option<String>,
    default_action: GroupAction,
    is_enabled: bool,
    rules: Vec<GroupModelRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedRevision {
    expected_revision: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultGroupRequest {
    expected_revision: i64,
    group_id: Option<i64>,
}

fn payload<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    input.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}"))).into_response()
    })
}

fn response<T: serde::Serialize>(value: T) -> Response {
    super::web_auth::no_store(HttpResult::new(value).into_response())
}

fn error(error: impl Into<ManagerApiError>) -> Response {
    error.into().into_response()
}

async fn list_groups(
    State(state): State<Arc<AppState>>,
    Query(query): Query<GroupListQuery>,
) -> Result<Response, Response> {
    let page = state
        .user_group_admin()
        .list(query.limit.unwrap_or(25), query.offset.unwrap_or(0))
        .await
        .map_err(error)?;
    Ok(response(page))
}

async fn create_group(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    body: Result<Json<CreateGroupRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let group = state
        .user_group_admin()
        .create_audited(
            &actor,
            GroupDraft {
                name: request.name,
                description: request.description,
                default_action: request.default_action.unwrap_or(GroupAction::Deny),
                is_enabled: request.is_enabled.unwrap_or(true),
                rules: request.rules,
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .map_err(error)?;
    Ok(response(group))
}

async fn member_options(
    State(state): State<Arc<AppState>>,
    Query(query): Query<GroupListQuery>,
) -> Result<Response, Response> {
    Ok(response(
        state
            .user_group_admin()
            .member_options(query.limit.unwrap_or(20), query.offset.unwrap_or(0))
            .await
            .map_err(error)?,
    ))
}

async fn get_group(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<i64>,
) -> Result<Response, Response> {
    Ok(response(
        state
            .user_group_admin()
            .get(group_id)
            .await
            .map_err(error)?,
    ))
}

async fn update_group(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<i64>,
    body: Result<Json<UpdateGroupRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let group = state
        .user_group_admin()
        .update_audited(
            &actor,
            group_id,
            request.expected_revision,
            GroupDraft {
                name: request.name,
                description: request.description,
                default_action: request.default_action,
                is_enabled: request.is_enabled,
                rules: request.rules,
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .map_err(error)?;
    Ok(response(group))
}

async fn delete_group(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<i64>,
    body: Result<Json<ExpectedRevision>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let deleted = state
        .user_group_admin()
        .delete_audited(
            &actor,
            group_id,
            request.expected_revision,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .map_err(error)?;
    Ok(response(deleted))
}

async fn get_default(State(state): State<Arc<AppState>>) -> Result<Response, Response> {
    Ok(response(
        state
            .user_group_admin()
            .get_default()
            .await
            .map_err(error)?,
    ))
}

async fn set_default(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    body: Result<Json<DefaultGroupRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let policy = state
        .user_group_admin()
        .set_default_audited(
            &actor,
            request.expected_revision,
            request.group_id,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .map_err(error)?;
    Ok(response(policy))
}

async fn get_membership(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
) -> Result<Response, Response> {
    Ok(response(
        state
            .user_group_admin()
            .membership(user_id)
            .await
            .map_err(error)?,
    ))
}

async fn patch_members(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<i64>,
    body: Result<Json<cyder_domain::user_group::MembershipDelta>, JsonRejection>,
) -> Result<Response, Response> {
    let request = payload(body)?;
    let membership = state
        .user_group_admin()
        .patch_members_audited(
            &actor,
            user_id,
            request,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .map_err(error)?;
    Ok(response(membership))
}

pub(super) fn create_user_group_router() -> StateRouter {
    create_state_router()
        .route("/user-groups", get(list_groups).post(create_group))
        .route("/user-groups/default", get(get_default).put(set_default))
        .route("/user-groups/users", get(member_options))
        .route(
            "/user-groups/{group_id}",
            get(get_group).put(update_group).delete(delete_group),
        )
        .route(
            "/user/{user_id}/groups",
            get(get_membership).patch(patch_members),
        )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod phase1_settings {
    use super::*;
    #[test]
    fn membership_request_accepts_only_incremental_fields() {
        use cyder_domain::user_group::MembershipDelta;
        let command: MembershipDelta = serde_json::from_value(
            serde_json::json!({"add_group_ids":[1,1],"remove_group_ids":[2]}),
        )
        .unwrap();
        assert!(command.validate().is_ok());
        for value in [
            serde_json::json!({"group_ids":[1],"expected_access_revision":7}),
            serde_json::json!({"add_group_ids":[1],"remove_group_ids":[],"access_state_id":"x"}),
        ] {
            assert!(serde_json::from_value::<MembershipDelta>(value).is_err());
        }
    }
    #[test]
    fn default_group_request_requires_its_own_revision() {
        let request: DefaultGroupRequest =
            serde_json::from_value(serde_json::json!({"expected_revision":7,"group_id":42}))
                .unwrap();
        assert_eq!(request.expected_revision, 7);
        assert_eq!(request.group_id, Some(42));
        assert!(
            serde_json::from_value::<DefaultGroupRequest>(
                serde_json::json!({"expected_access_revision":7,"group_id":42})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<DefaultGroupRequest>(
                serde_json::json!({"expected_revision":7,"group_id":42,"setting_key":"arbitrary"})
            )
            .is_err()
        );
    }
}
