//! Shared User Key persistence and publication for Manager and self commands.

use std::sync::Arc;

use crate::service::{
    operation_audit::{
        CommittedChanges, OperationAuditService, ResultFailure, ResultRecord,
        VerifiedOperationActor,
    },
    self_account::SelfSubject,
};
mod record;
use cyder_database::{
    api_key::{ApiKeyIssuance, ApiKeyRepository},
    error::PersistenceError,
    runtime::DatabaseRuntime,
    user::{
        CreateUserKeyInput, PersonalKeySession, UpdateUserKeyInput, UserKeyRepository,
        UserKeySnapshot, UserRepositoryError,
    },
    user_key_policy::{UserKeyPolicyRepository, UserKeyPolicyRepositoryError},
};
use cyder_domain::operation_audit::records::OperationKind;
use cyder_domain::user_key_policy::UserKeyPolicy;

#[derive(Clone)]
pub(crate) enum KeyCommandSource {
    Management {
        actor: VerifiedOperationActor,
        kind: OperationKind,
    },
    Personal {
        user_id: i64,
        session_id: i64,
        credential_epoch: String,
    },
    #[cfg(test)]
    HistoricalFixture,
}

impl KeyCommandSource {
    pub(crate) fn personal(subject: &SelfSubject) -> Self {
        Self::Personal {
            user_id: subject.user_id(),
            session_id: subject.session_id(),
            credential_epoch: subject.credential_epoch().to_owned(),
        }
    }
}
use thiserror::Error;

use crate::service::catalog::{ApiKeySnapshotMutationFence, CatalogService};

#[derive(Debug, Error)]
pub enum UserKeyCommandError {
    #[error("the authorized operation does not permit this Key command")]
    PermissionDenied,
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
        revision: i64,
        cause: String,
    },
}

#[derive(Clone)]
pub struct UserKeyCommandService {
    database: Arc<DatabaseRuntime>,
    catalog: Arc<CatalogService>,
    record: Option<CommittedChanges>,
    operation_records: Arc<OperationAuditService>,
}

impl UserKeyCommandService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, catalog: Arc<CatalogService>) -> Self {
        Self {
            operation_records: Arc::new(OperationAuditService::new(Arc::clone(&database))),
            database,
            catalog,
            record: None,
        }
    }

    pub(crate) fn with_operation_records(mut self, records: Arc<OperationAuditService>) -> Self {
        self.operation_records = records;
        self
    }

    pub(crate) fn with_committed_changes(mut self, record: Option<CommittedChanges>) -> Self {
        self.record = record;
        self
    }

    fn management_record(&self, source: &KeyCommandSource) -> Option<&CommittedChanges> {
        matches!(source, KeyCommandSource::Management { .. })
            .then_some(self.record.as_ref())
            .flatten()
    }

    pub async fn policy(&self) -> Result<UserKeyPolicy, UserKeyCommandError> {
        Ok(UserKeyPolicyRepository::get(&self.database).await?)
    }

    pub(crate) async fn update_policy_audited(
        &self,
        actor: VerifiedOperationActor,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
    ) -> Result<UserKeyPolicy, UserKeyCommandError> {
        if actor.permission() != cyder_domain::user::UserOperation::KeyPolicyManagement {
            return Err(UserKeyCommandError::PermissionDenied);
        }
        let database = Arc::clone(&self.database);
        let record = ResultRecord::new(
            Arc::clone(&self.operation_records),
            &actor,
            OperationKind::KeyPolicyUpdate,
            None,
        );
        tokio::spawn(async move {
            let result = UserKeyPolicyRepository::update_with_commit(
                &database,
                expected_revision,
                max_keys_per_user,
                now_ms,
            )
            .await;
            if let Ok(commit) = &result {
                if commit.before == commit.after {
                    record.committed.noop();
                } else {
                    record.committed.applied(None, || {
                        Ok(cyder_domain::operation_audit::records::Changes {
                            fields: vec![
                                cyder_domain::operation_audit::records::FieldChange::MaxKeys(
                                    cyder_domain::operation_audit::records::ValueChange {
                                        before: Some(commit.before.max_keys_per_user() as u32),
                                        after: Some(commit.after.max_keys_per_user() as u32),
                                    },
                                ),
                            ],
                            ..Default::default()
                        })
                    });
                }
            }
            record
                .finish(result.as_ref().err().map(record::policy_failure))
                .await;
            Ok(result?.after)
        })
        .await
        .map_err(|_| PersistenceError::ResultChannelClosed)?
    }

    #[cfg(test)]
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

    #[cfg(test)]
    pub async fn issue(
        &self,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        self.issue_with_source(KeyCommandSource::HistoricalFixture, input, issuance)
            .await
    }

    pub(crate) async fn issue_with_source(
        &self,
        source: KeyCommandSource,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        self.issue_owned(source, input, issuance).await
    }

    async fn issue_owned(
        &self,
        source: KeyCommandSource,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        let personal = self.authorize_source(
            &source,
            input.user_id,
            &[OperationKind::UserKeyCreate],
            true,
        )?;
        let key = if let Some(session) = personal {
            UserKeyRepository::issue_personal(&self.database, input, issuance, session).await?
        } else {
            UserKeyRepository::issue(&self.database, input, issuance).await?
        };
        if let Some(record) = self.management_record(&source) {
            record.applied(Some(key.id), || record::metadata(None, &key));
        }
        let synchronized = self.catalog.invalidate_api_key_id(key.id).await;

        synchronized.map_err(|error| UserKeyCommandError::CommittedButUnpublished {
            user_id: key.user_id,
            key_id: key.id,
            revision: key.revision,
            cause: format!("new credential snapshot: {error}"),
        })?;
        Ok(key)
    }

    #[cfg(test)]
    pub async fn update_metadata(
        &self,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        self.update_metadata_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            input,
        )
        .await
    }

    pub(crate) async fn update_metadata_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        self.update_metadata_owned(source, user_id, key_id, input)
            .await
    }

    async fn update_metadata_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        let _coordination = self.catalog.begin_lifecycle_key_coordination().await;
        let current = UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        if current.revision != input.expected_revision {
            return Err(UserRepositoryError::RevisionConflict.into());
        }
        let changed = current.name != input.name
            || current.description != input.description
            || current.is_enabled != input.is_enabled
            || current.expires_at != input.expires_at;
        let old_hash = ApiKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .api_key_hash;
        self.authorize_source(&source, user_id, &[OperationKind::UserKeyUpdate], false)?;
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
        if let Some(record) = self.management_record(&source) {
            if record::metadata_changed(&current, &key) {
                record.applied(Some(key.id), || record::metadata(Some(&current), &key));
            } else {
                record.noop();
            }
        }
        if !changed {
            self.catalog
                .finish_api_key_snapshot_mutation_noop(fence)
                .await;
            return Ok(key);
        }
        let synchronized = self
            .catalog
            .finish_api_key_snapshot_mutation_committed(fence, updated_at)
            .await;
        if changed {}
        synchronized.map_err(|error| UserKeyCommandError::CommittedButUnpublished {
            user_id,
            key_id,
            revision: key.revision,
            cause: format!("metadata snapshot: {error}"),
        })?;
        Ok(key)
    }

    #[cfg(test)]
    pub async fn replace_credential(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now_ms: i64,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        self.replace_credential_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            expected_revision,
            issuance,
            now_ms,
        )
        .await
    }

    pub(crate) async fn replace_credential_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now_ms: i64,
    ) -> Result<UserKeySnapshot, UserKeyCommandError> {
        self.replace_credential_owned(source, user_id, key_id, expected_revision, issuance, now_ms)
            .await
    }

    async fn replace_credential_owned(
        &self,
        source: KeyCommandSource,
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
        let personal = self.authorize_source(
            &source,
            user_id,
            &[
                OperationKind::UserKeyRotate,
                OperationKind::UserKeySecretReplace,
            ],
            true,
        )?;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;

        let persisted = if let Some(session) = personal {
            UserKeyRepository::rotate_credential_for_user_personal(
                &self.database,
                user_id,
                key_id,
                expected_revision,
                issuance,
                now_ms,
                session,
            )
            .await
        } else {
            UserKeyRepository::rotate_credential_for_user(
                &self.database,
                user_id,
                key_id,
                expected_revision,
                issuance,
                now_ms,
            )
            .await
        };
        let key = match persisted {
            Ok(key) => key,
            Err(error) => {
                self.recover_uncommitted(key_id, fence).await;
                return Err(error.into());
            }
        };
        if let Some(record) = self.management_record(&source) {
            record.applied(Some(key.id), || record::secret(key.user_id, false));
        }
        let synchronized = async {
            self.catalog
                .finish_api_key_snapshot_mutation_committed(fence, now_ms)
                .await
                .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                    user_id,
                    key_id,
                    revision: key.revision,
                    cause: format!("old credential snapshot: {error}"),
                })?;
            self.catalog
                .invalidate_api_key_id(key_id)
                .await
                .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                    user_id,
                    key_id,
                    revision: key.revision,
                    cause: format!("new credential snapshot: {error}"),
                })
        }
        .await;

        synchronized?;
        Ok(key)
    }

    #[cfg(test)]
    pub async fn revoke(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<(), UserKeyCommandError> {
        self.revoke_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            expected_revision,
            now_ms,
        )
        .await
    }

    pub(crate) async fn revoke_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<(), UserKeyCommandError> {
        self.revoke_owned(source, user_id, key_id, expected_revision, now_ms)
            .await
    }

    async fn revoke_owned(
        &self,
        source: KeyCommandSource,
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
        let personal =
            self.authorize_source(&source, user_id, &[OperationKind::UserKeyRevoke], true)?;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;

        let persisted = if let Some(session) = personal {
            UserKeyRepository::revoke_personal(
                &self.database,
                key_id,
                expected_revision,
                now_ms,
                session,
            )
            .await
        } else {
            UserKeyRepository::revoke(&self.database, key_id, expected_revision, now_ms).await
        };
        if let Err(error) = persisted {
            self.recover_uncommitted(key_id, fence).await;
            return Err(error.into());
        }
        if let Some(record) = self.management_record(&source) {
            record.applied(Some(key_id), || record::secret(user_id, true));
        }
        let synchronized = async {
            self.catalog
                .finish_api_key_snapshot_mutation_committed(fence, now_ms)
                .await
                .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                    user_id,
                    key_id,
                    revision: expected_revision + 1,
                    cause: format!("revoked credential snapshot: {error}"),
                })?;
            self.catalog
                .retire_api_key(key_id, &old_hash)
                .await
                .map_err(|error| UserKeyCommandError::CommittedButUnpublished {
                    user_id,
                    key_id,
                    revision: expected_revision + 1,
                    cause: format!("revocation availability snapshot: {error}"),
                })
        }
        .await;

        synchronized
    }

    fn authorize_source(
        &self,
        source: &KeyCommandSource,
        user_id: i64,
        kinds: &[OperationKind],
        personal_allowed: bool,
    ) -> Result<Option<PersonalKeySession>, UserKeyCommandError> {
        match source {
            KeyCommandSource::Management { actor, kind }
                if kinds.contains(kind) && actor.permission() == kind.permission() =>
            {
                Ok(None)
            }
            KeyCommandSource::Personal {
                user_id: actual,
                session_id,
                credential_epoch,
            } if personal_allowed && *actual == user_id => Ok(Some(PersonalKeySession {
                user_id,
                session_id: *session_id,
                credential_epoch: credential_epoch.clone(),
            })),
            #[cfg(test)]
            KeyCommandSource::HistoricalFixture => Ok(None),
            _ => Err(UserKeyCommandError::PermissionDenied),
        }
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
