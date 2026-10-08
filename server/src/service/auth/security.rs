//! Sole-admin security commands. Database commit is the old-epoch cutover.

use crate::service::{
    admin::audit::{MutationCommandActor, audited_repository_write},
    operation_audit::VerifiedOperationActor,
};
use cyder_database::user_auth::{
    UserAuthRepository, UserAuthRepositoryError, UserSecurityMutationInput,
    UserSecurityMutationResult,
};
use cyder_domain::operation_audit::{
    AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult, OperationTarget,
};
use cyder_domain::user::{ExpectedUserRevisions, UserRole};
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

use super::{AuthService, UserReauthScope, UserSessionError};

#[derive(Clone, Copy, Debug)]
pub(crate) enum UserSecurityCommand {
    ChangeRole(UserRole),
    ClearTotp,
}

impl UserSecurityCommand {
    fn scope(self) -> UserReauthScope {
        match self {
            Self::ChangeRole(_) => UserReauthScope::UserRoleChange,
            Self::ClearTotp => UserReauthScope::UserTotpClear,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::ChangeRole(_) => "ROLE_CHANGE",
            Self::ClearTotp => "TOTP_CLEAR",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct UserSecurityResponse {
    pub user_id: i64,
    pub role: UserRole,
    pub changed: bool,
    pub revision: i64,
    pub credential_revision: i64,
    pub revoked_sessions: usize,
}

impl From<&UserSecurityMutationResult> for UserSecurityResponse {
    fn from(result: &UserSecurityMutationResult) -> Self {
        Self {
            user_id: result.user_id,
            role: result.role,
            changed: result.changed,
            revision: result.revision,
            credential_revision: result.credential_revision,
            revoked_sessions: result.revoked_sessions,
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum UserSecurityMutationError {
    #[error("operation audit preparation failed")]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error(transparent)]
    Authorization(#[from] UserSessionError),
    #[error("invalid User security command")]
    InvalidInput,
    #[error(transparent)]
    Repository(#[from] UserAuthRepositoryError),
    #[error("User security command committed, but runtime publication failed")]
    CommittedButUnpublished { result: UserSecurityResponse },
    #[error(
        "User security command outcome is unknown; inspect the current User before submitting a new command"
    )]
    OutcomeUnknown { user_id: i64 },
}

impl AuthService {
    #[cfg(test)]
    pub(crate) async fn mutate_user_security(
        &self,
        access_token: &str,
        approval_ticket: Uuid,
        user_id: i64,
        expected: ExpectedUserRevisions,
        command: UserSecurityCommand,
    ) -> Result<UserSecurityResponse, UserSecurityMutationError> {
        self.mutate_user_security_with_actor(
            MutationCommandActor::HistoricalFixture,
            access_token,
            approval_ticket,
            user_id,
            expected,
            command,
        )
        .await
    }
    pub(crate) async fn mutate_user_security_audited(
        &self,
        actor: &VerifiedOperationActor,
        access_token: &str,
        approval_ticket: Uuid,
        user_id: i64,
        expected: ExpectedUserRevisions,
        command: UserSecurityCommand,
    ) -> Result<UserSecurityResponse, UserSecurityMutationError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = self.clone();
        let access_token = access_token.to_owned();
        tokio::spawn(async move {
            let outcome = service
                .mutate_user_security_with_actor(
                    MutationCommandActor::Verified(actor.clone()),
                    &access_token,
                    approval_ticket,
                    user_id,
                    expected,
                    command,
                )
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = security_failure(error) {
                    let kind = match command {
                        UserSecurityCommand::ChangeRole(_) => OperationKind::UserRoleChange,
                        UserSecurityCommand::ClearTotp => OperationKind::UserTotpClear,
                    };
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            kind,
                            Some(user_id),
                            if result == OperationResult::Forbidden {
                                OperationPhase::Denied
                            } else {
                                OperationPhase::Failed
                            },
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserSecurityMutationError::OutcomeUnknown { user_id })?
    }

    async fn mutate_user_security_with_actor(
        &self,
        evidence_actor: MutationCommandActor,
        access_token: &str,
        approval_ticket: Uuid,
        user_id: i64,
        expected: ExpectedUserRevisions,
        command: UserSecurityCommand,
    ) -> Result<UserSecurityResponse, UserSecurityMutationError> {
        // A service caller must prove the same current privilege and one-use
        // approval as the HTTP guard. JWT role claims never grant authority.
        let actor = self.authorize_admin(access_token).await?;
        if matches!(&evidence_actor, MutationCommandActor::Verified(evidence) if evidence.actor().user_id() != actor.user_id || evidence.actor().role() != actor.role)
        {
            return Err(UserSessionError::Forbidden.into());
        }
        if user_id <= 0
            || expected.revision < 0
            || expected.credential_revision < 0
            || matches!(command, UserSecurityCommand::ChangeRole(UserRole::Admin))
        {
            crate::warn_event!(
                "user_security.command_rejected",
                actor_user_id = actor.user_id,
                target_user_id = user_id,
                command = command.name(),
                result = "INVALID_INPUT"
            );
            return Err(UserSecurityMutationError::InvalidInput);
        }
        self.consume_user_approval(access_token, command.scope(), approval_ticket)
            .await
            .map_err(|error| {
                crate::warn_event!(
                    "user_security.command_rejected",
                    actor_user_id = actor.user_id,
                    target_user_id = user_id,
                    command = command.name(),
                    result = "APPROVAL_REJECTED"
                );
                error
            })?;
        let service = self.clone();
        let actor_user_id = actor.user_id;
        tokio::spawn(async move {
            service
                .mutate_user_security_owned(
                    evidence_actor,
                    actor_user_id,
                    user_id,
                    expected,
                    command,
                )
                .await
        })
        .await
        .map_err(|_| {
            crate::warn_event!(
                "user_security.command_outcome_unknown",
                actor_user_id = actor_user_id,
                target_user_id = user_id,
                command = command.name(),
                result = "UNKNOWN"
            );
            UserSecurityMutationError::OutcomeUnknown { user_id }
        })?
    }

    async fn mutate_user_security_owned(
        &self,
        actor: MutationCommandActor,
        actor_user_id: i64,
        user_id: i64,
        expected: ExpectedUserRevisions,
        command: UserSecurityCommand,
    ) -> Result<UserSecurityResponse, UserSecurityMutationError> {
        let now_ms = (self.now_ms)();
        if now_ms < 0 {
            return Err(UserSecurityMutationError::InvalidInput);
        }
        let now_sec = now_ms / 1_000;
        let input = UserSecurityMutationInput {
            user_id,
            expected,
            new_epoch: Uuid::new_v4().to_string(),
            now_ms,
            now_sec,
        };
        let kind = match command {
            UserSecurityCommand::ChangeRole(_) => OperationKind::UserRoleChange,
            UserSecurityCommand::ClearTotp => OperationKind::UserTotpClear,
        };
        let credential_revision = expected.credential_revision.saturating_add(1);
        let summary = match command {
            UserSecurityCommand::ChangeRole(role) => AuditSummary::User {
                is_enabled: None,
                role: Some(role),
                limits_changed: false,
                credential_revision: Some(credential_revision),
            },
            UserSecurityCommand::ClearTotp => AuditSummary::Security {
                password_changed: false,
                totp_changed: true,
                sessions_invalidated: true,
                credential_revision: Some(credential_revision),
            },
        };
        let audit = actor.prepare_with_service(
            &self.operation_audit,
            kind,
            OperationTarget::User { id: user_id },
            summary,
            Some(expected.revision.saturating_add(1)),
            OperationLinks::default(),
        )?;
        let persisted = match command {
            UserSecurityCommand::ChangeRole(role) => audited_repository_write!(
                audit,
                UserAuthRepository,
                change_user_role,
                change_user_role_audited,
                (&self.database, input, role)
            ),
            UserSecurityCommand::ClearTotp => audited_repository_write!(
                audit,
                UserAuthRepository,
                clear_user_totp,
                clear_user_totp_audited,
                (&self.database, input)
            ),
        };
        let result = match persisted {
            Ok(result) => result,
            Err(error) => {
                let outcome = match &error {
                    UserAuthRepositoryError::UserRevisionConflict
                    | UserAuthRepositoryError::CredentialRevisionConflict => "CONFLICT",
                    UserAuthRepositoryError::Runtime(_) | UserAuthRepositoryError::Database(_) => {
                        "UNKNOWN"
                    }
                    _ => "REJECTED",
                };
                crate::warn_event!(
                    "user_security.command_rejected",
                    actor_user_id = actor_user_id,
                    target_user_id = user_id,
                    command = command.name(),
                    result = outcome,
                    expected_revision = expected.revision,
                    expected_credential_revision = expected.credential_revision
                );
                return Err(if outcome == "UNKNOWN" {
                    UserSecurityMutationError::OutcomeUnknown { user_id }
                } else {
                    error.into()
                });
            }
        };
        let changed = result.changed;
        let outcome = self
            .complete_user_security_mutation(actor_user_id, command, result)
            .await;
        if changed {
            audit
                .record_sync_with_service(&self.operation_audit, outcome.is_ok())
                .await;
        }
        outcome
    }

    pub(super) async fn complete_user_security_mutation(
        &self,
        actor_user_id: i64,
        command: UserSecurityCommand,
        result: UserSecurityMutationResult,
    ) -> Result<UserSecurityResponse, UserSecurityMutationError> {
        let user_id = result.user_id;
        let response = UserSecurityResponse::from(&result);
        if let Some(old_epoch) = result.replaced_credential_epoch() {
            self.invalidate_replaced_approvals(user_id, old_epoch);
            self.invalidate_replaced_totp_challenges(user_id, old_epoch);
        }
        crate::info_event!(
            "user_security.command_committed",
            actor_user_id = actor_user_id,
            target_user_id = user_id,
            command = command.name(),
            role = response.role.as_str(),
            changed = response.changed,
            revision = response.revision,
            credential_revision = response.credential_revision,
            revoked_sessions = response.revoked_sessions
        );
        if response.changed && (self.publish_user)(user_id).await.is_err() {
            crate::warn_event!(
                "user_security.publication_failed",
                actor_user_id = actor_user_id,
                target_user_id = user_id,
                command = command.name(),
                committed = true
            );
            return Err(UserSecurityMutationError::CommittedButUnpublished { result: response });
        }
        Ok(response)
    }
}

fn security_failure(error: &UserSecurityMutationError) -> Option<OperationResult> {
    match error {
        UserSecurityMutationError::Repository(UserAuthRepositoryError::Runtime(error)) => {
            crate::service::admin::audit::persistence_failure(error)
        }
        UserSecurityMutationError::Repository(
            UserAuthRepositoryError::CredentialRevisionConflict
            | UserAuthRepositoryError::UserRevisionConflict,
        ) => Some(OperationResult::Conflict),
        UserSecurityMutationError::Repository(UserAuthRepositoryError::NotFound(_)) => {
            Some(OperationResult::NotFound)
        }
        UserSecurityMutationError::Repository(UserAuthRepositoryError::AdministratorTarget)
        | UserSecurityMutationError::Authorization(
            UserSessionError::Forbidden | UserSessionError::Invalid,
        ) => Some(OperationResult::Forbidden),
        UserSecurityMutationError::InvalidInput => Some(OperationResult::InvalidInput),
        UserSecurityMutationError::AuditUnavailable(_)
        | UserSecurityMutationError::Authorization(_)
        | UserSecurityMutationError::Repository(_) => Some(OperationResult::StorageUnavailable),
        UserSecurityMutationError::CommittedButUnpublished { .. }
        | UserSecurityMutationError::OutcomeUnknown { .. } => None,
    }
}
