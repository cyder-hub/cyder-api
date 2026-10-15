use async_trait::async_trait;
use cyder_domain::user::{
    UserAdmissionPolicy, UserGovernanceAdmissionError, UserGovernancePolicy,
    UserGovernanceRevision, UserRequestLease, UserRoot,
};

use crate::service::app_state::AppStoreError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserRuntimePolicy {
    pub user_id: i64,
    pub revision: UserGovernanceRevision,
    pub is_enabled: bool,
    pub governance: UserGovernancePolicy,
}

impl UserRuntimePolicy {
    pub fn from_user(user: &UserRoot, admission: &UserAdmissionPolicy) -> Self {
        Self {
            user_id: user.id(),
            revision: UserGovernanceRevision::try_new(user.revision(), admission.revision())
                .expect("validated persisted revisions"),
            is_enabled: user.is_enabled(),
            governance: admission.governance(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRuntimeSnapshot {
    pub user_id: i64,
    pub policy_revision: Option<i64>,
    pub user_revision: Option<i64>,
    pub is_enabled: Option<bool>,
    pub minute_bucket: Option<i64>,
    pub minute_request_count: u32,
    pub current_concurrency: u32,
}

impl UserRuntimeSnapshot {
    pub fn revision(&self) -> Option<UserGovernanceRevision> {
        UserGovernanceRevision::try_new(self.user_revision?, self.policy_revision?).ok()
    }
}

#[async_trait]
pub(crate) trait UserRuntimeStore: Send + Sync {
    fn lease_renewal_interval(&self) -> std::time::Duration;
    async fn publish_policy(&self, policy: UserRuntimePolicy) -> Result<(), AppStoreError>;
    async fn snapshot(&self, user_id: i64) -> Result<UserRuntimeSnapshot, AppStoreError>;
    async fn try_begin(
        &self,
        user_id: i64,
        expected_revision: UserGovernanceRevision,
        now_ms: i64,
    ) -> Result<UserRequestLease, UserGovernanceAdmissionError>;
    async fn release(&self, lease: &UserRequestLease) -> Result<(), AppStoreError>;
    async fn renew(&self, lease: &UserRequestLease) -> Result<bool, AppStoreError>;
}

pub(crate) fn minute_bucket_start(now_ms: i64) -> i64 {
    now_ms.div_euclid(60_000).saturating_mul(60_000)
}

pub(crate) fn retry_after_to_next_minute(now_ms: i64) -> std::time::Duration {
    let remaining = minute_bucket_start(now_ms)
        .saturating_add(60_000)
        .saturating_sub(now_ms)
        .max(1);
    std::time::Duration::from_millis(remaining as u64)
}
