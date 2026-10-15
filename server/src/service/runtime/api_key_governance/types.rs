use async_trait::async_trait;

use crate::service::app_state::AppStoreError;
use crate::service::cache::types::HistoricalCacheApiKey as CacheApiKey;
use cyder_domain::api_key::{
    ApiKeyGovernanceAdmissionError, ApiKeyGovernancePolicy, ApiKeyGovernanceSnapshot,
    ApiKeyRequestLease, ApiKeyRollupBaseline,
};

pub(crate) fn governance_policy(api_key: &CacheApiKey) -> ApiKeyGovernancePolicy {
    ApiKeyGovernancePolicy {
        api_key_id: api_key.id,
        rate_limit_rpm: api_key.rate_limit_rpm,
        max_concurrent_requests: api_key.max_concurrent_requests,
        quota_daily_requests: api_key.quota_daily_requests,
        quota_daily_tokens: api_key.quota_daily_tokens,
        quota_monthly_tokens: api_key.quota_monthly_tokens,
    }
}

#[async_trait]
pub(crate) trait ApiKeyRuntimeStore: Send + Sync {
    async fn snapshot(&self, api_key_id: i64) -> Result<ApiKeyGovernanceSnapshot, AppStoreError>;
    async fn snapshots(&self) -> Result<Vec<ApiKeyGovernanceSnapshot>, AppStoreError>;
    async fn try_begin_request(
        &self,
        api_key: &CacheApiKey,
        now_ms: i64,
        baseline: &ApiKeyRollupBaseline,
    ) -> Result<Option<ApiKeyRequestLease>, ApiKeyGovernanceAdmissionError>;
    async fn release_request_lease(&self, lease: &ApiKeyRequestLease) -> Result<(), AppStoreError>;
    async fn reconcile_rollup_baseline(
        &self,
        api_key_id: i64,
        baseline: &ApiKeyRollupBaseline,
    ) -> Result<(), AppStoreError>;
}
