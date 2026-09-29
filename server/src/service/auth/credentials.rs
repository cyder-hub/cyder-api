use cyder_database::user_auth::{
    CreateAuthenticatedUserInput, CreatedAuthenticatedUser, UserAuthRepository,
    UserAuthRepositoryError,
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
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
    pub(crate) async fn create_user(
        &self,
        command: CreateLoginUser,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        let service = self.clone();
        let account = command.username.clone();
        tokio::spawn(async move { service.create_user_owned(command).await })
            .await
            .unwrap_or(Err(CredentialMutationError::OutcomeUnknown { account }))
    }

    async fn create_user_owned(
        &self,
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
        let access_fence = match &self.user_model_access {
            Some(access) => Some(
                access
                    .begin_mutation()
                    .await
                    .map_err(|_| CredentialMutationError::Unavailable)?,
            ),
            None => None,
        };
        let created: CreatedAuthenticatedUser = match UserAuthRepository::create_user(
            &self.database,
            CreateAuthenticatedUserInput {
                username: command.username,
                nickname: command.nickname,
                currency: command.currency.unwrap_or(self.default_currency),
                opening_balance,
                password_verifier: verifier.to_string(),
                credential_epoch: Uuid::new_v4().to_string(),
                now_ms,
                now_sec,
            },
        )
        .await
        {
            Ok(created) => created,
            Err(error) => {
                if let (Some(access), Some(fence)) = (&self.user_model_access, access_fence) {
                    if let Err(recovery) = access.finish_uncommitted(fence).await {
                        crate::warn_event!(
                            "user_model_access.user_create_rollback_recovery_failed",
                            failure_reason = recovery.to_string()
                        );
                        return Err(CredentialMutationError::Unavailable);
                    }
                }
                return Err(error.into());
            }
        };
        if let (Some(access), Some(fence)) = (&self.user_model_access, access_fence) {
            access.finish_committed(fence).await.map_err(|_| {
                crate::warn_event!(
                    "user_model_access.user_create_publish_failed",
                    user_id = created.user_id,
                    committed = true
                );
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
        Ok(IssuedUserPassword {
            user_id: created.user_id,
            credential_revision: created.credential_revision,
            password,
        })
    }

    pub(crate) async fn reset_user_password(
        &self,
        command: ResetUserPassword,
    ) -> Result<IssuedUserPassword, CredentialMutationError> {
        let service = self.clone();
        let account = command.user_id.to_string();
        tokio::spawn(async move { service.reset_user_password_owned(command).await })
            .await
            .unwrap_or(Err(CredentialMutationError::OutcomeUnknown { account }))
    }

    async fn reset_user_password_owned(
        &self,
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
        let revision = UserAuthRepository::reset_user_password(
            &self.database,
            command.user_id,
            command.expected_credential_revision,
            verifier.to_string(),
            Uuid::new_v4().to_string(),
            now_sec,
        )
        .await?;
        Ok(IssuedUserPassword {
            user_id: command.user_id,
            credential_revision: revision,
            password,
        })
    }
}
