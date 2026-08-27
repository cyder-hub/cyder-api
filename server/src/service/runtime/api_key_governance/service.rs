use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;

use crate::database::api_key_rollup::ApiKeyRollupRepository;
use crate::database::error::PersistenceError;
use crate::database::runtime::DatabaseRuntime;
use crate::domain::api_key::{
    ApiKeyAuthenticationState, ApiKeyGovernanceAdmissionError, ApiKeyGovernanceSnapshot,
    ApiKeyRequestLease, ApiKeyRollupBaseline, classify_api_key_authentication, day_bucket_start,
    hash_api_key, month_bucket_start,
};
use crate::service::app_state::AppStoreError;
use crate::service::cache::types::CacheApiKey;
use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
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
        let day_bucket = day_bucket_start(timestamp_ms);
        let month_bucket = month_bucket_start(timestamp_ms);
        let daily_rows =
            ApiKeyRollupRepository::list_daily_by_bucket(&self.database, api_key_id, day_bucket)
                .await
                .map_err(|err| {
                    AppStoreError::DatabaseError(format!(
                        "failed to load api key daily rollup baseline for {}: {:?}",
                        api_key_id, err
                    ))
                })?;
        let monthly_rows = ApiKeyRollupRepository::list_monthly_by_bucket(
            &self.database,
            api_key_id,
            month_bucket,
        )
        .await
        .map_err(|err| {
            AppStoreError::DatabaseError(format!(
                "failed to load api key monthly rollup baseline for {}: {:?}",
                api_key_id, err
            ))
        })?;

        let mut baseline = ApiKeyRollupBaseline {
            day_bucket,
            month_bucket,
            ..ApiKeyRollupBaseline::default()
        };

        for row in daily_rows {
            baseline.daily_request_count = baseline
                .daily_request_count
                .checked_add(row.request_count)
                .ok_or_else(|| {
                    AppStoreError::DatabaseError(format!(
                        "api key {api_key_id} daily request rollup overflow"
                    ))
                })?;
            baseline.daily_known_token_lower_bound = baseline
                .daily_known_token_lower_bound
                .checked_add(row.known_token_lower_bound)
                .ok_or_else(|| {
                    AppStoreError::DatabaseError(format!(
                        "api key {api_key_id} daily known token rollup overflow"
                    ))
                })?;
            baseline.daily_token_usage_gap_count = baseline
                .daily_token_usage_gap_count
                .checked_add(row.token_usage_gap_count)
                .ok_or_else(|| {
                    AppStoreError::DatabaseError(format!(
                        "api key {api_key_id} daily token gap rollup overflow"
                    ))
                })?;
        }

        for row in monthly_rows {
            baseline.monthly_known_token_lower_bound = baseline
                .monthly_known_token_lower_bound
                .checked_add(row.known_token_lower_bound)
                .ok_or_else(|| {
                    AppStoreError::DatabaseError(format!(
                        "api key {api_key_id} monthly known token rollup overflow"
                    ))
                })?;
            baseline.monthly_token_usage_gap_count = baseline
                .monthly_token_usage_gap_count
                .checked_add(row.token_usage_gap_count)
                .ok_or_else(|| {
                    AppStoreError::DatabaseError(format!(
                        "api key {api_key_id} monthly token gap rollup overflow"
                    ))
                })?;
        }

        Ok(baseline)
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
        match crate::database::api_key::ApiKeyRepository::get_by_hash(&self.database, &secret_hash)
            .await
        {
            Ok(api_key) => Ok(classify_api_key_authentication(
                &api_key,
                self.clock.now_ms(),
            )),
            Err(PersistenceError::NotFound(_)) => Ok(ApiKeyAuthenticationState::InvalidOrDeleted),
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
        let day_bucket = day_bucket_start(now_ms);
        let month_bucket = month_bucket_start(now_ms);
        let daily_rows = ApiKeyRollupRepository::list_daily_for_day(&self.database, day_bucket)
            .await
            .map_err(|error| {
                AppStoreError::DatabaseError(format!(
                    "failed to list current api key daily rollups: {error:?}"
                ))
            })?;
        let monthly_rows =
            ApiKeyRollupRepository::list_monthly_for_month(&self.database, month_bucket)
                .await
                .map_err(|error| {
                    AppStoreError::DatabaseError(format!(
                        "failed to list current api key monthly rollups: {error:?}"
                    ))
                })?;
        let mut baselines = BTreeMap::<i64, ApiKeyRollupBaseline>::new();
        for row in daily_rows {
            let baseline = baselines
                .entry(row.api_key_id)
                .or_insert(ApiKeyRollupBaseline {
                    day_bucket,
                    month_bucket,
                    ..ApiKeyRollupBaseline::default()
                });
            baseline.daily_request_count = row.request_count;
            baseline.daily_known_token_lower_bound = row.known_token_lower_bound;
            baseline.daily_token_usage_gap_count = row.token_usage_gap_count;
        }
        for row in monthly_rows {
            let baseline = baselines
                .entry(row.api_key_id)
                .or_insert(ApiKeyRollupBaseline {
                    day_bucket,
                    month_bucket,
                    ..ApiKeyRollupBaseline::default()
                });
            baseline.monthly_known_token_lower_bound = row.known_token_lower_bound;
            baseline.monthly_token_usage_gap_count = row.token_usage_gap_count;
        }
        let reconciled = baselines.len();
        for (api_key_id, baseline) in baselines {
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
            .map_err(|error| {
                crate::warn_event!(
                    "api_key_governance.rollup_sync_failed",
                    request_id = &context.request_id,
                    request_record_id = context.request_record_id,
                    api_key_id = context.api_key_id,
                    error = error,
                );
                RequestRecordPersistedSinkError::IngestFailed
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::memory_store::MemoryApiKeyRuntimeStore;
    use super::{ApiKeyGovernanceService, FixedApiKeyGovernanceClock};
    use crate::database::TestDatabase;
    use crate::database::api_key::CreateApiKeyPayload;
    use crate::database::api_key_rollup::{NewApiKeyRollupDaily, NewApiKeyRollupMonthly};
    use crate::domain::api_key::{
        ApiKeyGovernanceAdmissionError, day_bucket_start, month_bucket_start,
    };
    use crate::schema::enum_def::Action;
    use crate::service::app_state::AppStoreError;
    use crate::service::cache::types::CacheApiKey;
    use std::{sync::Arc, time::Duration};

    fn cache_api_key(id: i64) -> CacheApiKey {
        CacheApiKey {
            id,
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
            let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
                    credit_account: crate::database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                        crate::domain::credit::AccountCurrency::Cny,
                    ),
                },
            )
            .await
            .expect("api key should be created for rollup baseline foreign key");
            let api_key = cache_api_key(created.detail.id);
            let now_ms = 1_744_000_000_000;
            let day_bucket = day_bucket_start(now_ms);
            let month_bucket = month_bucket_start(now_ms);

            crate::database::api_key_rollup::ApiKeyRollupRepository::upsert_daily(
                &test_db_context,
                &NewApiKeyRollupDaily {
                    api_key_id: api_key.id,
                    day_bucket,
                    request_count: 5,
                    known_token_lower_bound: 50,
                    token_usage_gap_count: 2,
                    last_request_at: Some(now_ms),
                    created_at: now_ms,
                    updated_at: now_ms,
                },
            )
            .await
            .expect("daily rollup should insert");
            crate::database::api_key_rollup::ApiKeyRollupRepository::upsert_monthly(
                &test_db_context,
                &NewApiKeyRollupMonthly {
                    api_key_id: api_key.id,
                    month_bucket,
                    request_count: 5,
                    known_token_lower_bound: 80,
                    token_usage_gap_count: 3,
                    last_request_at: Some(now_ms),
                    created_at: now_ms,
                    updated_at: now_ms,
                },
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
                    "ALTER TABLE api_key_rollup_daily RENAME TO api_key_rollup_daily_unavailable",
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
                    "ALTER TABLE api_key_rollup_daily_unavailable RENAME TO api_key_rollup_daily",
                )
                .await
                .expect("daily rollup table should recover");
        })
        .await;
    }
}
