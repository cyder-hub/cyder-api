//! Singleton, transactionally serialized limit for all User Key commands.

use cyder_domain::user_key_policy::{UserKeyPolicy, UserKeyPolicyError};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

pub struct UserKeyPolicyRepository;

#[derive(Clone, Copy, Debug)]
pub struct UserKeyPolicyCommit {
    pub before: UserKeyPolicy,
    pub after: UserKeyPolicy,
}

#[derive(Debug, Error)]
pub enum UserKeyPolicyRepositoryError {
    #[error(transparent)]
    Invalid(#[from] UserKeyPolicyError),
    #[error("User Key policy revision conflict")]
    RevisionConflict,
    #[error("User Key policy row is missing or inconsistent")]
    Inconsistent,
    #[error("database operation failed: {0}")]
    Database(#[from] diesel::result::Error),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

impl From<crate::system_setting::SystemSettingRepositoryError> for UserKeyPolicyRepositoryError {
    fn from(error: crate::system_setting::SystemSettingRepositoryError) -> Self {
        use crate::system_setting::SystemSettingRepositoryError as E;
        use cyder_domain::system_setting::SystemSettingError as V;
        match error {
            E::Invalid(V::RevisionConflict | V::Overflow) => Self::RevisionConflict,
            E::Database(error) => Self::Database(error),
            E::Runtime(error) => Self::Runtime(error),
            _ => Self::Inconsistent,
        }
    }
}

fn key_policy(
    setting: cyder_domain::system_setting::SystemSetting,
) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
    let cyder_domain::system_setting::SystemSettingValue::UserMaxKeysPerUser(limit) =
        setting.value()
    else {
        return Err(UserKeyPolicyRepositoryError::Inconsistent);
    };
    UserKeyPolicy::try_new(i64::from(limit), setting.revision())
        .map_err(|_| UserKeyPolicyRepositoryError::Inconsistent)
}

impl UserKeyPolicyRepository {
    pub async fn get(
        database: &DatabaseRuntime,
    ) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        key_policy(
            crate::system_setting::SystemSettingRepository::get(
                database,
                cyder_domain::system_setting::SystemSettingKey::UserMaxKeysPerUser,
            )
            .await?,
        )
    }

    pub async fn update(
        database: &DatabaseRuntime,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
    ) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        Ok(
            Self::update_with_commit(database, expected_revision, max_keys_per_user, now_ms)
                .await?
                .after,
        )
    }

    pub async fn update_with_commit(
        database: &DatabaseRuntime,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
    ) -> Result<UserKeyPolicyCommit, UserKeyPolicyRepositoryError> {
        let requested = UserKeyPolicy::try_new(max_keys_per_user, expected_revision)?;
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserKeyPolicyRepositoryError), async move |conn| {
                let current = crate::system_setting::lock_setting!(conn, cyder_domain::system_setting::SystemSettingKey::UserMaxKeysPerUser);
                let next = crate::system_setting::write_setting!(conn, current, expected_revision, now_ms,
                    cyder_domain::system_setting::SystemSettingValue::UserMaxKeysPerUser(requested.max_keys_per_user()));
                Ok(UserKeyPolicyCommit { before: key_policy(current)?, after: key_policy(next)? })
            })
        })).await
    }
}
