use cyder_database::user_auth::AuthRequestContext;
use cyder_domain::auth::SECRET_GOVERNANCE_REAUTH_TTL_SEC;
use cyder_domain::user::UserRole;
use serde::Serialize;

use super::{AuthService, sessions::UserSessionError};

/// This DTO intentionally contains no verifier, epoch, session ID, or wallet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UserMeView {
    pub user_id: i64,
    pub username: String,
    pub nickname: String,
    pub role: UserRole,
    pub is_enabled: bool,
}

impl From<&AuthRequestContext> for UserMeView {
    fn from(context: &AuthRequestContext) -> Self {
        Self {
            user_id: context.user_id,
            username: context.username.as_str().to_owned(),
            nickname: context.nickname.clone(),
            role: context.role,
            is_enabled: true,
        }
    }
}

/// Task 9 issues this only after administrator secondary verification.
/// The binding prevents using approval from another User, session or epoch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdminReauthEvidence {
    user_id: i64,
    session_id: i64,
    credential_epoch: String,
    scope: AdminReauthScope,
    pub(super) verified_until: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdminReauthScope {
    LogoutAll,
    ChangePassword,
    UserCreate,
    UserPasswordReset,
    TotpManage,
    SecretGovernance,
}

impl AdminReauthEvidence {
    pub(super) fn after_verified_secondary_factor(
        context: &AuthRequestContext,
        scope: AdminReauthScope,
        now: i64,
    ) -> Option<Self> {
        let verified_until = now.checked_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC)?;
        context.role.is_admin().then(|| Self {
            user_id: context.user_id,
            session_id: context.session_id,
            credential_epoch: context.credential_epoch.clone(),
            scope,
            verified_until,
        })
    }

    pub(super) fn matches(
        &self,
        context: &AuthRequestContext,
        scope: AdminReauthScope,
        now: i64,
    ) -> bool {
        context.role.is_admin()
            && self.user_id == context.user_id
            && self.session_id == context.session_id
            && self.credential_epoch == context.credential_epoch
            && self.scope == scope
            && self.verified_until > now
    }
}

impl AuthService {
    pub(crate) async fn consume_admin_approval(
        &self,
        access_token: &str,
        scope: AdminReauthScope,
        ticket: uuid::Uuid,
    ) -> Result<AdminReauthEvidence, UserSessionError> {
        let context = self.authorize_admin(access_token).await?;
        let now = (self.now)();
        let mut approvals = self
            .admin_approvals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        approvals.retain(|_, evidence| evidence.verified_until > now);
        if !approvals
            .get(&ticket)
            .is_some_and(|evidence| evidence.matches(&context, scope, now))
        {
            return Err(UserSessionError::Forbidden);
        }
        approvals.remove(&ticket).ok_or(UserSessionError::Forbidden)
    }

    /// Resolve the role from the current User row for every administrative
    /// request. Neither the URL nor the JWT carries an administrator role.
    pub(crate) async fn authorize_admin(
        &self,
        access_token: &str,
    ) -> Result<AuthRequestContext, UserSessionError> {
        let context = self.validate_access(access_token).await?;
        if context.role.is_admin() {
            Ok(context)
        } else {
            Err(UserSessionError::Forbidden)
        }
    }
}
