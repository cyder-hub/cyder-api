use cyder_database::user_auth::AuthRequestContext;
use cyder_domain::auth::SECRET_GOVERNANCE_REAUTH_TTL_SEC;
pub(crate) use cyder_domain::user::UserReauthScope;
use cyder_domain::user::{UserOperation, UserRole};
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

/// Issued only after secondary verification for the requested fixed scope.
/// The binding prevents using approval from another User, session or epoch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UserReauthEvidence {
    user_id: i64,
    role: UserRole,
    session_id: i64,
    credential_epoch: String,
    scope: UserReauthScope,
    pub(super) verified_until: i64,
}

impl UserReauthEvidence {
    pub(super) fn after_verified_secondary_factor(
        context: &AuthRequestContext,
        scope: UserReauthScope,
        now: i64,
    ) -> Option<Self> {
        let verified_until = now.checked_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC)?;
        context.role.allows(scope.operation()).then(|| Self {
            user_id: context.user_id,
            role: context.role,
            session_id: context.session_id,
            credential_epoch: context.credential_epoch.clone(),
            scope,
            verified_until,
        })
    }

    pub(super) fn matches(
        &self,
        context: &AuthRequestContext,
        scope: UserReauthScope,
        now: i64,
    ) -> bool {
        context.role.allows(scope.operation())
            && self.role == context.role
            && self.user_id == context.user_id
            && self.session_id == context.session_id
            && self.credential_epoch == context.credential_epoch
            && self.scope == scope
            && self.verified_until > now
    }
}

impl AuthService {
    #[cfg(feature = "test-support")]
    pub(crate) fn expire_approval_for_test(&self, ticket: uuid::Uuid) {
        let mut approvals = self.reauth_approvals.lock().unwrap();
        let evidence = approvals
            .get_mut(&ticket)
            .expect("test approval must exist");
        evidence.verified_until = (self.now)() - 1;
    }

    pub(crate) async fn authorize_operation_actor(
        &self,
        access_token: &str,
        operation: UserOperation,
    ) -> Result<
        (
            AuthRequestContext,
            crate::service::operation_audit::VerifiedOperationActor,
        ),
        UserSessionError,
    > {
        self.authorize_audited_operation_actor(access_token, operation, None)
            .await
    }
    pub(crate) async fn authorize_audited_operation_actor(
        &self,
        access_token: &str,
        operation: UserOperation,
        descriptor: Option<(cyder_domain::operation_audit::OperationKind, Option<i64>)>,
    ) -> Result<
        (
            AuthRequestContext,
            crate::service::operation_audit::VerifiedOperationActor,
        ),
        UserSessionError,
    > {
        let context = self.validate_access(access_token).await?;
        if !context.role.allows(operation) {
            if context.role != UserRole::User {
                if let Some((kind, requested_id)) = descriptor {
                    let identity = cyder_domain::user::UserIdentity::try_new(
                        context.user_id,
                        context.username.as_str(),
                    )
                    .map_err(|_| UserSessionError::Unavailable)?;
                    let actor =
                        cyder_domain::operation_audit::OperationActor::from_verified_identity(
                            identity,
                            context.role,
                        )
                        .map_err(|_| UserSessionError::Unavailable)?;
                    self.operation_audit
                        .record_denied_attempt(
                            actor,
                            kind,
                            requested_id,
                            cyder_domain::operation_audit::OperationResult::Forbidden,
                        )
                        .await;
                }
            }
            return Err(UserSessionError::Forbidden);
        }
        let actor =
            crate::service::operation_audit::VerifiedOperationActor::from_authorized_context(
                &context, operation,
            )
            .map_err(|_| UserSessionError::Forbidden)?;
        Ok((context, actor))
    }

    pub(super) fn invalidate_replaced_approvals(&self, user_id: i64, epoch: &str) {
        self.reauth_approvals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|_, evidence| {
                evidence.user_id != user_id || evidence.credential_epoch != epoch
            });
    }

    pub(crate) async fn consume_user_approval(
        &self,
        access_token: &str,
        scope: UserReauthScope,
        ticket: uuid::Uuid,
    ) -> Result<UserReauthEvidence, UserSessionError> {
        let context = self.authorize_reauth(access_token, scope).await?;
        let now = (self.now)();
        let mut approvals = self
            .reauth_approvals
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
        self.authorize_operation(access_token, UserOperation::SystemGovernance)
            .await
    }

    pub(super) async fn authorize_reauth(
        &self,
        access_token: &str,
        scope: UserReauthScope,
    ) -> Result<AuthRequestContext, UserSessionError> {
        self.authorize_operation(access_token, scope.operation())
            .await
    }

    pub(crate) async fn authorize_operation(
        &self,
        access_token: &str,
        operation: UserOperation,
    ) -> Result<AuthRequestContext, UserSessionError> {
        let context = self.validate_access(access_token).await?;
        if context.role.allows(operation) {
            Ok(context)
        } else {
            Err(UserSessionError::Forbidden)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::user::Username;

    fn context(role: UserRole) -> AuthRequestContext {
        AuthRequestContext {
            user_id: 7,
            username: Username::parse("chen").unwrap(),
            nickname: "Chen".into(),
            role,
            session_id: 9,
            session_version: 1,
            credential_epoch: "018fa7d8-6a00-7c9a-8f7e-111111111111".into(),
        }
    }

    #[test]
    fn approval_binding_requires_current_role_user_session_epoch_scope_and_expiry() {
        let manager = context(UserRole::Manager);
        let scope = UserReauthScope::SecretGovernance;
        let evidence =
            UserReauthEvidence::after_verified_secondary_factor(&manager, scope, 100).unwrap();
        assert!(evidence.matches(&manager, scope, 101));
        for changed in [
            AuthRequestContext {
                role: UserRole::User,
                ..manager.clone()
            },
            AuthRequestContext {
                role: UserRole::Admin,
                ..manager.clone()
            },
            AuthRequestContext {
                user_id: 8,
                ..manager.clone()
            },
            AuthRequestContext {
                session_id: 10,
                ..manager.clone()
            },
            AuthRequestContext {
                credential_epoch: "018fa7d8-6a00-7c9a-8f7e-222222222222".into(),
                ..manager.clone()
            },
        ] {
            assert!(!evidence.matches(&changed, scope, 101));
        }
        assert!(!evidence.matches(&manager, UserReauthScope::TotpManage, 101));
        assert!(!evidence.matches(&manager, scope, evidence.verified_until));
        assert!(
            UserReauthEvidence::after_verified_secondary_factor(&manager, scope, i64::MAX)
                .is_none()
        );
    }

    #[test]
    fn secondary_verification_cannot_issue_a_scope_outside_current_role_permissions() {
        for role in [UserRole::Manager, UserRole::User] {
            for scope in [
                UserReauthScope::UserCreate,
                UserReauthScope::UserPasswordReset,
                UserReauthScope::UserRoleChange,
                UserReauthScope::UserTotpClear,
            ] {
                assert!(
                    UserReauthEvidence::after_verified_secondary_factor(&context(role), scope, 100)
                        .is_none()
                );
            }
        }
        assert!(
            UserReauthEvidence::after_verified_secondary_factor(
                &context(UserRole::User),
                UserReauthScope::SecretGovernance,
                100
            )
            .is_none()
        );
        for role in [UserRole::Admin, UserRole::Manager, UserRole::User] {
            assert!(
                UserReauthEvidence::after_verified_secondary_factor(
                    &context(role),
                    UserReauthScope::TotpManage,
                    100
                )
                .is_some()
            );
        }
    }
}
