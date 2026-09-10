use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;

use crate::service::app_state::AppStoreError;
use crate::service::cache::types::CacheApiKey;
use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
use cyder_database::api_key_rollup::ApiKeyQuotaRollupRepository;
use cyder_database::error::PersistenceError;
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
        ApiKeyQuotaRollupRepository::load_baseline(&self.database, api_key_id, timestamp_ms)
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
        let rows = ApiKeyQuotaRollupRepository::list_current_rows(&self.database, now_ms)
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
    use super::{ApiKeyGovernanceService, FixedApiKeyGovernanceClock};
    use crate::service::app_state::AppStoreError;
    use crate::service::cache::types::CacheApiKey;
    use cyder_database::TestDatabase;
    use cyder_database::api_key::CreateApiKeyPayload;
    use cyder_domain::api_key::{
        ApiKeyGovernanceAdmissionError, ApiKeyQuotaRollup, ApiKeyQuotaWindowKind, day_bucket_start,
        month_bucket_start,
    };
    use cyder_domain::enums::Action;
    use std::{sync::Arc, time::Duration};

    fn cache_api_key(id: i64) -> CacheApiKey {
        CacheApiKey {
            id,
            version_id: id * 10,
            credential_id: id * 10 + 1,
            revision: 0,
            api_key_hash: "hash".to_string(),
            key_prefix: "cyder-prefix".to_string(),
            key_last4: "1234".to_string(),
            name: "runtime".to_string(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: Some(5),
            max_concurrent_requests: Some(1),
            quota_daily_requests: Some(20),
            quota_daily_tokens: Some(200),
            quota_monthly_tokens: Some(500),
            acl_rules: vec![],
        }
    }

    #[tokio::test]
    async fn try_admit_api_key_governance_does_not_hold_concurrency_slots() {
        let test_db_context =
            TestDatabase::new_sqlite_default("api-key-governance-service-admit.sqlite").await;
        let service = ApiKeyGovernanceService::new_memory(test_db_context.runtime());

        (async {
            let api_key = cache_api_key(42);

            service
                .try_admit_api_key_governance(&api_key)
                .await
                .expect("admission should succeed without consuming concurrency");

            let snapshot = service
                .get_api_key_governance_snapshot(api_key.id)
                .await
                .expect("snapshot should load");
            assert_eq!(snapshot.current_concurrency, 0);
            assert_eq!(snapshot.current_minute_request_count, 1);
            assert_eq!(snapshot.daily_request_count, 1);
        })
        .await;
    }

    #[tokio::test]
    async fn fixed_clock_produces_exact_admission_reset_fact() {
        const NOW_MS: i64 = 1_785_760_499_999;
        let test_db_context =
            TestDatabase::new_sqlite_default("api-key-governance-fixed-clock.sqlite").await;
        let service = ApiKeyGovernanceService::new_with_clock(
            test_db_context.runtime(),
            Arc::new(MemoryApiKeyRuntimeStore::default()),
            Arc::new(FixedApiKeyGovernanceClock::new(NOW_MS)),
        );

        (async {
            let api_key = CacheApiKey {
                rate_limit_rpm: Some(1),
                max_concurrent_requests: None,
                quota_daily_requests: None,
                quota_daily_tokens: None,
                quota_monthly_tokens: None,
                ..cache_api_key(43)
            };

            service
                .try_begin_api_key_request(&api_key)
                .await
                .expect("first request should be admitted");
            let error = service
                .try_begin_api_key_request(&api_key)
                .await
                .expect_err("second request should be rate limited");
            assert_eq!(
                error,
                ApiKeyGovernanceAdmissionError::RateLimited {
                    limit: 1,
                    current: 1,
                    retry_after: Duration::from_millis(1),
                }
            );
        })
        .await;
    }

    #[tokio::test]
    async fn service_restores_known_lower_bound_and_gap_from_durable_rollups() {
        let test_db_context =
            TestDatabase::new_sqlite_default("api-key-governance-service-baseline.sqlite").await;

        (async {
            let created = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
                &test_db_context,
                &CreateApiKeyPayload {
                    name: "runtime-baseline".to_string(),
                    description: None,
                    default_action: Some(Action::Allow),
                    is_enabled: Some(true),
                    expires_at: None,
                    rate_limit_rpm: None,
                    max_concurrent_requests: None,
                    quota_daily_requests: None,
                    quota_daily_tokens: None,
                    quota_monthly_tokens: None,
                    acl_rules: None,
                    credit_account: cyder_database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                        cyder_domain::credit::AccountCurrency::Cny,
                    ),
                },
            )
            .await
            .expect("api key should be created for rollup baseline foreign key");
            let api_key = cache_api_key(created.detail.id);
            let now_ms = 1_744_000_000_000;
            let day_bucket = day_bucket_start(now_ms);
            let month_bucket = month_bucket_start(now_ms);

            cyder_database::api_key_rollup::ApiKeyQuotaRollupRepository::upsert_exact(
                &test_db_context,
                &ApiKeyQuotaRollup::try_new(
                    api_key.id,
                    ApiKeyQuotaWindowKind::Day,
                    day_bucket,
                    5,
                    50,
                    2,
                )
                .expect("daily rollup fixture should be valid"),
            )
            .await
            .expect("daily rollup should insert");
            cyder_database::api_key_rollup::ApiKeyQuotaRollupRepository::upsert_exact(
                &test_db_context,
                &ApiKeyQuotaRollup::try_new(
                    api_key.id,
                    ApiKeyQuotaWindowKind::Month,
                    month_bucket,
                    5,
                    80,
                    3,
                )
                .expect("monthly rollup fixture should be valid"),
            )
            .await
            .expect("monthly rollup should insert");

            // A fresh empty runtime store models process restart: only the durable
            // RequestRecord/UsageFact settlement rollup is available for recovery.
            let service = ApiKeyGovernanceService::new_with_clock(
                test_db_context.runtime(),
                Arc::new(MemoryApiKeyRuntimeStore::default()),
                Arc::new(FixedApiKeyGovernanceClock::new(now_ms)),
            );

            let snapshot = service
                .get_api_key_governance_snapshot(api_key.id)
                .await
                .expect("snapshot should load");
            assert_eq!(snapshot.day_bucket, Some(day_bucket));
            assert_eq!(snapshot.daily_request_count, 5);
            assert_eq!(snapshot.daily_known_token_lower_bound, 50);
            assert_eq!(snapshot.daily_token_usage_gap_count, 2);
            assert_eq!(snapshot.month_bucket, Some(month_bucket));
            assert_eq!(snapshot.monthly_known_token_lower_bound, 80);
            assert_eq!(snapshot.monthly_token_usage_gap_count, 3);
        })
        .await;
    }

    #[tokio::test]
    async fn warm_admission_continues_but_explicit_rollup_sync_failure_is_reported() {
        const FIRST_BUCKET_MS: i64 = 1_744_000_000_000;
        let test_db_context =
            TestDatabase::new_sqlite_default("api-key-governance-cross-bucket-failure.sqlite")
                .await;
        let service = ApiKeyGovernanceService::new_with_clock(
            test_db_context.runtime(),
            Arc::new(MemoryApiKeyRuntimeStore::default()),
            Arc::new(FixedApiKeyGovernanceClock::new(FIRST_BUCKET_MS)),
        );

        (async {
            service
                .sync_api_key_rollup(51, FIRST_BUCKET_MS)
                .await
                .expect("first sync should initialize the bucket baseline");

            test_db_context
                .execute_sqlite_batch(
                    "ALTER TABLE api_key_quota_rollup RENAME TO api_key_quota_rollup_unavailable",
                )
                .await
                .expect("daily rollup table should become unavailable");

            service
                .try_begin_api_key_request(&cache_api_key(51))
                .await
                .expect("warm current bucket admission should not require a baseline reload");

            let error = service
                .sync_api_key_rollup(51, FIRST_BUCKET_MS + 86_400_000)
                .await
                .expect_err("explicit rollup reconciliation must report unavailable storage");
            assert!(matches!(error, AppStoreError::DatabaseError(_)));

            test_db_context
                .execute_sqlite_batch(
                    "ALTER TABLE api_key_quota_rollup_unavailable RENAME TO api_key_quota_rollup",
                )
                .await
                .expect("daily rollup table should recover");
        })
        .await;
    }
}
