use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use chrono::Utc;
#[cfg(test)]
use cyder_database::credit_replenishment::CreditReplenishmentRepositoryError;
use cyder_database::{
    runtime::DatabaseRuntime,
    user::{UserRepository, UserRepositoryError, UserUpdateResult},
};
use cyder_domain::user::{
    UserGovernanceAdmissionError, UserGovernanceRevision, UserKeyOwnership, UserRequestLease,
    UserUpdateDraft,
};
use thiserror::Error;
use tokio::sync::RwLock;

use crate::service::app_state::AppStoreError;
use crate::service::redis::RedisPool;

use super::{
    lease_guard::UserRequestLeaseGuard,
    memory_store::MemoryUserRuntimeStore,
    redis_store::RedisUserRuntimeStore,
    types::{UserRuntimePolicy, UserRuntimeSnapshot, UserRuntimeStore},
};

pub(crate) trait UserGovernanceClock: Send + Sync {
    fn now_ms(&self) -> i64;
}

struct UtcUserGovernanceClock;

impl UserGovernanceClock for UtcUserGovernanceClock {
    fn now_ms(&self) -> i64 {
        Utc::now().timestamp_millis()
    }
}

#[derive(Debug, Error)]
pub enum UserPolicyUpdateError {
    #[error(transparent)]
    Repository(#[from] UserRepositoryError),
    #[cfg(test)]
    #[error(transparent)]
    Replenishment(#[from] CreditReplenishmentRepositoryError),
    #[error(
        "User {user_id} revision {revision} committed but runtime policy was not published: {cause}"
    )]
    CommittedButUnpublished {
        user_id: i64,
        revision: UserGovernanceRevision,
        cause: String,
    },
}

/// Candidate runtime owner. The read/write fence linearizes admissions with
/// Manager policy commits in this process. A failed publish leaves an explicit
/// local fence; Redis or Memory revision checks independently reject stale
/// snapshots after restart or concurrent cache backfill.
pub struct UserGovernanceService {
    database: Arc<DatabaseRuntime>,
    timezone: chrono_tz::Tz,
    store: Arc<dyn UserRuntimeStore>,
    clock: Arc<dyn UserGovernanceClock>,
    policy_fence: RwLock<()>,
    unpublished: Mutex<HashMap<i64, UserGovernanceRevision>>,
}

impl UserGovernanceService {
    pub fn with_timezone(mut self, timezone: chrono_tz::Tz) -> Self {
        self.timezone = timezone;
        self
    }
    pub fn new_memory(database: Arc<DatabaseRuntime>) -> Self {
        Self::new_with_store(database, Arc::new(MemoryUserRuntimeStore::default()))
    }

    pub fn new_redis(
        database: Arc<DatabaseRuntime>,
        pool: RedisPool,
        key_prefix: String,
        lease_ttl: std::time::Duration,
        state_ttl: std::time::Duration,
    ) -> Self {
        Self::new_with_store(
            database,
            Arc::new(RedisUserRuntimeStore::new(
                pool, key_prefix, lease_ttl, state_ttl,
            )),
        )
    }

    pub(crate) fn new_with_store(
        database: Arc<DatabaseRuntime>,
        store: Arc<dyn UserRuntimeStore>,
    ) -> Self {
        Self::new_with_clock(database, store, Arc::new(UtcUserGovernanceClock))
    }

    pub(crate) fn new_with_clock(
        database: Arc<DatabaseRuntime>,
        store: Arc<dyn UserRuntimeStore>,
        clock: Arc<dyn UserGovernanceClock>,
    ) -> Self {
        Self {
            database,
            timezone: chrono_tz::UTC,
            store,
            clock,
            policy_fence: RwLock::new(()),
            unpublished: Mutex::new(HashMap::new()),
        }
    }

    pub async fn snapshot(&self, user_id: i64) -> Result<UserRuntimeSnapshot, AppStoreError> {
        self.store.snapshot(user_id).await
    }

    #[cfg(test)]
    pub async fn update_user(
        &self,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserUpdateResult, UserPolicyUpdateError> {
        self.write_user_policy(UserRepository::update_in_timezone(
            self.database.as_ref(),
            user_id,
            expected_revision,
            now,
            draft,
            self.timezone,
        ))
        .await
    }

    pub(crate) async fn update_user_audited(
        &self,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
        audit: cyder_database::operation_audit::DatabaseMutationAudit,
    ) -> Result<UserUpdateResult, UserPolicyUpdateError> {
        self.write_user_policy(UserRepository::update_authenticated_audited(
            self.database.as_ref(),
            user_id,
            expected_revision,
            now,
            draft,
            self.timezone,
            audit,
        ))
        .await
    }

    async fn write_user_policy(
        &self,
        write: impl std::future::Future<Output = Result<UserUpdateResult, UserRepositoryError>>,
    ) -> Result<UserUpdateResult, UserPolicyUpdateError> {
        let _fence = self.policy_fence.write().await;
        let updated = write.await?;
        let user_id = updated.user.id();
        let revision = UserGovernanceRevision::try_new(
            updated.user.revision(),
            updated.admission_policy.revision(),
        )
        .expect("validated persisted revisions");
        if let Err(error) = self
            .store
            .publish_policy(UserRuntimePolicy::from_user(
                &updated.user,
                &updated.admission_policy,
            ))
            .await
        {
            self.unpublished
                .lock()
                .map_err(|poison| UserPolicyUpdateError::CommittedButUnpublished {
                    user_id,
                    revision,
                    cause: format!("policy fence lock poisoned: {poison}"),
                })?
                .insert(user_id, revision);
            return Err(UserPolicyUpdateError::CommittedButUnpublished {
                user_id,
                revision,
                cause: error.to_string(),
            });
        }
        self.unpublished
            .lock()
            .map_err(|poison| UserPolicyUpdateError::CommittedButUnpublished {
                user_id,
                revision,
                cause: format!("policy fence lock poisoned: {poison}"),
            })?
            .remove(&user_id);
        Ok(updated)
    }

    /// Re-publishes the committed database state after a failed runtime write.
    pub async fn reconcile_user(&self, user_id: i64) -> Result<(), AppStoreError> {
        let _fence = self.policy_fence.write().await;
        let user = UserRepository::get(self.database.as_ref(), user_id)
            .await
            .map_err(|error| AppStoreError::DatabaseError(error.to_string()))?;
        self.store
            .publish_policy(UserRuntimePolicy::from_user(
                &user.user,
                &user.admission_policy,
            ))
            .await?;
        self.unpublished
            .lock()
            .map_err(|error| {
                AppStoreError::LockError(format!("User publication fence poisoned: {error}"))
            })?
            .remove(&user_id);
        Ok(())
    }

    /// `ownership` must come from the authenticated Key lookup; downstream
    /// supplied user IDs are never an admission input.
    pub async fn try_begin_for_key(
        &self,
        ownership: UserKeyOwnership,
    ) -> Result<UserRequestLease, UserGovernanceAdmissionError> {
        let _fence = self.policy_fence.read().await;
        let user_id = ownership.user_id();
        let pending_revision = self
            .unpublished
            .lock()
            .map_err(|error| {
                UserGovernanceAdmissionError::Internal(format!(
                    "User publication fence poisoned: {error}"
                ))
            })?
            .get(&user_id)
            .copied();
        if let Some(expected_revision) = pending_revision {
            let cached_revision = self
                .store
                .snapshot(user_id)
                .await
                .map_err(|error| UserGovernanceAdmissionError::Internal(error.to_string()))?
                .revision();
            return Err(UserGovernanceAdmissionError::PolicyStale {
                expected_revision,
                cached_revision,
            });
        }
        let user = UserRepository::get(self.database.as_ref(), user_id)
            .await
            .map_err(|error| {
                UserGovernanceAdmissionError::Internal(format!(
                    "failed to load User {user_id}: {error}"
                ))
            })?;
        let policy = UserRuntimePolicy::from_user(&user.user, &user.admission_policy);
        let cached = self
            .store
            .snapshot(user_id)
            .await
            .map_err(|error| UserGovernanceAdmissionError::Internal(error.to_string()))?;
        if cached.revision() != Some(policy.revision) {
            self.store.publish_policy(policy).await.map_err(|error| {
                UserGovernanceAdmissionError::Internal(format!(
                    "failed to publish User policy: {error}"
                ))
            })?;
        }
        self.store
            .try_begin(user_id, policy.revision, self.clock.now_ms())
            .await
    }

    pub async fn release(&self, lease: &UserRequestLease) -> Result<(), AppStoreError> {
        self.store.release(lease).await
    }

    pub async fn begin_guard(
        self: &Arc<Self>,
        ownership: UserKeyOwnership,
    ) -> Result<UserRequestLeaseGuard, UserGovernanceAdmissionError> {
        let lease = self.try_begin_for_key(ownership).await?;
        Ok(UserRequestLeaseGuard::new(Arc::clone(self), lease))
    }

    pub(crate) fn lease_renewal_interval(&self) -> std::time::Duration {
        self.store.lease_renewal_interval()
    }

    pub(crate) async fn renew_lease(
        &self,
        lease: &UserRequestLease,
    ) -> Result<bool, AppStoreError> {
        self.store.renew(lease).await
    }
}
