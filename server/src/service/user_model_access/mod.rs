//! Trusted, process-local User group access state. Database rows are the
//! authority; reads never repair a stale snapshot as a side effect.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::service::cache::types::CacheApiKey;
use cyder_database::{
    runtime::DatabaseRuntime,
    user::UserKeyRepository,
    user_group::{GroupAccessSnapshot, UserGroupRepository, UserGroupRepositoryError},
};
use cyder_domain::user_group::{
    ModelAccessDecision, ModelAccessTarget, evaluate_user_model_access,
};
use thiserror::Error;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// Process-local equality token; it is never persisted or ordered by consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AccessStateId {
    boot: uuid::Uuid,
    generation: u64,
}
impl std::fmt::Display for AccessStateId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.boot, self.generation)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishedGroupAccessSnapshot {
    pub access_state_id: AccessStateId,
    graph: GroupAccessSnapshot,
}
impl std::ops::Deref for PublishedGroupAccessSnapshot {
    type Target = GroupAccessSnapshot;
    fn deref(&self) -> &Self::Target {
        &self.graph
    }
}
#[cfg(test)]
impl std::ops::DerefMut for PublishedGroupAccessSnapshot {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.graph
    }
}
impl PublishedGroupAccessSnapshot {
    #[cfg(test)]
    pub(crate) fn for_test(graph: GroupAccessSnapshot, generation: u64) -> Self {
        Self {
            access_state_id: AccessStateId {
                boot: uuid::Uuid::new_v4(),
                generation,
            },
            graph,
        }
    }
}

#[derive(Clone)]
enum PublishedState {
    Trusted(Arc<PublishedGroupAccessSnapshot>),
    Mutating,
    Stale,
}

pub(crate) struct UserModelAccessService {
    database: Arc<DatabaseRuntime>,
    boot: uuid::Uuid,
    generation: AtomicU64,
    admission: Arc<RwLock<()>>,
    published: RwLock<PublishedState>,
    #[cfg(test)]
    fail_next_publication: std::sync::atomic::AtomicBool,
}

pub(crate) struct UserModelAccessLease {
    snapshot: Arc<PublishedGroupAccessSnapshot>,
    _admission: OwnedRwLockReadGuard<()>,
}

impl UserModelAccessLease {
    pub(crate) fn access_state_id(&self) -> AccessStateId {
        self.snapshot.access_state_id
    }

    pub(crate) fn snapshot(&self) -> &PublishedGroupAccessSnapshot {
        &self.snapshot
    }

    pub(crate) fn evaluate(&self, user_id: i64, target: ModelAccessTarget) -> ModelAccessDecision {
        evaluate_user_model_access(
            user_id,
            &self.snapshot.members,
            &self.snapshot.groups,
            target,
        )
    }
}

pub(crate) struct UserModelAccessMutationFence {
    _admission: OwnedRwLockWriteGuard<()>,
}

#[derive(Debug, Error)]
pub(crate) enum UserModelAccessError {
    #[error("User model access is unavailable ({0})")]
    Unavailable(&'static str),
    #[error("User model access snapshot could not be loaded: {0}")]
    Repository(#[from] UserGroupRepositoryError),
    #[error("group access change committed but its runtime snapshot was not published")]
    CommittedButUnpublished,
    #[error("API key owner could not be resolved: {0}")]
    OwnerLookup(String),
    #[error("API key owner is unavailable")]
    OwnerUnavailable,
}

impl UserModelAccessService {
    pub(crate) async fn new(database: Arc<DatabaseRuntime>) -> Result<Self, UserModelAccessError> {
        let boot = uuid::Uuid::new_v4();
        let snapshot = Arc::new(PublishedGroupAccessSnapshot {
            access_state_id: AccessStateId {
                boot,
                generation: 0,
            },
            graph: UserGroupRepository::load_snapshot(&database).await?,
        });
        Ok(Self {
            database,
            boot,
            generation: AtomicU64::new(0),
            admission: Arc::new(RwLock::new(())),
            published: RwLock::new(PublishedState::Trusted(snapshot)),
            #[cfg(test)]
            fail_next_publication: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// The first-stage test fixtures intentionally stop before the group
    /// migration. They may keep an unavailable access owner until upgraded.
    #[cfg(test)]
    pub(crate) fn unavailable_for_legacy_fixture(database: Arc<DatabaseRuntime>) -> Self {
        Self {
            database,
            boot: uuid::Uuid::new_v4(),
            generation: AtomicU64::new(0),
            admission: Arc::new(RwLock::new(())),
            published: RwLock::new(PublishedState::Stale),
            fail_next_publication: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub(crate) async fn trusted_lease(&self) -> Result<UserModelAccessLease, UserModelAccessError> {
        let admission = Arc::clone(&self.admission).read_owned().await;
        let snapshot = match &*self.published.read().await {
            PublishedState::Trusted(snapshot) => Arc::clone(snapshot),
            PublishedState::Mutating => return Err(UserModelAccessError::Unavailable("mutating")),
            PublishedState::Stale => return Err(UserModelAccessError::Unavailable("stale")),
        };
        Ok(UserModelAccessLease {
            snapshot,
            _admission: admission,
        })
    }

    /// Resolve current Key ownership while holding the group read fence. A
    /// cached Key ACL is never consulted, including for administrator-issued Keys.
    pub(crate) async fn trusted_key_lease(
        &self,
        api_key: &CacheApiKey,
    ) -> Result<(UserModelAccessLease, i64), UserModelAccessError> {
        let lease = self.trusted_lease().await?;
        let owner = UserKeyRepository::get_by_hash(&self.database, &api_key.api_key_hash)
            .await
            .map_err(|error| UserModelAccessError::OwnerLookup(error.to_string()))?
            .filter(|key| key.id == api_key.id)
            .ok_or(UserModelAccessError::OwnerUnavailable)?;
        Ok((lease, owner.user_id))
    }

    /// Static explain uses only the published snapshot; it never reloads,
    /// decrypts a credential, or sends a provider request.
    pub(crate) async fn explain(
        &self,
        user_id: i64,
        target: ModelAccessTarget,
    ) -> Result<(AccessStateId, ModelAccessDecision), UserModelAccessError> {
        let lease = self.trusted_lease().await?;
        Ok((lease.access_state_id(), lease.evaluate(user_id, target)))
    }

    pub(crate) async fn begin_mutation(
        &self,
    ) -> Result<UserModelAccessMutationFence, UserModelAccessError> {
        self.begin_fence(false).await
    }

    async fn begin_fence(
        &self,
        allow_recovery: bool,
    ) -> Result<UserModelAccessMutationFence, UserModelAccessError> {
        let admission = Arc::clone(&self.admission).write_owned().await;
        let mut state = self.published.write().await;
        match &*state {
            PublishedState::Trusted(_) => {}
            PublishedState::Stale | PublishedState::Mutating if allow_recovery => {}
            PublishedState::Stale => return Err(UserModelAccessError::Unavailable("stale")),
            PublishedState::Mutating => return Err(UserModelAccessError::Unavailable("mutating")),
        }
        *state = PublishedState::Mutating;
        drop(state);
        Ok(UserModelAccessMutationFence {
            _admission: admission,
        })
    }

    /// Call after the database transaction committed. A failed publication
    /// retains a stale state, so later admissions cannot reuse old grants.
    pub(crate) async fn finish_committed(
        &self,
        fence: UserModelAccessMutationFence,
    ) -> Result<AccessStateId, UserModelAccessError> {
        let loaded = self.load_authoritative().await;
        let result = match loaded {
            Ok(snapshot) => {
                let revision = match self.publish(snapshot).await {
                    Ok(id) => id,
                    Err(error) => {
                        *self.published.write().await = PublishedState::Stale;
                        crate::warn_event!(
                            "user_model_access.publish_failed",
                            committed = true,
                            failure_reason = error.to_string()
                        );
                        drop(fence);
                        return Err(UserModelAccessError::CommittedButUnpublished);
                    }
                };
                crate::info_event!(
                    "user_model_access.published",
                    access_state_id = revision.to_string()
                );
                Ok(revision)
            }
            Err(error) => {
                *self.published.write().await = PublishedState::Stale;
                crate::warn_event!(
                    "user_model_access.publish_failed",
                    committed = true,
                    failure_reason = error.to_string(),
                );
                Err(UserModelAccessError::CommittedButUnpublished)
            }
        };
        drop(fence);
        result
    }

    /// Rollback is followed by a fresh authoritative load. If that also
    /// fails, the owner remains fail-closed until explicit recovery.
    pub(crate) async fn finish_uncommitted(
        &self,
        fence: UserModelAccessMutationFence,
    ) -> Result<AccessStateId, UserModelAccessError> {
        let result = self.load_authoritative().await;
        let result = match result {
            Ok(snapshot) => {
                let revision = match self.publish(snapshot).await {
                    Ok(id) => id,
                    Err(error) => {
                        *self.published.write().await = PublishedState::Stale;
                        drop(fence);
                        return Err(error);
                    }
                };
                crate::info_event!(
                    "user_model_access.rollback_recovered",
                    access_state_id = revision.to_string()
                );
                Ok(revision)
            }
            Err(error) => {
                *self.published.write().await = PublishedState::Stale;
                crate::warn_event!(
                    "user_model_access.rollback_recovery_failed",
                    failure_reason = error.to_string()
                );
                Err(UserModelAccessError::Repository(error))
            }
        };
        drop(fence);
        result
    }

    pub(crate) async fn recover(&self) -> Result<AccessStateId, UserModelAccessError> {
        let fence = self.begin_fence(true).await?;
        self.finish_uncommitted(fence).await
    }

    async fn publish(
        &self,
        graph: GroupAccessSnapshot,
    ) -> Result<AccessStateId, UserModelAccessError> {
        let old = self
            .generation
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
                generation.checked_add(1)
            })
            .map_err(|_| UserModelAccessError::Unavailable("publication_generation_exhausted"))?;
        let access_state_id = AccessStateId {
            boot: self.boot,
            generation: old + 1,
        };
        *self.published.write().await =
            PublishedState::Trusted(Arc::new(PublishedGroupAccessSnapshot {
                access_state_id,
                graph,
            }));
        Ok(access_state_id)
    }

    async fn load_authoritative(&self) -> Result<GroupAccessSnapshot, UserGroupRepositoryError> {
        #[cfg(test)]
        if self
            .fail_next_publication
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(UserGroupRepositoryError::Inconsistent);
        }
        UserGroupRepository::load_snapshot(&self.database).await
    }

    #[cfg(test)]
    pub(crate) fn fail_next_publication_for_test(&self) {
        self.fail_next_publication
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests;
