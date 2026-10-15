//! Shared User Key persistence and publication for Manager and self commands.

use std::sync::Arc;

use crate::service::{
    admin::audit::PreparedMutationAudit,
    operation_audit::{OperationAuditService, OperationAuditServiceError, VerifiedOperationActor},
    self_account::SelfSubject,
};
use cyder_database::operation_audit::UserKeyAudit;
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
use cyder_domain::operation_audit::{
    AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult, OperationTarget,
};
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
    #[error(transparent)]
    Audit(#[from] OperationAuditServiceError),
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
    operation_audit: Arc<OperationAuditService>,
}

impl UserKeyCommandService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        catalog: Arc<CatalogService>,
        operation_audit: Arc<OperationAuditService>,
    ) -> Self {
        Self {
            database,
            catalog,
            operation_audit,
        }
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
        actor.mark_command_started();
        let service = self.clone();
        tokio::spawn(async move {
            let result = async {
                let requested = UserKeyPolicy::try_new(max_keys_per_user, expected_revision)
                    .map_err(UserKeyPolicyRepositoryError::from)?;
                let current = UserKeyPolicyRepository::get(&service.database).await?;
                if current.revision() != expected_revision {
                    return Err(UserKeyPolicyRepositoryError::RevisionConflict.into());
                }
                let changed = current.max_keys_per_user() != requested.max_keys_per_user();
                let next = if changed {
                    expected_revision
                        .checked_add(1)
                        .ok_or(UserKeyPolicyRepositoryError::RevisionConflict)?
                } else {
                    expected_revision
                };
                let root = service.operation_audit.prepare(
                    &actor,
                    OperationKind::KeyPolicyUpdate,
                    OperationTarget::KeyPolicy {},
                    AuditSummary::KeyPolicy {
                        max_keys: requested.max_keys_per_user() as u32,
                    },
                    Some(next),
                    OperationLinks::default(),
                )?;
                let audit = cyder_database::operation_audit::DatabaseMutationAudit::new(root)
                    .map_err(OperationAuditServiceError::from)?;
                let policy = UserKeyPolicyRepository::update_audited(
                    &service.database,
                    expected_revision,
                    max_keys_per_user,
                    now_ms,
                    audit.clone(),
                )
                .await?;
                if changed {
                    PreparedMutationAudit::Required(audit)
                        .record_sync_with_service(&service.operation_audit, true)
                        .await;
                }
                Ok(policy)
            }
            .await;
            if let Err(error) = &result {
                if let Some(failure) = key_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::KeyPolicyUpdate,
                            None,
                            OperationPhase::Failed,
                            failure,
                        )
                        .await;
                }
            }
            result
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
        let audit = self.prepare_source(
            &source,
            input.user_id,
            issuance.id(),
            0,
            AuditSummary::Key {
                is_enabled: Some(input.is_enabled),
                credential_changed: true,
            },
        )?;
        let key = UserKeyRepository::issue_with_audit_source(
            &self.database,
            input,
            issuance,
            audit.clone(),
        )
        .await?;
        let synchronized = self.catalog.invalidate_api_key_id(key.id).await;
        self.record_sync(&audit, synchronized.is_ok()).await;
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
        let audit = self.prepare_source(
            &source,
            user_id,
            key_id,
            if changed {
                input
                    .expected_revision
                    .checked_add(1)
                    .ok_or(UserRepositoryError::RevisionConflict)?
            } else {
                input.expected_revision
            },
            AuditSummary::Key {
                is_enabled: Some(input.is_enabled),
                credential_changed: false,
            },
        )?;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;
        let updated_at = input.updated_at;

        let key = match UserKeyRepository::update_metadata_for_user_with_audit_source(
            &self.database,
            user_id,
            key_id,
            input,
            audit.clone(),
        )
        .await
        {
            Ok(key) => key,
            Err(error) => {
                self.recover_uncommitted(key_id, fence).await;
                return Err(error.into());
            }
        };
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
        if changed {
            self.record_sync(&audit, synchronized.is_ok()).await;
        }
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
        let audit = self.prepare_source(
            &source,
            user_id,
            key_id,
            expected_revision
                .checked_add(1)
                .ok_or(UserRepositoryError::RevisionConflict)?,
            AuditSummary::Key {
                is_enabled: None,
                credential_changed: true,
            },
        )?;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;

        let key = match UserKeyRepository::rotate_credential_for_user_with_audit_source(
            &self.database,
            user_id,
            key_id,
            expected_revision,
            issuance,
            now_ms,
            audit.clone(),
        )
        .await
        {
            Ok(key) => key,
            Err(error) => {
                self.recover_uncommitted(key_id, fence).await;
                return Err(error.into());
            }
        };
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
        self.record_sync(&audit, synchronized.is_ok()).await;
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
        let audit = self.prepare_source(
            &source,
            user_id,
            key_id,
            expected_revision
                .checked_add(1)
                .ok_or(UserRepositoryError::RevisionConflict)?,
            AuditSummary::Key {
                is_enabled: Some(false),
                credential_changed: true,
            },
        )?;
        let fence = self
            .catalog
            .begin_api_key_snapshot_mutation(key_id, &old_hash)
            .await;

        if let Err(error) = UserKeyRepository::revoke_with_audit_source(
            &self.database,
            key_id,
            expected_revision,
            now_ms,
            audit.clone(),
        )
        .await
        {
            self.recover_uncommitted(key_id, fence).await;
            return Err(error.into());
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
        self.record_sync(&audit, synchronized.is_ok()).await;
        synchronized
    }

    fn prepare_source(
        &self,
        source: &KeyCommandSource,
        user_id: i64,
        key_id: i64,
        revision: i64,
        summary: AuditSummary,
    ) -> Result<UserKeyAudit, UserKeyCommandError> {
        match source {
            KeyCommandSource::Management { actor, kind } => {
                let root = self.operation_audit.prepare(
                    actor,
                    *kind,
                    OperationTarget::UserKey {
                        user_id,
                        id: key_id,
                    },
                    summary,
                    Some(revision),
                    OperationLinks::default(),
                )?;
                Ok(UserKeyAudit::Management(
                    cyder_database::operation_audit::DatabaseMutationAudit::new(root)
                        .map_err(OperationAuditServiceError::from)?,
                ))
            }
            KeyCommandSource::Personal {
                user_id: actual,
                session_id,
                credential_epoch,
            } if *actual == user_id => Ok(UserKeyAudit::Personal {
                user_id,
                session_id: *session_id,
                credential_epoch: credential_epoch.clone(),
            }),
            #[cfg(test)]
            KeyCommandSource::HistoricalFixture => Ok(UserKeyAudit::HistoricalFixture),
            _ => Err(UserRepositoryError::InvalidKey("personal Key owner mismatch".into()).into()),
        }
    }

    async fn record_sync(&self, source: &UserKeyAudit, synchronized: bool) {
        if let UserKeyAudit::Management(audit) = source {
            PreparedMutationAudit::Required(audit.clone())
                .record_sync_with_service(&self.operation_audit, synchronized)
                .await;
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

pub(crate) fn key_failure(error: &UserKeyCommandError) -> Option<OperationResult> {
    use crate::service::admin::audit::persistence_failure;
    match error {
        UserKeyCommandError::CommittedButUnpublished { .. } => None,
        UserKeyCommandError::Persistence(error) => persistence_failure(error),
        UserKeyCommandError::Repository(UserRepositoryError::Runtime(error)) => {
            persistence_failure(error)
        }
        UserKeyCommandError::Repository(UserRepositoryError::NotFound(_)) => {
            Some(OperationResult::NotFound)
        }
        UserKeyCommandError::Repository(
            UserRepositoryError::RevisionConflict
            | UserRepositoryError::KeyConflict
            | UserRepositoryError::KeyLimitExceeded { .. },
        ) => Some(OperationResult::Conflict),
        UserKeyCommandError::Repository(UserRepositoryError::InvalidKey(_)) => {
            Some(OperationResult::InvalidInput)
        }
        UserKeyCommandError::Policy(UserKeyPolicyRepositoryError::Invalid(_)) => {
            Some(OperationResult::InvalidInput)
        }
        UserKeyCommandError::Policy(UserKeyPolicyRepositoryError::RevisionConflict) => {
            Some(OperationResult::Conflict)
        }
        UserKeyCommandError::Policy(UserKeyPolicyRepositoryError::Runtime(error)) => {
            persistence_failure(error)
        }
        _ => Some(OperationResult::StorageUnavailable),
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
        let service = UserKeyCommandService::new(
            Arc::clone(&runtime),
            Arc::clone(&catalog),
            Arc::new(OperationAuditService::new(Arc::clone(&runtime))),
        );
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
