use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use chrono::Utc;
use cyder_domain::user::{UserGovernanceAdmissionError, UserGovernanceRevision, UserRequestLease};
use uuid::Uuid;

use crate::service::app_state::AppStoreError;

use super::types::{
    UserRuntimePolicy, UserRuntimeSnapshot, UserRuntimeStore, minute_bucket_start,
    retry_after_to_next_minute,
};

pub(super) const DEFAULT_REQUEST_LEASE_TTL: Duration = Duration::from_secs(900);

#[derive(Default)]
struct UserState {
    policy: Option<UserRuntimePolicy>,
    minute_bucket: Option<i64>,
    minute_request_count: u32,
    leases: HashMap<String, i64>,
}

impl UserState {
    fn prune(&mut self, wall_now_ms: i64) {
        self.leases
            .retain(|_, expires_at| *expires_at > wall_now_ms);
    }

    fn snapshot(&self, user_id: i64) -> UserRuntimeSnapshot {
        UserRuntimeSnapshot {
            user_id,
            policy_revision: self.policy.map(|value| value.revision.policy_revision()),
            user_revision: self.policy.map(|value| value.revision.user_revision()),
            is_enabled: self.policy.map(|value| value.is_enabled),
            minute_bucket: self.minute_bucket,
            minute_request_count: self.minute_request_count,
            current_concurrency: u32::try_from(self.leases.len()).unwrap_or(u32::MAX),
        }
    }
}

#[derive(Clone)]
pub struct MemoryUserRuntimeStore {
    inner: Arc<Mutex<HashMap<i64, UserState>>>,
    lease_ttl: Duration,
}

impl Default for MemoryUserRuntimeStore {
    fn default() -> Self {
        Self::with_lease_ttl(DEFAULT_REQUEST_LEASE_TTL)
    }
}

impl MemoryUserRuntimeStore {
    pub fn with_lease_ttl(lease_ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            lease_ttl,
        }
    }
}

#[async_trait]
impl UserRuntimeStore for MemoryUserRuntimeStore {
    fn lease_renewal_interval(&self) -> Duration {
        (self.lease_ttl / 3).max(Duration::from_millis(10))
    }

    async fn publish_policy(&self, policy: UserRuntimePolicy) -> Result<(), AppStoreError> {
        let mut guard = self.inner.lock().map_err(|error| {
            AppStoreError::LockError(format!("User runtime lock poisoned: {error}"))
        })?;
        let state = guard.entry(policy.user_id).or_default();
        match state.policy {
            Some(current)
                if current.revision != policy.revision
                    && current.revision.covers(policy.revision) =>
            {
                Ok(())
            }
            Some(current) if current.revision == policy.revision && current != policy => {
                Err(AppStoreError::CacheError(format!(
                    "User {} has conflicting policy at revision {}",
                    policy.user_id, policy.revision
                )))
            }
            Some(current) if !policy.revision.covers(current.revision) => Err(
                AppStoreError::CacheError("incomparable User and admission revisions".into()),
            ),
            _ => {
                state.policy = Some(policy);
                Ok(())
            }
        }
    }

    async fn snapshot(&self, user_id: i64) -> Result<UserRuntimeSnapshot, AppStoreError> {
        let mut guard = self.inner.lock().map_err(|error| {
            AppStoreError::LockError(format!("User runtime lock poisoned: {error}"))
        })?;
        let state = guard.entry(user_id).or_default();
        state.prune(Utc::now().timestamp_millis());
        Ok(state.snapshot(user_id))
    }

    async fn try_begin(
        &self,
        user_id: i64,
        expected_revision: UserGovernanceRevision,
        now_ms: i64,
    ) -> Result<UserRequestLease, UserGovernanceAdmissionError> {
        let mut guard = self.inner.lock().map_err(|error| {
            UserGovernanceAdmissionError::Internal(format!("User runtime lock poisoned: {error}"))
        })?;
        let state = guard.entry(user_id).or_default();
        let Some(policy) = state.policy else {
            return Err(UserGovernanceAdmissionError::PolicyStale {
                expected_revision,
                cached_revision: None,
            });
        };
        if policy.revision != expected_revision {
            return Err(UserGovernanceAdmissionError::PolicyStale {
                expected_revision,
                cached_revision: Some(policy.revision),
            });
        }
        if !policy.is_enabled {
            return Err(UserGovernanceAdmissionError::Disabled);
        }
        let wall_now_ms = Utc::now().timestamp_millis();
        state.prune(wall_now_ms);
        let bucket = minute_bucket_start(now_ms);
        if state.minute_bucket.is_none_or(|current| bucket > current) {
            state.minute_bucket = Some(bucket);
            state.minute_request_count = 0;
        }
        let current = state.minute_request_count;
        if let Some(limit) = policy.governance.rate_limit_rpm() {
            if current >= limit as u32 {
                return Err(UserGovernanceAdmissionError::RateLimited {
                    limit,
                    current,
                    retry_after: retry_after_to_next_minute(now_ms),
                });
            }
        }
        let concurrency = u32::try_from(state.leases.len()).unwrap_or(u32::MAX);
        if let Some(limit) = policy.governance.max_concurrent_requests() {
            if concurrency >= limit as u32 {
                return Err(UserGovernanceAdmissionError::ConcurrencyLimited {
                    limit,
                    current: concurrency,
                });
            }
        }
        let lease = UserRequestLease::try_new(user_id, Uuid::new_v4().to_string())
            .map_err(|error| UserGovernanceAdmissionError::Internal(error.to_string()))?;
        let ttl_ms = i64::try_from(self.lease_ttl.as_millis()).unwrap_or(i64::MAX);
        state.leases.insert(
            lease.lease_id().to_owned(),
            wall_now_ms.saturating_add(ttl_ms),
        );
        state.minute_request_count = current.saturating_add(1);
        Ok(lease)
    }

    async fn release(&self, lease: &UserRequestLease) -> Result<(), AppStoreError> {
        let mut guard = self.inner.lock().map_err(|error| {
            AppStoreError::LockError(format!("User runtime lock poisoned: {error}"))
        })?;
        if let Some(state) = guard.get_mut(&lease.user_id()) {
            state.leases.remove(lease.lease_id());
        }
        Ok(())
    }

    async fn renew(&self, lease: &UserRequestLease) -> Result<bool, AppStoreError> {
        let mut guard = self.inner.lock().map_err(|error| {
            AppStoreError::LockError(format!("User runtime lock poisoned: {error}"))
        })?;
        let Some(state) = guard.get_mut(&lease.user_id()) else {
            return Ok(false);
        };
        let now = Utc::now().timestamp_millis();
        state.prune(now);
        let Some(expires_at) = state.leases.get_mut(lease.lease_id()) else {
            return Ok(false);
        };
        let ttl_ms = i64::try_from(self.lease_ttl.as_millis()).unwrap_or(i64::MAX);
        *expires_at = now.saturating_add(ttl_ms);
        Ok(true)
    }
}
