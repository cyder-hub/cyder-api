use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;

use crate::service::app_state::AppStoreError;
use crate::service::cache::types::CacheApiKey;
use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
use cyder_database::error::PersistenceError;
use cyder_database::query_v2::QueryV2Repository;
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::api_key::{
    ApiKeyAuthenticationState, ApiKeyGovernanceAdmissionError, ApiKeyGovernanceSnapshot,
    ApiKeyRequestLease, ApiKeyRollupBaseline, classify_api_key_authentication, day_bucket_start,
    hash_api_key, month_bucket_start,
};

use super::memory_store::MemoryApiKeyRuntimeStore;
use super::types::ApiKeyRuntimeStore;

pub(crate) trait ApiKeyGovernanceClock: Send + Sync {
    fn now_ms(&self) -> i64;
}

#[derive(Debug, Default)]
pub(crate) struct UtcApiKeyGovernanceClock;

impl ApiKeyGovernanceClock for UtcApiKeyGovernanceClock {
    fn now_ms(&self) -> i64 {
        Utc::now().timestamp_millis()
    }
}

#[cfg(test)]
#[derive(Debug)]
pub(crate) struct FixedApiKeyGovernanceClock {
    now_ms: i64,
}

#[cfg(test)]
impl FixedApiKeyGovernanceClock {
    pub(crate) const fn new(now_ms: i64) -> Self {
        Self { now_ms }
    }
}

#[cfg(test)]
impl ApiKeyGovernanceClock for FixedApiKeyGovernanceClock {
    fn now_ms(&self) -> i64 {
        self.now_ms
    }
}

pub struct ApiKeyGovernanceService {
    database: Arc<DatabaseRuntime>,
    store: Arc<dyn ApiKeyRuntimeStore>,
    clock: Arc<dyn ApiKeyGovernanceClock>,
}

impl ApiKeyGovernanceService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, store: Arc<dyn ApiKeyRuntimeStore>) -> Self {
        Self::new_with_clock(database, store, Arc::new(UtcApiKeyGovernanceClock))
    }

    pub(crate) fn new_with_clock(
        database: Arc<DatabaseRuntime>,
        store: Arc<dyn ApiKeyRuntimeStore>,
        clock: Arc<dyn ApiKeyGovernanceClock>,
    ) -> Self {
        Self {
            database,
            store,
            clock,
        }
    }

    pub fn new_memory(database: Arc<DatabaseRuntime>) -> Self {
        Self::new(database, Arc::new(MemoryApiKeyRuntimeStore::default()))
    }

    #[cfg(test)]
    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
    }

    async fn load_api_key_rollup_baseline(
        &self,
        api_key_id: i64,
        timestamp_ms: i64,
    ) -> Result<ApiKeyRollupBaseline, AppStoreError> {
        QueryV2Repository::load_api_key_quota_baseline(&self.database, api_key_id, timestamp_ms)
            .await
            .map_err(|error| {
                AppStoreError::DatabaseError(format!(
                    "failed to load API key {api_key_id} quota baseline: {error:?}"
                ))
            })
    }

    async fn rollup_baseline_for_store(
        &self,
        api_key_id: i64,
        timestamp_ms: i64,
    ) -> Result<ApiKeyRollupBaseline, AppStoreError> {
        let day_bucket = day_bucket_start(timestamp_ms);
        let month_bucket = month_bucket_start(timestamp_ms);
        let snapshot = self.store.snapshot(api_key_id).await?;

        if snapshot.day_bucket == Some(day_bucket) && snapshot.month_bucket == Some(month_bucket) {
            return Ok(ApiKeyRollupBaseline {
                day_bucket,
                month_bucket,
                ..ApiKeyRollupBaseline::default()
            });
        }

        self.load_api_key_rollup_baseline(api_key_id, timestamp_ms)
            .await
    }

    pub async fn get_api_key_governance_snapshot(
        &self,
        api_key_id: i64,
    ) -> Result<ApiKeyGovernanceSnapshot, AppStoreError> {
        self.sync_api_key_rollup(api_key_id, self.clock.now_ms())
            .await?;
        self.store.snapshot(api_key_id).await
    }

    pub async fn classify_api_key_secret(
        &self,
        secret: &str,
    ) -> Result<ApiKeyAuthenticationState, AppStoreError> {
        let secret_hash = hash_api_key(secret);
        match cyder_database::api_key::ApiKeyRepository::get_by_hash(&self.database, &secret_hash)
            .await
        {
            Ok(Some(api_key)) => Ok(classify_api_key_authentication(
                &api_key,
                self.clock.now_ms(),
            )),
            Ok(None) | Err(PersistenceError::NotFound(_)) => {
                Ok(ApiKeyAuthenticationState::InvalidOrDeleted)
            }
            Err(error) => Err(AppStoreError::DatabaseError(format!(
                "failed to classify API key authentication state: {error:?}"
            ))),
        }
    }

    pub async fn list_api_key_governance_snapshots(
        &self,
    ) -> Result<Vec<ApiKeyGovernanceSnapshot>, AppStoreError> {
        self.reconcile_current_rollups().await?;
        self.store.snapshots().await
    }

    pub async fn try_admit_api_key_governance(
        &self,
        api_key: &CacheApiKey,
    ) -> Result<(), ApiKeyGovernanceAdmissionError> {
        let now_ms = self.clock.now_ms();
        let baseline = self
            .rollup_baseline_for_store(api_key.id, now_ms)
            .await
            .map_err(|err| ApiKeyGovernanceAdmissionError::Internal(err.to_string()))?;

        let mut api_key_without_concurrency = api_key.clone();
        api_key_without_concurrency.max_concurrent_requests = None;
        let _ = self
            .store
            .try_begin_request(&api_key_without_concurrency, now_ms, &baseline)
            .await?;
        Ok(())
    }

    pub async fn try_begin_api_key_request(
        &self,
        api_key: &CacheApiKey,
    ) -> Result<Option<ApiKeyRequestLease>, ApiKeyGovernanceAdmissionError> {
        let now_ms = self.clock.now_ms();
        let baseline = self
            .rollup_baseline_for_store(api_key.id, now_ms)
            .await
            .map_err(|err| ApiKeyGovernanceAdmissionError::Internal(err.to_string()))?;
        self.store
            .try_begin_request(api_key, now_ms, &baseline)
            .await
    }

    pub async fn release_api_key_request_lease(
        &self,
        lease: ApiKeyRequestLease,
    ) -> Result<(), AppStoreError> {
        self.store.release_request_lease(&lease).await
    }

    pub(crate) async fn sync_api_key_rollup(
        &self,
        api_key_id: i64,
        occurred_at: i64,
    ) -> Result<(), AppStoreError> {
        let baseline = self
            .load_api_key_rollup_baseline(api_key_id, occurred_at)
            .await?;
        self.store
            .reconcile_rollup_baseline(api_key_id, &baseline)
            .await
    }

    pub(crate) async fn reconcile_current_rollups(&self) -> Result<usize, AppStoreError> {
        let now_ms = self.clock.now_ms();
        let rows = QueryV2Repository::list_current_api_key_quota_rollups(&self.database, now_ms)
            .await
            .map_err(|error| {
                AppStoreError::DatabaseError(format!(
                    "failed to list current API key quota rollups: {error:?}"
                ))
            })?;
        let mut rows_by_api_key = BTreeMap::new();
        for row in rows {
            rows_by_api_key
                .entry(row.api_key_id)
                .or_insert_with(Vec::new)
                .push(row);
        }
        let reconciled = rows_by_api_key.len();
        for (api_key_id, rows) in rows_by_api_key {
            let baseline =
                ApiKeyRollupBaseline::from_rollups(api_key_id, now_ms, &rows).map_err(|error| {
                    AppStoreError::DatabaseError(format!(
                        "invalid current API key {api_key_id} quota rollup: {error}"
                    ))
                })?;
            self.store
                .reconcile_rollup_baseline(api_key_id, &baseline)
                .await?;
        }
        Ok(reconciled)
    }
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for ApiKeyGovernanceService {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        self.sync_api_key_rollup(context.api_key_id, context.completed_at)
            .await
            .map_err(|_error| {
                crate::warn_event!(
                    "api_key_governance.rollup_sync_failed",
                    request_id = &context.request_id,
                    request_record_id = context.request_record_id,
                    api_key_id = context.api_key_id,
                );
                RequestRecordPersistedSinkError::IngestFailed
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::memory_store::MemoryApiKeyRuntimeStore;
    use super::*;
    use crate::service::cache::types::CacheApiKey;
    use cyder_database::TestDatabase;
    use cyder_domain::enums::Action;

    fn key() -> CacheApiKey {
        CacheApiKey {
            id: 42,
            version_id: 420,
            credential_id: 421,
            revision: 0,
            api_key_hash: "hash".into(),
            key_prefix: "cyder".into(),
            key_last4: "1234".into(),
            name: "runtime".into(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: Some(5),
            max_concurrent_requests: Some(1),
            quota_daily_requests: Some(20),
            quota_daily_tokens: Some(200),
            quota_monthly_tokens: Some(500),
            acl_rules: Vec::new(),
        }
    }

    #[tokio::test]
    async fn admission_does_not_consume_a_concurrency_lease() {
        let database = TestDatabase::new_sqlite_default("r102-governance.sqlite").await;
        let service = ApiKeyGovernanceService::new_with_clock(
            database.runtime(),
            Arc::new(MemoryApiKeyRuntimeStore::default()),
            Arc::new(FixedApiKeyGovernanceClock::new(1_785_760_499_999)),
        );
        service.try_admit_api_key_governance(&key()).await.unwrap();
        let snapshot = service.get_api_key_governance_snapshot(42).await.unwrap();
        assert_eq!(snapshot.current_concurrency, 0);
        assert_eq!(snapshot.daily_request_count, 1);
    }
}
