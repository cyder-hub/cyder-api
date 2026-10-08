use super::{AuthService, PasswordAuthenticatedUser, UserSessionError};
use crate::service::{
    admin::audit::PreparedMutationAudit,
    operation_audit::{OperationAuditService, VerifiedOperationActor},
};
use cyder_database::{
    operation_audit::{DatabaseMutationAudit, SelfSecurityAudit},
    user_auth::AuthRequestContext,
};
use cyder_domain::{
    operation_audit::{AuditSummary, OperationKind, OperationLinks, OperationTarget},
    user::{UserIdentity, UserRole},
};

#[derive(Clone)]
pub(super) enum SelfSecurityIdentity {
    Management(VerifiedOperationActor),
    OrdinaryUser(i64),
}

impl SelfSecurityIdentity {
    pub(super) fn from_context(
        context: &AuthRequestContext,
        kind: OperationKind,
    ) -> Result<Self, UserSessionError> {
        if context.role == UserRole::User {
            return Ok(Self::OrdinaryUser(context.user_id));
        }
        Ok(Self::Management(
            VerifiedOperationActor::from_authorized_context(context, kind.permission())
                .map_err(|_| UserSessionError::Forbidden)?,
        ))
    }

    pub(super) fn prepare(
        &self,
        service: &OperationAuditService,
        kind: OperationKind,
        revision: Option<i64>,
        password_changed: bool,
        totp_changed: bool,
    ) -> Result<SelfSecurityAudit, UserSessionError> {
        match self {
            Self::OrdinaryUser(user_id) => {
                Ok(SelfSecurityAudit::OrdinaryUser { user_id: *user_id })
            }
            Self::Management(actor) => {
                actor.mark_command_started();
                let operation = service
                    .prepare(
                        actor,
                        kind,
                        OperationTarget::User {
                            id: actor.actor().user_id(),
                        },
                        AuditSummary::Security {
                            password_changed,
                            totp_changed,
                            sessions_invalidated: true,
                            credential_revision: revision,
                        },
                        revision,
                        OperationLinks::default(),
                    )
                    .map_err(|_| UserSessionError::Unavailable)?;
                Ok(SelfSecurityAudit::Management(
                    DatabaseMutationAudit::new(operation)
                        .map_err(|_| UserSessionError::Unavailable)?,
                ))
            }
        }
    }
}

impl AuthService {
    /// Called only after password and recovery-code verification both succeed.
    pub(super) async fn verified_recovery_identity(
        &self,
        verified: &PasswordAuthenticatedUser,
    ) -> Result<SelfSecurityIdentity, UserSessionError> {
        let credential =
            cyder_database::user_auth::UserAuthRepository::load(&self.database, verified.user_id)
                .await
                .map_err(|_| UserSessionError::Unavailable)?;
        if !credential.can_authenticate()
            || credential.role() != verified.role
            || credential.credential_epoch() != verified.credential_epoch
        {
            return Err(UserSessionError::Invalid);
        }
        if verified.role == UserRole::User {
            return Ok(SelfSecurityIdentity::OrdinaryUser(verified.user_id));
        }
        let user = cyder_database::user::UserRepository::get(&self.database, verified.user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?;
        let identity = UserIdentity::try_new(verified.user_id, &user.user.state().username)
            .map_err(|_| UserSessionError::Unavailable)?;
        Ok(SelfSecurityIdentity::Management(
            VerifiedOperationActor::from_verified_identity(
                identity,
                verified.role,
                OperationKind::SelfTotpRecovery.permission(),
            )
            .map_err(|_| UserSessionError::Forbidden)?,
        ))
    }

    pub(super) async fn personal_security_synchronized(&self, source: &SelfSecurityAudit) {
        if let SelfSecurityAudit::Management(audit) = source {
            PreparedMutationAudit::Required(audit.clone())
                .record_sync_with_service(&self.operation_audit, true)
                .await;
        }
    }

    pub(super) async fn personal_repository_result<T, E: PersonalRepositoryFailure>(
        &self,
        identity: &SelfSecurityIdentity,
        kind: OperationKind,
        result: Result<T, E>,
    ) -> Result<T, E> {
        if let (SelfSecurityIdentity::Management(actor), Err(error)) = (identity, &result) {
            if let Some(failure) = error.known_failure() {
                self.operation_audit
                    .record_command_failure(
                        actor,
                        kind,
                        Some(actor.actor().user_id()),
                        cyder_domain::operation_audit::OperationPhase::Failed,
                        failure,
                    )
                    .await;
            }
        }
        result
    }
}

pub(super) trait PersonalRepositoryFailure {
    fn known_failure(&self) -> Option<cyder_domain::operation_audit::OperationResult>;
}

impl PersonalRepositoryFailure for cyder_database::user_auth::UserAuthRepositoryError {
    fn known_failure(&self) -> Option<cyder_domain::operation_audit::OperationResult> {
        use cyder_database::user_auth::UserAuthRepositoryError as E;
        use cyder_domain::operation_audit::OperationResult as R;
        match self {
            E::Runtime(error) => crate::service::admin::audit::persistence_failure(error),
            E::NotFound(_) => Some(R::NotFound),
            E::SessionConflict | E::CredentialRevisionConflict | E::UserRevisionConflict => {
                Some(R::Conflict)
            }
            E::InvalidCredential(_) | E::InvalidSession => Some(R::InvalidInput),
            _ => Some(R::StorageUnavailable),
        }
    }
}
impl PersonalRepositoryFailure for cyder_database::user_auth::UserTotpRepositoryError {
    fn known_failure(&self) -> Option<cyder_domain::operation_audit::OperationResult> {
        use cyder_database::user_auth::UserTotpRepositoryError as E;
        use cyder_domain::operation_audit::OperationResult as R;
        match self {
            E::Runtime(error) => crate::service::admin::audit::persistence_failure(error),
            E::Conflict => Some(R::Conflict),
            E::InvalidInput => Some(R::InvalidInput),
            _ => Some(R::StorageUnavailable),
        }
    }
}
impl PersonalRepositoryFailure for cyder_database::user_auth::UserRecoveryRepositoryError {
    fn known_failure(&self) -> Option<cyder_domain::operation_audit::OperationResult> {
        use cyder_database::user_auth::UserRecoveryRepositoryError as E;
        use cyder_domain::operation_audit::OperationResult as R;
        match self {
            E::Runtime(error) => crate::service::admin::audit::persistence_failure(error),
            E::StateConflict | E::CodeConflict => Some(R::Conflict),
            E::InvalidInput => Some(R::InvalidInput),
            _ => Some(R::StorageUnavailable),
        }
    }
}
impl PersonalRepositoryFailure for cyder_database::user_auth::UserSessionRepositoryError {
    fn known_failure(&self) -> Option<cyder_domain::operation_audit::OperationResult> {
        use cyder_database::user_auth::UserSessionRepositoryError as E;
        use cyder_domain::operation_audit::OperationResult as R;
        match self {
            E::Runtime(error) => crate::service::admin::audit::persistence_failure(error),
            E::InvalidInput => Some(R::Conflict),
            _ => Some(R::StorageUnavailable),
        }
    }
}
