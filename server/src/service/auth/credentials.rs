use crate::service::{
    admin::audit::{MutationCommandActor, PreparedMutationAudit},
    operation_audit::VerifiedOperationActor,
};
use cyder_database::user_auth::{
    CreateAuthenticatedUserInput, CreatedAuthenticatedUser, UserAuthRepository,
    UserAuthRepositoryError,
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
use cyder_domain::{
    operation_audit::{
        AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult,
        OperationTarget,
    },
    user::UserRole,
};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::service::secret_encryption::SensitiveSecret;

use super::{
    AuthService,
    password::{PasswordOperationError, generate_password},
};

/// No caller-supplied password or role can enter this command.
pub(crate) struct CreateLoginUser {
    pub username: String,
    pub nickname: String,
    pub currency: Option<AccountCurrency>,
    pub opening_balance_micros: i64,
}

pub(crate) struct ResetUserPassword {
    pub user_id: i64,
    pub expected_credential_revision: i64,
}

pub(crate) struct IssuedUserPassword {
    pub user_id: i64,
    pub credential_revision: i64,
    pub password: SensitiveSecret,
}

impl std::fmt::Debug for IssuedUserPassword {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IssuedUserPassword")
            .field("user_id", &self.user_id)
            .field("credential_revision", &self.credential_revision)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Error)]
pub(crate) enum CredentialMutationError {
    #[error("operation audit preparation failed")]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error("invalid credential creation input")]
    InvalidInput,
    #[error("password hashing is busy")]
    Busy,
    #[error("credential persistence failed: {0}")]
    Repository(#[from] UserAuthRepositoryError),
    #[error(
        "User {user_id} was committed but runtime publication failed; reset its password if the one-time response was lost"
    )]
    CommittedButUnpublished { user_id: i64 },
    #[error(
        "credential operation outcome is unknown for {account}; inspect the User and reset its password before retrying"
    )]
    OutcomeUnknown { account: String },
    #[error("credential operation is unavailable")]
    Unavailable,
}

fn map_hash(error: PasswordOperationError) -> CredentialMutationError {
    match error {
        PasswordOperationError::Busy => CredentialMutationError::Busy,
        _ => CredentialMutationError::Unavailable,
    }
}

impl AuthService {
    pub(crate) async fn create_user_audited(
        &self,
        actor: &VerifiedOperationActor,
        command: CreateLoginUser,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = self.clone();
        let requested_id = None;
        let account = command.username.clone();
        tokio::spawn(async move {
            let outcome = service
                .create_user_owned(MutationCommandActor::Verified(actor.clone()), command)
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = credential_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserCreate,
                            requested_id,
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .unwrap_or(Err(CredentialMutationError::OutcomeUnknown { account }))
    }

    pub(crate) async fn reset_user_password_audited(
        &self,
        actor: &VerifiedOperationActor,
        command: ResetUserPassword,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = self.clone();
        let requested_id = Some(command.user_id);
        let account = command.user_id.to_string();
        tokio::spawn(async move {
            let outcome = service
                .reset_user_password_owned(MutationCommandActor::Verified(actor.clone()), command)
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = credential_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserPasswordReset,
                            requested_id,
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .unwrap_or(Err(CredentialMutationError::OutcomeUnknown { account }))
    }

    #[cfg(test)]
    pub(crate) async fn create_user(
        &self,
        command: CreateLoginUser,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        let service = self.clone();
        let account = command.username.clone();
        tokio::spawn(async move {
            service
                .create_user_owned(MutationCommandActor::HistoricalFixture, command)
                .await
        })
        .await
        .unwrap_or(Err(CredentialMutationError::OutcomeUnknown { account }))
    }

    async fn create_user_owned(
        &self,
        actor: MutationCommandActor,
        command: CreateLoginUser,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        let now_sec = (self.now)();
        let now_ms = now_sec
            .checked_mul(1_000)
            .filter(|value| *value >= 0)
            .ok_or(CredentialMutationError::InvalidInput)?;
        let opening_balance = ManagerAmountMicros::try_new(command.opening_balance_micros)
            .map_err(|_| CredentialMutationError::InvalidInput)?;
        let password = generate_password();
        let verifier = self
            .password_engine
            .hash(Zeroizing::new(password.expose().to_owned()))
            .await
            .map_err(map_hash)?;
        let user_id = self.database.id_generator().generate_id();
        let audit = actor.prepare_with_service(
            &self.operation_audit,
            OperationKind::UserCreate,
            OperationTarget::User { id: user_id },
            AuditSummary::User {
                is_enabled: Some(true),
                role: Some(UserRole::User),
                limits_changed: false,
                credential_revision: Some(1),
            },
            Some(0),
            OperationLinks::default(),
        )?;
        let access_fence = match &self.user_model_access {
            Some(access) => Some(
                access
                    .begin_mutation()
                    .await
                    .map_err(|_| CredentialMutationError::Unavailable)?,
            ),
            None => None,
        };
        let input = CreateAuthenticatedUserInput {
            username: command.username,
            nickname: command.nickname,
            currency: command.currency.unwrap_or(self.default_currency),
            opening_balance,
            password_verifier: verifier.to_string(),
            credential_epoch: Uuid::new_v4().to_string(),
            now_ms,
            now_sec,
        };
        let persisted = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                UserAuthRepository::create_user_audited(
                    &self.database,
                    user_id,
                    input,
                    evidence.clone(),
                )
                .await
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => {
                UserAuthRepository::create_user(&self.database, input).await
            }
        };
        let created: CreatedAuthenticatedUser = match persisted {
            Ok(created) => created,
            Err(error) => {
                if let (Some(access), Some(fence)) = (&self.user_model_access, access_fence) {
                    if let Err(recovery) = access.finish_uncommitted(fence).await {
                        crate::warn_event!(
                            "user_model_access.user_create_rollback_recovery_failed",
                            failure_reason = recovery.to_string()
                        );
                        // Preserve the repository's unknown/known outcome classification.
                        // Recovery failure must not invent a pre-commit failure.
                    }
                }
                return Err(error.into());
            }
        };
        let synchronized = async {
            if let (Some(access), Some(fence)) = (&self.user_model_access, access_fence) {
                access.finish_committed(fence).await.map_err(|_| {
                    CredentialMutationError::CommittedButUnpublished {
                        user_id: created.user_id,
                    }
                })?;
            }
            (self.publish_user)(created.user_id).await.map_err(|_| {
                CredentialMutationError::CommittedButUnpublished {
                    user_id: created.user_id,
                }
            })?;
            Ok::<(), CredentialMutationError>(())
        }
        .await;
        audit
            .record_sync_with_service(&self.operation_audit, synchronized.is_ok())
            .await;
        synchronized?;
        Ok(IssuedUserPassword {
            user_id: created.user_id,
            credential_revision: created.credential_revision,
            password,
        })
    }

    #[cfg(test)]
    pub(crate) async fn reset_user_password(
        &self,
        command: ResetUserPassword,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        let service = self.clone();
        let account = command.user_id.to_string();
        tokio::spawn(async move {
            service
                .reset_user_password_owned(MutationCommandActor::HistoricalFixture, command)
                .await
        })
        .await
        .unwrap_or(Err(CredentialMutationError::OutcomeUnknown { account }))
    }

    async fn reset_user_password_owned(
        &self,
        actor: MutationCommandActor,
        command: ResetUserPassword,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        let now_sec = (self.now)();
        if now_sec < 0 {
            return Err(CredentialMutationError::InvalidInput);
        }
        let password = generate_password();
        let verifier = self
            .password_engine
            .hash(Zeroizing::new(password.expose().to_owned()))
            .await
            .map_err(map_hash)?;
        let revision = command.expected_credential_revision.saturating_add(1);
        let audit = actor.prepare_with_service(
            &self.operation_audit,
            OperationKind::UserPasswordReset,
            OperationTarget::User {
                id: command.user_id,
            },
            AuditSummary::Security {
                password_changed: true,
                totp_changed: false,
                sessions_invalidated: true,
                credential_revision: Some(revision),
            },
            Some(revision),
            OperationLinks::default(),
        )?;
        let revision = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                UserAuthRepository::reset_user_password_audited(
                    &self.database,
                    command.user_id,
                    command.expected_credential_revision,
                    verifier.to_string(),
                    Uuid::new_v4().to_string(),
                    now_sec,
                    evidence.clone(),
                )
                .await?
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => {
                UserAuthRepository::reset_user_password(
                    &self.database,
                    command.user_id,
                    command.expected_credential_revision,
                    verifier.to_string(),
                    Uuid::new_v4().to_string(),
                    now_sec,
                )
                .await?
            }
        };
        audit
            .record_sync_with_service(&self.operation_audit, true)
            .await;
        Ok(IssuedUserPassword {
            user_id: command.user_id,
            credential_revision: revision,
            password,
        })
    }
}

fn credential_failure(error: &CredentialMutationError) -> Option<OperationResult> {
    match error {
        CredentialMutationError::InvalidInput => Some(OperationResult::InvalidInput),
        CredentialMutationError::Repository(UserAuthRepositoryError::Runtime(error)) => {
            crate::service::admin::audit::persistence_failure(error)
        }
        CredentialMutationError::Repository(
            UserAuthRepositoryError::UsernameConflict
            | UserAuthRepositoryError::CredentialRevisionConflict
            | UserAuthRepositoryError::UserRevisionConflict,
        ) => Some(OperationResult::Conflict),
        CredentialMutationError::Repository(UserAuthRepositoryError::NotFound(_)) => {
            Some(OperationResult::NotFound)
        }
        CredentialMutationError::Repository(UserAuthRepositoryError::AdministratorTarget) => {
            Some(OperationResult::Forbidden)
        }
        CredentialMutationError::Repository(
            UserAuthRepositoryError::InvalidUser(_)
            | UserAuthRepositoryError::InvalidAmount(_)
            | UserAuthRepositoryError::InvalidCredential(_),
        ) => Some(OperationResult::InvalidInput),
        CredentialMutationError::AuditUnavailable(_)
        | CredentialMutationError::Repository(_)
        | CredentialMutationError::Busy
        | CredentialMutationError::Unavailable => Some(OperationResult::StorageUnavailable),
        CredentialMutationError::CommittedButUnpublished { .. }
        | CredentialMutationError::OutcomeUnknown { .. } => None,
    }
}
