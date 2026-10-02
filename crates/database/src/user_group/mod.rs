//! Single-administrator group access repository. Every mutation locks the
//! singleton access-policy row before touching group, member, or User rows.

mod member_options;
mod read;
mod write;
pub use member_options::{GroupUserOption, GroupUserPage};

use cyder_domain::user_group::{
    GroupAction, GroupModelRule, GroupRuleTarget, UserGroup, UserGroupError, UserGroupMember,
    UserGroupState, UserModelAccessPolicy,
};
use diesel::{
    QueryableByName,
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Bool, Nullable, Text},
};
use thiserror::Error;

use crate::error::PersistenceError;

pub struct UserGroupRepository;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupDraft {
    pub name: String,
    pub description: Option<String>,
    pub default_action: GroupAction,
    pub is_enabled: bool,
    pub rules: Vec<GroupModelRule>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GroupPage {
    pub groups: Vec<UserGroupState>,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupAccessSnapshot {
    pub policy: UserModelAccessPolicy,
    pub groups: Vec<UserGroup>,
    pub members: Vec<UserGroupMember>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UserMembership {
    pub user_id: i64,
    pub group_ids: Vec<i64>,
    pub access_revision: i64,
}

#[derive(Debug, Error)]
pub enum UserGroupRepositoryError {
    #[error("invalid group: {0}")]
    InvalidGroup(#[from] UserGroupError),
    #[error("group name already exists")]
    NameConflict,
    #[error("group {0} was not found")]
    GroupNotFound(i64),
    #[error("User {0} was not found")]
    UserNotFound(i64),
    #[error("target {0:?} does not exist")]
    TargetNotFound(GroupRuleTarget),
    #[error("group revision conflict")]
    GroupRevisionConflict,
    #[error("model access revision conflict")]
    AccessRevisionConflict,
    #[error("default group must exist, be enabled, and not be deleted")]
    InvalidDefaultGroup,
    #[error("group repository data is inconsistent")]
    Inconsistent,
    #[error("database operation failed: {0}")]
    Database(#[from] DieselError),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
struct GroupRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    default_action: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    deleted_at: Option<i64>,
}

impl GroupRow {
    fn decode(self) -> Result<UserGroupState, UserGroupRepositoryError> {
        let state = UserGroupState {
            id: self.id,
            name: self.name,
            description: self.description,
            default_action: GroupAction::parse(&self.default_action)
                .map_err(|_| UserGroupRepositoryError::Inconsistent)?,
            is_enabled: self.is_enabled,
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
            deleted_at: self.deleted_at,
        };
        state
            .validate()
            .map_err(|_| UserGroupRepositoryError::Inconsistent)?;
        Ok(state)
    }
}

const GROUP_SELECT: &str = "SELECT id,name,description,default_action,is_enabled,revision,created_at,updated_at,deleted_at FROM user_group";

#[derive(QueryableByName)]
struct RuleRow {
    #[diesel(sql_type = BigInt)]
    group_id: i64,
    #[diesel(sql_type = Text)]
    effect: String,
    #[diesel(sql_type = Text)]
    target_kind: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    provider_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    model_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    logical_model_id: Option<i64>,
}

impl RuleRow {
    fn decode(self) -> Result<GroupModelRule, UserGroupRepositoryError> {
        let target = match (
            self.target_kind.as_str(),
            self.provider_id,
            self.model_id,
            self.logical_model_id,
        ) {
            ("PROVIDER", Some(id), None, None) => GroupRuleTarget::Provider(id),
            ("MODEL", None, Some(id), None) => GroupRuleTarget::Model(id),
            ("LOGICAL_MODEL", None, None, Some(id)) => GroupRuleTarget::LogicalModel(id),
            _ => return Err(UserGroupRepositoryError::Inconsistent),
        };
        GroupModelRule::try_new(
            GroupAction::parse(&self.effect).map_err(|_| UserGroupRepositoryError::Inconsistent)?,
            target,
        )
        .map_err(|_| UserGroupRepositoryError::Inconsistent)
    }
}

#[derive(QueryableByName)]
struct MemberRow {
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = BigInt)]
    group_id: i64,
}

#[derive(QueryableByName)]
struct PolicyRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    default_group_id: Option<i64>,
    #[diesel(sql_type = BigInt)]
    access_revision: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

impl PolicyRow {
    fn decode(self) -> Result<UserModelAccessPolicy, UserGroupRepositoryError> {
        let policy = UserModelAccessPolicy {
            default_group_id: self.default_group_id,
            access_revision: self.access_revision,
            updated_at: self.updated_at,
        };
        policy
            .validate()
            .map_err(|_| UserGroupRepositoryError::Inconsistent)?;
        Ok(policy)
    }
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

fn map_group_insert_error(error: DieselError) -> UserGroupRepositoryError {
    match &error {
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, details)
            if details.constraint_name() == Some("uq_user_group_live_name")
                || details.message().contains("user_group.name") =>
        {
            UserGroupRepositoryError::NameConflict
        }
        _ => UserGroupRepositoryError::Database(error),
    }
}

fn validate_draft(
    id: i64,
    draft: GroupDraft,
    revision: i64,
    created_at: i64,
    updated_at: i64,
) -> Result<UserGroup, UserGroupRepositoryError> {
    Ok(UserGroup::try_new(
        UserGroupState {
            id,
            name: draft.name,
            description: draft.description,
            default_action: draft.default_action,
            is_enabled: draft.is_enabled,
            revision,
            created_at,
            updated_at,
            deleted_at: None,
        },
        draft.rules,
    )?)
}

macro_rules! lock_policy {
    ($conn:expr) => {{
        let changed = diesel_async::RunQueryDsl::execute(
            diesel::sql_query(
                "UPDATE user_model_access_policy SET updated_at=updated_at WHERE id=1",
            ),
            &mut *$conn,
        )
        .await?;
        if changed != 1 {
            return Err(UserGroupRepositoryError::Inconsistent);
        }
    }};
}
pub(crate) use lock_policy;
