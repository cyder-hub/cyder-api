//! Shared User identity and downstream governance. Login credential state is
//! kept in `auth`, outside the business User DTO.

use std::{fmt, str::FromStr, time::Duration};

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use thiserror::Error;

mod authorization;
mod role_change;

pub use authorization::{UserOperation, UserReauthScope};
pub use role_change::{ExpectedUserRevisions, UserRoleChangePlan};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UserRole {
    Admin,
    Manager,
    User,
}

impl UserRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Manager => "manager",
            Self::User => "user",
        }
    }

    pub const fn is_admin(self) -> bool {
        matches!(self, Self::Admin)
    }

    pub const fn can_enter_management(self) -> bool {
        matches!(self, Self::Admin | Self::Manager)
    }
}

impl FromStr for UserRole {
    type Err = UserError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "admin" => Ok(Self::Admin),
            "manager" => Ok(Self::Manager),
            "user" => Ok(Self::User),
            _ => Err(UserError::InvalidRole),
        }
    }
}

impl<'de> Deserialize<'de> for UserRole {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_str(&String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Username(String);

impl Username {
    pub fn parse(value: impl Into<String>) -> Result<Self, UserError> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 64
            || !value.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
            })
        {
            return Err(UserError::InvalidUsername);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Username {
    type Err = UserError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl fmt::Display for Username {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl<'de> Deserialize<'de> for Username {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UserIdentity {
    user_id: i64,
    username: Username,
}

impl UserIdentity {
    pub fn try_new(user_id: i64, username: impl Into<String>) -> Result<Self, UserError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId);
        }
        Ok(Self {
            user_id,
            username: Username::parse(username)?,
        })
    }

    pub const fn user_id(&self) -> i64 {
        self.user_id
    }

    pub fn username(&self) -> &Username {
        &self.username
    }
}

impl<'de> Deserialize<'de> for UserIdentity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            user_id: i64,
            username: String,
        }
        let value = Wire::deserialize(deserializer)?;
        Self::try_new(value.user_id, value.username).map_err(D::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UserGovernancePolicy {
    user_id: i64,
    rate_limit_rpm: Option<i32>,
    max_concurrent_requests: Option<i32>,
}

impl UserGovernancePolicy {
    pub fn try_new(
        user_id: i64,
        rate_limit_rpm: Option<i32>,
        max_concurrent_requests: Option<i32>,
    ) -> Result<Self, UserError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId);
        }
        if rate_limit_rpm.is_some_and(|limit| limit <= 0) {
            return Err(UserError::InvalidRpm);
        }
        if max_concurrent_requests.is_some_and(|limit| limit <= 0) {
            return Err(UserError::InvalidConcurrency);
        }
        Ok(Self {
            user_id,
            rate_limit_rpm,
            max_concurrent_requests,
        })
    }

    pub const fn user_id(self) -> i64 {
        self.user_id
    }

    pub const fn rate_limit_rpm(self) -> Option<i32> {
        self.rate_limit_rpm
    }

    pub const fn max_concurrent_requests(self) -> Option<i32> {
        self.max_concurrent_requests
    }
}

impl<'de> Deserialize<'de> for UserGovernancePolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            user_id: i64,
            rate_limit_rpm: Option<i32>,
            max_concurrent_requests: Option<i32>,
        }
        let value = Wire::deserialize(deserializer)?;
        Self::try_new(
            value.user_id,
            value.rate_limit_rpm,
            value.max_concurrent_requests,
        )
        .map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRoot {
    id: i64,
    username: Username,
    role: UserRole,
    nickname: String,
    is_enabled: bool,
    governance: UserGovernancePolicy,
    revision: i64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRootState {
    pub id: i64,
    pub username: String,
    pub role: UserRole,
    pub nickname: String,
    pub is_enabled: bool,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserUpdateDraft {
    pub nickname: String,
    pub is_enabled: bool,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserMutationPlan {
    Noop,
    Update {
        expected_revision: i64,
        next: UserRoot,
        reenabled: bool,
    },
}

impl UserRoot {
    pub fn create(
        id: i64,
        username: impl Into<String>,
        nickname: impl Into<String>,
        now: i64,
    ) -> Result<Self, UserError> {
        Self::from_state(UserRootState {
            id,
            username: username.into(),
            role: UserRole::User,
            nickname: nickname.into(),
            is_enabled: true,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            revision: 0,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn create_admin_for_bootstrap(
        id: i64,
        nickname: impl Into<String>,
        now: i64,
    ) -> Result<Self, UserError> {
        Self::from_state(UserRootState {
            id,
            username: "admin".into(),
            role: UserRole::Admin,
            nickname: nickname.into(),
            is_enabled: true,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            revision: 0,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn from_migrated_admin_state(state: UserRootState) -> Result<Self, UserError> {
        if state.role != UserRole::Admin || state.username != "admin" {
            return Err(UserError::InvalidRole);
        }
        Self::from_state(state)
    }

    pub fn from_state(state: UserRootState) -> Result<Self, UserError> {
        let identity = UserIdentity::try_new(state.id, state.username)?;
        validate_nickname(&state.nickname)?;
        let governance = UserGovernancePolicy::try_new(
            state.id,
            state.rate_limit_rpm,
            state.max_concurrent_requests,
        )?;
        if state.revision < 0 || state.created_at < 0 || state.updated_at < state.created_at {
            return Err(UserError::InvalidState);
        }
        if state.role.is_admin() && !state.is_enabled {
            return Err(UserError::AdminCannotBeDisabled);
        }
        Ok(Self {
            id: state.id,
            username: identity.username,
            role: state.role,
            nickname: state.nickname,
            is_enabled: state.is_enabled,
            governance,
            revision: state.revision,
            created_at: state.created_at,
            updated_at: state.updated_at,
        })
    }

    pub fn state(&self) -> UserRootState {
        UserRootState {
            id: self.id,
            username: self.username.as_str().to_owned(),
            role: self.role,
            nickname: self.nickname.clone(),
            is_enabled: self.is_enabled,
            rate_limit_rpm: self.governance.rate_limit_rpm,
            max_concurrent_requests: self.governance.max_concurrent_requests,
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    pub fn identity(&self) -> UserIdentity {
        UserIdentity {
            user_id: self.id,
            username: self.username.clone(),
        }
    }

    pub const fn id(&self) -> i64 {
        self.id
    }

    pub const fn role(&self) -> UserRole {
        self.role
    }

    pub fn nickname(&self) -> &str {
        &self.nickname
    }

    pub const fn is_enabled(&self) -> bool {
        self.is_enabled
    }

    pub const fn revision(&self) -> i64 {
        self.revision
    }

    pub const fn governance(&self) -> UserGovernancePolicy {
        self.governance
    }

    pub fn assert_identity(&self, user_id: i64, username: &str) -> Result<(), UserError> {
        if self.id != user_id || self.username.as_str() != username {
            Err(UserError::IdentityImmutable)
        } else {
            Ok(())
        }
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserMutationPlan, UserError> {
        if expected_revision != self.revision {
            return Err(UserError::RevisionConflict);
        }
        if now < self.updated_at {
            return Err(UserError::InvalidState);
        }
        if self.role.is_admin() && !draft.is_enabled {
            return Err(UserError::AdminCannotBeDisabled);
        }
        validate_nickname(&draft.nickname)?;
        let governance = UserGovernancePolicy::try_new(
            self.id,
            draft.rate_limit_rpm,
            draft.max_concurrent_requests,
        )?;
        if self.nickname == draft.nickname
            && self.is_enabled == draft.is_enabled
            && self.governance == governance
        {
            return Ok(UserMutationPlan::Noop);
        }
        let revision = self.revision.checked_add(1).ok_or(UserError::Overflow)?;
        Ok(UserMutationPlan::Update {
            expected_revision,
            next: Self {
                id: self.id,
                username: self.username.clone(),
                role: self.role,
                nickname: draft.nickname,
                is_enabled: draft.is_enabled,
                governance,
                revision,
                created_at: self.created_at,
                updated_at: now,
            },
            reenabled: !self.is_enabled && draft.is_enabled,
        })
    }

    pub fn validate_plan(&self, plan: &UserMutationPlan) -> Result<(), UserError> {
        match plan {
            UserMutationPlan::Noop => Ok(()),
            UserMutationPlan::Update {
                expected_revision,
                next,
                ..
            } => {
                self.assert_identity(next.id, next.username.as_str())?;
                if self.role != next.role {
                    return Err(UserError::RoleImmutable);
                }
                let expected = self.plan_update(
                    *expected_revision,
                    next.updated_at,
                    UserUpdateDraft {
                        nickname: next.nickname.clone(),
                        is_enabled: next.is_enabled,
                        rate_limit_rpm: next.governance.rate_limit_rpm,
                        max_concurrent_requests: next.governance.max_concurrent_requests,
                    },
                )?;
                if &expected == plan {
                    Ok(())
                } else {
                    Err(UserError::InvalidState)
                }
            }
        }
    }
}

fn validate_nickname(value: &str) -> Result<(), UserError> {
    if value.trim().is_empty() {
        Err(UserError::InvalidNickname)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UserKeyOwnership {
    user_id: i64,
    api_key_id: i64,
}

impl UserKeyOwnership {
    pub fn try_new(user_id: i64, api_key_id: i64) -> Result<Self, UserError> {
        if user_id <= 0 || api_key_id <= 0 {
            return Err(UserError::InvalidId);
        }
        Ok(Self {
            user_id,
            api_key_id,
        })
    }

    pub const fn user_id(self) -> i64 {
        self.user_id
    }

    pub const fn api_key_id(self) -> i64 {
        self.api_key_id
    }

    pub fn assert_owner(self, user_id: i64) -> Result<(), UserError> {
        if self.user_id == user_id {
            Ok(())
        } else {
            Err(UserError::OwnerMismatch)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRequestLease {
    user_id: i64,
    lease_id: String,
}

impl UserRequestLease {
    pub fn try_new(user_id: i64, lease_id: impl Into<String>) -> Result<Self, UserError> {
        let lease_id = lease_id.into();
        if user_id <= 0 {
            return Err(UserError::InvalidId);
        }
        if lease_id.is_empty() {
            return Err(UserError::InvalidState);
        }
        Ok(Self { user_id, lease_id })
    }

    pub const fn user_id(&self) -> i64 {
        self.user_id
    }

    pub fn lease_id(&self) -> &str {
        &self.lease_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserGovernanceAdmissionError {
    Disabled,
    PolicyStale {
        expected_revision: i64,
        cached_revision: Option<i64>,
    },
    RateLimited {
        limit: i32,
        current: u32,
        retry_after: Duration,
    },
    ConcurrencyLimited {
        limit: i32,
        current: u32,
    },
    Internal(String),
}

impl UserGovernanceAdmissionError {
    pub const fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after, .. } => Some(*retry_after),
            Self::Disabled
            | Self::PolicyStale { .. }
            | Self::ConcurrencyLimited { .. }
            | Self::Internal(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum UserError {
    #[error("User ID is invalid")]
    InvalidId,
    #[error("username must match [a-z0-9_-]{{1,64}} exactly")]
    InvalidUsername,
    #[error("User role must be admin, manager or user")]
    InvalidRole,
    #[error("the sole administrator cannot be disabled")]
    AdminCannotBeDisabled,
    #[error("User role cannot be changed")]
    RoleImmutable,
    #[error("the sole administrator cannot be a role-change target")]
    AdministratorTarget,
    #[error("User credential revision conflict")]
    CredentialRevisionConflict,
    #[error("nickname must contain non-whitespace text")]
    InvalidNickname,
    #[error("User RPM limit must be a positive integer")]
    InvalidRpm,
    #[error("User concurrency limit must be a positive integer")]
    InvalidConcurrency,
    #[error("User state or timestamp is invalid")]
    InvalidState,
    #[error("User revision conflict")]
    RevisionConflict,
    #[error("User revision overflow")]
    Overflow,
    #[error("User identity cannot be changed")]
    IdentityImmutable,
    #[error("API Key belongs to another User")]
    OwnerMismatch,
}

#[cfg(test)]
mod tests;
