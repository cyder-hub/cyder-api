//! Current User's Key list and credential commands. No Manager Key DTOs or
//! credential reveal path cross this boundary.

use cyder_database::{
    api_key::{ApiKeyIssuance, generate_api_key_secret},
    error::PersistenceError,
    user::{CreateUserKeyInput, UserKeyRepository, UserKeySnapshot, UserRepositoryError},
};
use serde::Serialize;
use thiserror::Error;

use crate::{
    config::DownstreamSecretMode,
    service::{
        secret_encryption::{EncryptedSecret, SecretDomain, SensitiveSecret},
        user_keys::{KeyCommandSource, UserKeyCommandError},
    },
};

use super::{SelfAccountError, SelfAccountService, SelfSubject};

#[derive(Clone, Debug)]
pub(crate) struct CreateSelfKey {
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SelfKeyStatus {
    Active,
    Disabled,
    Expired,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfKeyView {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub key_mask: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub status: SelfKeyStatus,
    pub created_at: i64,
    pub can_rotate: bool,
}

#[derive(Serialize)]
pub(crate) struct SelfKeyPage {
    pub items: Vec<SelfKeyView>,
    pub total: i64,
    pub max_keys_per_user: i32,
    pub policy_revision: i64,
    pub can_create: bool,
}

#[derive(Serialize)]
pub(crate) struct SelfKeyIssued {
    pub key: SelfKeyView,
    pub api_key: String,
}

#[derive(Debug, Error)]
pub(crate) enum SelfKeyError {
    #[error(transparent)]
    Scope(#[from] SelfAccountError),
    #[error("invalid Key command")]
    Invalid,
    #[error("Key state changed")]
    Conflict,
    #[error("User Key limit reached")]
    LimitExceeded,
    #[error("Key command committed but runtime publication failed")]
    CommittedButUnpublished,
    #[error("Key service unavailable")]
    Unavailable,
}

impl From<UserKeyCommandError> for SelfKeyError {
    fn from(error: UserKeyCommandError) -> Self {
        match error {
            UserKeyCommandError::Repository(UserRepositoryError::NotFound(_)) => {
                SelfAccountError::NotFound.into()
            }
            UserKeyCommandError::Repository(UserRepositoryError::InvalidKey(_)) => Self::Invalid,
            UserKeyCommandError::Repository(
                UserRepositoryError::RevisionConflict | UserRepositoryError::KeyConflict,
            ) => Self::Conflict,
            UserKeyCommandError::Repository(UserRepositoryError::KeyLimitExceeded { .. }) => {
                Self::LimitExceeded
            }
            UserKeyCommandError::CommittedButUnpublished { .. } => Self::CommittedButUnpublished,
            UserKeyCommandError::Persistence(PersistenceError::NotFound(_)) => {
                SelfAccountError::NotFound.into()
            }
            UserKeyCommandError::PermissionDenied => {
                SelfAccountError::Session(crate::service::auth::UserSessionError::Forbidden).into()
            }
            UserKeyCommandError::Repository(_)
            | UserKeyCommandError::Policy(_)
            | UserKeyCommandError::Persistence(_) => Self::Unavailable,
        }
    }
}

impl SelfKeyView {
    fn from_snapshot(key: UserKeySnapshot, now_ms: i64, can_rotate: bool) -> Self {
        let status = if !key.is_enabled {
            SelfKeyStatus::Disabled
        } else if key.expires_at.is_some_and(|expiry| expiry <= now_ms) {
            SelfKeyStatus::Expired
        } else {
            SelfKeyStatus::Active
        };
        Self {
            id: key.id,
            name: key.name,
            description: key.description,
            revision: key.revision,
            key_mask: key.key_mask,
            is_enabled: key.is_enabled,
            expires_at: key.expires_at,
            created_at: key.created_at,
            status,
            can_rotate,
        }
    }
}

impl SelfAccountService {
    pub(crate) async fn list_keys(
        &self,
        subject: &SelfSubject,
        limit: i64,
        offset: i64,
    ) -> Result<SelfKeyPage, SelfKeyError> {
        if !(1..=100).contains(&limit) || offset < 0 {
            return Err(SelfKeyError::Invalid);
        }
        let page =
            UserKeyRepository::list_for_user(&self.database, subject.user_id(), limit, offset)
                .await
                .map_err(|_| SelfKeyError::Unavailable)?;
        let policy = self
            .key_commands
            .policy()
            .await
            .map_err(SelfKeyError::from)?;
        let can_create = page.total < i64::from(policy.max_keys_per_user());
        let can_rotate = page.total <= i64::from(policy.max_keys_per_user());
        let now_ms = chrono::Utc::now().timestamp_millis();
        Ok(SelfKeyPage {
            items: page
                .keys
                .into_iter()
                .map(|key| SelfKeyView::from_snapshot(key, now_ms, can_rotate))
                .collect(),
            total: page.total,
            max_keys_per_user: policy.max_keys_per_user(),
            policy_revision: policy.revision(),
            can_create,
        })
    }

    pub(crate) async fn issue_key(
        &self,
        subject: &SelfSubject,
        input: CreateSelfKey,
    ) -> Result<SelfKeyIssued, SelfKeyError> {
        let service = self.clone();
        let user_id = subject.user_id();
        let source = KeyCommandSource::personal(subject);
        tokio::spawn(async move { service.issue_key_owned(source, user_id, input).await })
            .await
            .map_err(|_| SelfKeyError::Unavailable)?
    }

    async fn issue_key_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        input: CreateSelfKey,
    ) -> Result<SelfKeyIssued, SelfKeyError> {
        let now_ms = chrono::Utc::now().timestamp_millis().max(0);
        validate_create(&input, now_ms)?;
        let secret = SensitiveSecret::new(generate_api_key_secret());
        let id = self.database.id_generator().generate_id();
        let encrypted = if self.secret_encryption.downstream_mode() == DownstreamSecretMode::OneTime
        {
            None
        } else {
            Some(
                self.secret_encryption
                    .encrypt_current(SecretDomain::DownstreamApiKey(id), &secret)
                    .map_err(|_| SelfKeyError::Unavailable)?,
            )
        };
        let issuance = ApiKeyIssuance::new(
            id,
            secret.expose(),
            encrypted.as_ref().map(EncryptedSecret::to_stored_envelope),
        );
        let key = self
            .key_commands
            .issue_with_source(
                source,
                CreateUserKeyInput {
                    user_id,
                    name: input.name,
                    description: input.description,
                    is_enabled: true,
                    expires_at: input.expires_at,
                    created_at: now_ms,
                },
                &issuance,
            )
            .await
            .map_err(SelfKeyError::from)?;
        Ok(SelfKeyIssued {
            key: SelfKeyView::from_snapshot(key, now_ms, true),
            api_key: secret.to_unprotected_string(),
        })
    }

    pub(crate) async fn rotate_key(
        &self,
        subject: &SelfSubject,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<SelfKeyIssued, SelfKeyError> {
        self.owned_key(subject, key_id).await?;
        let service = self.clone();
        let user_id = subject.user_id();
        let source = KeyCommandSource::personal(subject);
        tokio::spawn(async move {
            service
                .rotate_key_owned(source, user_id, key_id, expected_revision)
                .await
        })
        .await
        .map_err(|_| SelfKeyError::Unavailable)?
    }

    async fn rotate_key_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<SelfKeyIssued, SelfKeyError> {
        let now_ms = chrono::Utc::now().timestamp_millis().max(0);
        let secret = SensitiveSecret::new(generate_api_key_secret());
        let credential_id = self.database.id_generator().generate_id();
        let encrypted = if self.secret_encryption.downstream_mode() == DownstreamSecretMode::OneTime
        {
            None
        } else {
            Some(
                self.secret_encryption
                    .encrypt_current(SecretDomain::DownstreamApiKey(key_id), &secret)
                    .map_err(|_| SelfKeyError::Unavailable)?,
            )
        };
        let issuance = ApiKeyIssuance::new(
            credential_id,
            secret.expose(),
            encrypted.as_ref().map(EncryptedSecret::to_stored_envelope),
        );
        let key = self
            .key_commands
            .replace_credential_with_source(
                source,
                user_id,
                key_id,
                expected_revision,
                &issuance,
                now_ms,
            )
            .await
            .map_err(SelfKeyError::from)?;
        Ok(SelfKeyIssued {
            key: SelfKeyView::from_snapshot(key, now_ms, true),
            api_key: secret.to_unprotected_string(),
        })
    }

    pub(crate) async fn revoke_key(
        &self,
        subject: &SelfSubject,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), SelfKeyError> {
        self.owned_key(subject, key_id).await?;
        let service = self.clone();
        let user_id = subject.user_id();
        let source = KeyCommandSource::personal(subject);
        tokio::spawn(async move {
            service
                .key_commands
                .revoke_with_source(
                    source,
                    user_id,
                    key_id,
                    expected_revision,
                    chrono::Utc::now().timestamp_millis().max(0),
                )
                .await
                .map_err(SelfKeyError::from)
        })
        .await
        .map_err(|_| SelfKeyError::Unavailable)?
    }
}

fn validate_create(input: &CreateSelfKey, now_ms: i64) -> Result<(), SelfKeyError> {
    if input.name.trim().is_empty()
        || input.name.chars().count() > 120
        || input
            .description
            .as_ref()
            .is_some_and(|value| value.chars().count() > 500)
        || input.expires_at.is_some_and(|expiry| expiry <= now_ms)
    {
        return Err(SelfKeyError::Invalid);
    }
    Ok(())
}
