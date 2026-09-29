//! Shared User Key persistence and publication for Manager and self commands.

use std::sync::Arc;

use cyder_database::{
    api_key::{ApiKeyIssuance, ApiKeyRepository},
    error::PersistenceError,
    runtime::DatabaseRuntime,
    user::{
        CreateUserKeyInput, UpdateUserKeyInput, UserKeyRepository, UserKeySnapshot,
        UserRepositoryError,
    },
    user_key_policy::{UserKeyPolicyRepository, UserKeyPolicyRepositoryError},
};
use cyder_domain::user_key_policy::UserKeyPolicy;
use thiserror::Error;

use crate::service::catalog::{ApiKeySnapshotMutationFence, CatalogService};

#[derive(Debug, Error)]
pub enum UserKeyCommandError {
    #[error(transparent)]
    Repository(#[from] UserRepositoryError),
    #[error(transparent)]
    Policy(#[from] UserKeyPolicyRepositoryError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("User {user_id} Key {key_id} committed but runtime publication failed: {cause}")]
    CommittedButUnpublished {
        user_id: i64,
        key_id: i64,
        cause: String,
    },
}

#[derive(Clone)]
pub struct UserKeyCommandService {
    database: Arc<DatabaseRuntime>,
    catalog: Arc<CatalogService>,
}

impl UserKeyCommandService {
    pub fn new(database: Arc<DatabaseRuntime>, catalog: Arc<CatalogService>) -> Self {
        Self { database, catalog }
    }

    pub async fn policy(&self) -> Result<UserKeyPolicy, UserKeyCommandError> {
        Ok(UserKeyPolicyRepository::get(&self.database).await?)
    }

    pub async fn update_policy(
        &self,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
    ) -> Result<UserKeyPolicy, UserKeyCommandError> {
        Ok(UserKeyPolicyRepository::update(
            &self.database,
            expected_revision,
            max_keys_per_user,
            now_ms,
        )
        .await?)
    }

    pub async fn issue(
        &self,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        let key = UserKeyRepository::issue(&self.database, input, issuance).await?;
        self.catalog
            .invalidate_api_key_id(key.id)
            .await
            .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                user_id: key.user_id,
                key_id: key.id,
                cause: format!("new credential snapshot: {error}"),
            })?;
        Ok(key)
    }

    pub async fn update_metadata(
        &self,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        let _coordination = self.catalog.begin_lifecycle_key_coordination().await;
        UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let old_hash = ApiKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .api_key_hash;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;
        let updated_at = input.updated_at;
        let key = match UserKeyRepository::update_metadata_for_user(
            &self.database,
            user_id,
            key_id,
            input,
        )
        .await
        {
            Ok(key) => key,
            Err(error) => {
                self.recover_uncommitted(key_id, fence).await;
                return Err(error.into());
            }
        };
        self.catalog
            .finish_api_key_snapshot_mutation_committed(fence, updated_at)
            .await
            .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                cause: format!("metadata snapshot: {error}"),
            })?;
        Ok(key)
    }

    pub async fn replace_credential(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now_ms: i64,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        let _coordination = self.catalog.begin_lifecycle_key_coordination().await;
        UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let old_hash = ApiKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .api_key_hash;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;
        let key = match UserKeyRepository::rotate_credential_for_user(
            &self.database,
            user_id,
            key_id,
            expected_revision,
            issuance,
            now_ms,
        )
        .await
        {
            Ok(key) => key,
            Err(error) => {
                self.recover_uncommitted(key_id, fence).await;
                return Err(error.into());
            }
        };
        self.catalog
            .finish_api_key_snapshot_mutation_committed(fence, now_ms)
            .await
            .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                cause: format!("old credential snapshot: {error}"),
            })?;
        self.catalog
            .invalidate_api_key_id(key_id)
            .await
            .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                cause: format!("new credential snapshot: {error}"),
            })?;
        Ok(key)
    }

    pub async fn revoke(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<(), UserKeyCommandError> {
        let _coordination = self.catalog.begin_lifecycle_key_coordination().await;
        UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let old_hash = ApiKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .api_key_hash;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;
        if let Err(error) =
            UserKeyRepository::revoke(&self.database, key_id, expected_revision, now_ms).await
        {
            self.recover_uncommitted(key_id, fence).await;
            return Err(error.into());
        }
        self.catalog
            .finish_api_key_snapshot_mutation_committed(fence, now_ms)
            .await
            .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                cause: format!("revoked credential snapshot: {error}"),
            })?;
        self.catalog
            .retire_api_key(key_id, &old_hash)
            .await
            .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                cause: format!("revocation availability snapshot: {error}"),
            })
    }

    async fn recover_uncommitted(&self, key_id: i64, fence: ApiKeySnapshotMutationFence) {
        if let Err(error) = self
            .catalog
            .finish_api_key_snapshot_mutation_uncommitted(fence)
            .await
        {
            crate::warn_event!(
                "cache.api_key_snapshot_uncommitted_recovery_failed",
                api_key_id = key_id,
                failure_stage = error.stage.as_str(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::{
        TestDatabase,
        startup::StartupDatabaseConnection,
        user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    };
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    use std::time::Duration;

    const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

    #[tokio::test]
    async fn shared_commands_enforce_limit_and_publish_credential_changes() {
        let database = TestDatabase::new_sqlite_default("shared-user-key-commands.sqlite").await;
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                database.database_url(),
                Duration::from_secs(5),
                database.runtime().id_generator().as_ref(),
                AccountCurrency::Usd,
            )
            .unwrap(),
        );
        let runtime = database.runtime();
        let now = chrono::Utc::now().timestamp_millis();
        let owner = UserAuthRepository::create_user(
            runtime.as_ref(),
            CreateAuthenticatedUserInput {
                username: "shared_key_owner".into(),
                nickname: "Shared Key Owner".into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: VERIFIER.into(),
                credential_epoch: "018fa7d8-6a00-7c9a-8f7e-111111111111".into(),
                now_ms: now,
                now_sec: now / 1_000,
            },
        )
        .await
        .unwrap();
        let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
        let service = UserKeyCommandService::new(Arc::clone(&runtime), Arc::clone(&catalog));
        let mut keys = Vec::new();
        for index in 0..5 {
            let id = runtime.id_generator().generate_id();
            let secret = format!("cyder-shared-command-{index}-{id}");
            let key = service
                .issue(
                    CreateUserKeyInput {
                        user_id: owner.user_id,
                        name: format!("key-{index}"),
                        description: None,
                        is_enabled: true,
                        expires_at: None,
                        created_at: now,
                    },
                    &ApiKeyIssuance::new(id, &secret, None),
                )
                .await
                .unwrap();
            keys.push((key, secret));
        }
        assert!(catalog.get_api_key(&keys[0].1).await.unwrap().is_some());
        let extra_id = runtime.id_generator().generate_id();
        assert!(matches!(
            service
                .issue(
                    CreateUserKeyInput {
                        user_id: owner.user_id,
                        name: "extra".into(),
                        description: None,
                        is_enabled: true,
                        expires_at: None,
                        created_at: now,
                    },
                    &ApiKeyIssuance::new(extra_id, "cyder-extra-shared-command", None),
                )
                .await,
            Err(UserKeyCommandError::Repository(
                UserRepositoryError::KeyLimitExceeded {
                    active_key_roots: 5,
                    max_keys_per_user: 5,
                }
            ))
        ));
        let replacement = "cyder-first-shared-replacement";
        let new_id = runtime.id_generator().generate_id();
        let changed = service
            .replace_credential(
                owner.user_id,
                keys[0].0.id,
                keys[0].0.revision,
                &ApiKeyIssuance::new(new_id, replacement, None),
                now + 1,
            )
            .await
            .unwrap();
        assert!(catalog.get_api_key(&keys[0].1).await.unwrap().is_none());
        assert!(catalog.get_api_key(replacement).await.unwrap().is_some());
        let lowered = service.update_policy(0, 4, now + 2).await.unwrap();
        assert_eq!(lowered.max_keys_per_user(), 4);
        assert!(matches!(
            service
                .replace_credential(
                    owner.user_id,
                    changed.id,
                    changed.revision,
                    &ApiKeyIssuance::new(
                        runtime.id_generator().generate_id(),
                        "cyder-blocked-replacement",
                        None
                    ),
                    now + 3,
                )
                .await,
            Err(UserKeyCommandError::Repository(
                UserRepositoryError::KeyLimitExceeded {
                    active_key_roots: 5,
                    max_keys_per_user: 4,
                }
            ))
        ));
        service
            .revoke(owner.user_id, keys[1].0.id, keys[1].0.revision, now + 4)
            .await
            .unwrap();
        assert!(catalog.get_api_key(&keys[1].1).await.unwrap().is_none());
        service
            .replace_credential(
                owner.user_id,
                changed.id,
                changed.revision,
                &ApiKeyIssuance::new(
                    runtime.id_generator().generate_id(),
                    "cyder-allowed-replacement",
                    None,
                ),
                now + 5,
            )
            .await
            .unwrap();
        runtime.close_and_drain().await;
    }
}
