use crate::service::operation_audit::{
    OperationAuditService, VerifiedOperationActor,
    execution::{ExecutionAudit, ExecutionOutcome},
};
use cyder_domain::operation_audit::{
    OperationKind, OperationLinks, OperationResult, OperationTarget,
};
use futures::{StreamExt, stream};
use std::future::Future;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::{
    config::MetricsConfig,
    service::request_evidence::{
        RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
    },
};
use cyder_database::{
    query_v2::{
        MetricIngestOutcomeV2, ProviderRuntimeV2, QueryV2Repository, RequestStatV2,
        SystemOverviewV2, UsageMetricV2,
    },
    runtime::{DatabaseBackendKind, DatabaseRuntime},
    statistics::{StatisticsIngestOutcome, StatisticsPendingItem, StatisticsRepository},
};

use super::{
    MetricsError,
    query_cache::{StatisticsQueryCache, StatisticsQueryCacheError},
    types::*,
};

pub struct MetricsService {
    database: Arc<DatabaseRuntime>,
    config: MetricsConfig,
    operation_gate: tokio::sync::Mutex<()>,
    repair_in_progress: AtomicBool,
    statistics_query_cache: StatisticsQueryCache<serde_json::Value>,
    operation_audit: Arc<OperationAuditService>,
}

struct RepairProgress<'a>(&'a AtomicBool);
impl Drop for RepairProgress<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl std::fmt::Debug for MetricsService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MetricsService")
            .finish_non_exhaustive()
    }
}

async fn ingest_statistics_item(
    database: &DatabaseRuntime,
    item: &StatisticsPendingItem,
    now: i64,
) -> Result<StatisticsIngestOutcome, (&'static str, String)> {
    if item.family == "REQUEST" {
        QueryV2Repository::ingest_metrics(database, item.request_record_id, now)
            .await
            .map_err(|error| ("legacy_metrics", error.to_string()))?;
    }
    match StatisticsRepository::ingest_pending_item(database, item, now).await {
        Ok(StatisticsIngestOutcome::Pending) => Err(("source_pending", String::new())),
        Ok(outcome) => Ok(outcome),
        Err(error) => Err(("statistics", error.to_string())),
    }
}

impl MetricsService {
    pub async fn start_statistics_rebuild(&self) -> Result<(), MetricsError> {
        let _guard = self.operation_gate.lock().await;
        self.repair_in_progress.store(true, Ordering::Release);
        let _progress = RepairProgress(&self.repair_in_progress);
        self.statistics_query_cache.clear();
        let result = StatisticsRepository::start_full_rebuild(
            &self.database,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await
        .map_err(MetricsError::from);
        self.statistics_query_cache.clear();
        result
    }

    pub async fn tick_statistics_worker(&self) -> MetricsWorkerTickResult {
        let Ok(_guard) = self.operation_gate.try_lock() else {
            return MetricsWorkerTickResult::default();
        };
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let mut result = MetricsWorkerTickResult::default();
        #[cfg(test)]
        let mut diagnostics = 0;
        if StatisticsRepository::scan_rebuild_batch(&self.database, 500, now)
            .await
            .is_err()
        {
            result.failed += 1;
        }
        let items = match StatisticsRepository::pending_items(&self.database, 5_000).await {
            Ok(items) => items,
            Err(_) => {
                result.failed += 1;
                return result;
            }
        };
        let concurrency = if self.database.backend() == DatabaseBackendKind::Postgres {
            2
        } else {
            1
        };
        let mut pending = stream::iter(items.into_iter())
            .map(|item| async move {
                let outcome = ingest_statistics_item(&self.database, &item, now).await;
                (item, outcome)
            })
            .buffer_unordered(concurrency);
        while let Some((item, outcome)) = pending.next().await {
            match outcome {
                Ok(StatisticsIngestOutcome::Inserted) => result.processed += 1,
                Ok(StatisticsIngestOutcome::Existing) => result.skipped += 1,
                Ok(StatisticsIngestOutcome::Pending) => result.failed += 1,
                Err((stage, error)) => {
                    #[cfg(test)]
                    if diagnostics < 3 {
                        eprintln!(
                            "statistics_worker_failure id={} family={} kind={} stage={} error={}",
                            item.request_record_id, item.family, item.amount_kind, stage, error
                        );
                        diagnostics += 1;
                    }
                    #[cfg(not(test))]
                    let _ = (item, stage, error);
                    result.failed += 1;
                }
            }
        }
        if StatisticsRepository::complete_rebuild_if_drained(&self.database, now)
            .await
            .is_err()
        {
            result.failed += 1;
        }
        result
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn new(database: Arc<DatabaseRuntime>, config: MetricsConfig) -> Self {
        let audit = Arc::new(OperationAuditService::new(Arc::clone(&database)));
        Self::new_with_operation_audit(database, config, audit)
    }

    pub(crate) fn new_with_operation_audit(
        database: Arc<DatabaseRuntime>,
        config: MetricsConfig,
        operation_audit: Arc<OperationAuditService>,
    ) -> Self {
        Self {
            database,
            config,
            operation_gate: tokio::sync::Mutex::new(()),
            repair_in_progress: AtomicBool::new(false),
            statistics_query_cache: StatisticsQueryCache::new(),
            operation_audit,
        }
    }
    pub fn config(&self) -> &MetricsConfig {
        &self.config
    }
    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
    }

    pub(crate) async fn cached_statistics<F, Fut>(
        &self,
        key: String,
        fetch: F,
    ) -> Result<Arc<serde_json::Value>, StatisticsQueryCacheError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<serde_json::Value, String>> + Send + 'static,
    {
        self.statistics_query_cache.query(key, fetch).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_statistics_query_cache(&self) {
        self.statistics_query_cache.clear();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_statistics_query_test_gate(
        &self,
        gate: Option<Arc<super::query_cache::StatisticsQueryTestGate>>,
    ) {
        self.statistics_query_cache.set_test_gate(gate);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn statistics_query_test_snapshot(&self) -> (usize, usize, usize) {
        self.statistics_query_cache.test_snapshot()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn statistics_query_test_counts(&self) -> (u64, u64, u64) {
        self.statistics_query_cache.test_counts()
    }

    pub async fn ingest_status(&self) -> Result<MetricsIngestStatus, MetricsError> {
        Ok(MetricsIngestStatus {
            ingested_request_record_count: QueryV2Repository::count_metric_ingested(&self.database)
                .await?,
            pending_reconciliation_count: None,
            generated_at: chrono::Utc::now().timestamp_millis(),
            repair_in_progress: self.repair_in_progress.load(Ordering::Acquire),
        })
    }

    pub async fn count_pending_reconciliation(
        &self,
        start_time: i64,
        end_time: i64,
    ) -> Result<i64, MetricsError> {
        Ok(i64::try_from(
            QueryV2Repository::pending_metric_request_ids(
                &self.database,
                start_time,
                end_time,
                5_000,
            )
            .await?
            .len(),
        )
        .unwrap_or(i64::MAX))
    }

    pub(crate) async fn preview_request_records(
        &self,
        mut params: MetricsReconciliationParams,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        params.dry_run = true;
        self.reconcile_request_records(params).await
    }

    async fn reconcile_request_records(
        &self,
        params: MetricsReconciliationParams,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        if params.start_time < 0
            || params.start_time >= params.end_time
            || !(1..=5_000).contains(&params.limit)
        {
            return Err(MetricsError::InvalidInput(Some(
                "invalid reconciliation range or limit".into(),
            )));
        }
        let _guard = self.operation_gate.lock().await;
        self.reconcile_request_records_unlocked(params).await
    }

    pub(crate) async fn reconcile_request_records_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        params: MetricsReconciliationParams,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        if params.dry_run {
            actor.mark_command_started();
            return self.reconcile_request_records(params).await;
        }
        if params.start_time < 0
            || params.start_time >= params.end_time
            || !(1..=5_000).contains(&params.limit)
        {
            return Err(MetricsError::InvalidInput(Some(
                "invalid reconciliation range or limit".into(),
            )));
        }
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        crate::service::admin::await_cancellation_safe(async move {
            let guard = ExecutionAudit::start(
                Arc::clone(&service.operation_audit),
                &actor,
                OperationKind::StatisticsReconcile,
                OperationTarget::Statistics {},
                OperationLinks::default(),
            )
            .await?;
            let result = service.reconcile_request_records(params).await;
            let outcome = match &result {
                Ok(summary) if summary.failed == 0 => ExecutionOutcome::Succeeded,
                Ok(_) => ExecutionOutcome::Failed(OperationResult::StorageUnavailable),
                Err(error) => metrics_execution_failure(error),
            };
            guard.finish(outcome, None).await;
            result
        })
        .await
        .map_err(|_| MetricsError::CommandTask)?
    }

    pub(crate) async fn repair_request_records_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        params: MetricsRepairParams,
    ) -> Result<MetricsRepairSummary, MetricsError> {
        if params.dry_run {
            actor.mark_command_started();
            return self.repair_request_records(params).await;
        }
        if params.start_time < 0
            || params.start_time >= params.end_time
            || !(1..=5_000).contains(&params.limit)
            || params.end_time.checked_add(59_999).is_none()
        {
            return Err(MetricsError::InvalidInput(Some(
                "invalid metric repair range or limit".into(),
            )));
        }
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        crate::service::admin::await_cancellation_safe(async move {
            let guard = ExecutionAudit::start(
                Arc::clone(&service.operation_audit),
                &actor,
                OperationKind::StatisticsRepair,
                OperationTarget::Statistics {},
                OperationLinks::default(),
            )
            .await?;
            let result = service.repair_request_records(params).await;
            let outcome = match &result {
                Ok(summary) if summary.reconciliation.failed == 0 => ExecutionOutcome::Succeeded,
                Ok(_) => ExecutionOutcome::Failed(OperationResult::StorageUnavailable),
                Err(error) => metrics_execution_failure(error),
            };
            guard.finish(outcome, None).await;
            result
        })
        .await
        .map_err(|_| MetricsError::CommandTask)?
    }

    async fn reconcile_request_records_unlocked(
        &self,
        params: MetricsReconciliationParams,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        let ids = QueryV2Repository::pending_metric_request_ids(
            &self.database,
            params.start_time,
            params.end_time,
            i64::try_from(params.limit).unwrap_or(5_000),
        )
        .await?;
        let mut summary = MetricsReconciliationSummary {
            scanned: ids.len(),
            ..Default::default()
        };
        if params.dry_run {
            return Ok(summary);
        }
        let now = chrono::Utc::now().timestamp_millis().max(0);
        for id in ids {
            match QueryV2Repository::ingest_metrics(&self.database, id, now).await {
                Ok(MetricIngestOutcomeV2::Inserted) => summary.ingested += 1,
                Ok(MetricIngestOutcomeV2::Existing) => summary.skipped += 1,
                Err(error) => {
                    summary.failed += 1;
                    if summary.errors.len() < 16 {
                        summary.errors.push(error.to_string());
                    }
                }
            }
        }
        Ok(summary)
    }

    async fn repair_request_records(
        &self,
        params: MetricsRepairParams,
    ) -> Result<MetricsRepairSummary, MetricsError> {
        if params.start_time < 0
            || params.start_time >= params.end_time
            || !(1..=5_000).contains(&params.limit)
        {
            return Err(MetricsError::InvalidInput(Some(
                "invalid metric repair range or limit".into(),
            )));
        }
        let bucket_start = params.start_time - params.start_time.rem_euclid(60_000);
        let bucket_end = params.end_time.checked_add(59_999).ok_or_else(|| {
            MetricsError::InvalidInput(Some("metric repair range overflow".into()))
        })? / 60_000
            * 60_000;
        let _guard = self.operation_gate.lock().await;
        let _progress = if !params.dry_run {
            self.repair_in_progress.store(true, Ordering::Release);
            Some(RepairProgress(&self.repair_in_progress))
        } else {
            None
        };
        let result = async {
            if params.dry_run {
                let count =
                    QueryV2Repository::stat_from_facts(&self.database, bucket_start, bucket_end)
                        .await?
                        .request_count;
                if count > i64::try_from(params.limit).unwrap_or(i64::MAX) {
                    return Err(MetricsError::InvalidInput(Some(
                        "metric repair range exceeds the requested limit".into(),
                    )));
                }
                return Ok(MetricsRepairSummary {
                    requested_start_time: params.start_time,
                    requested_end_time: params.end_time,
                    expanded_ingest_start_time: bucket_start,
                    expanded_ingest_end_time: bucket_end,
                    reconciliation: MetricsReconciliationSummary {
                        scanned: usize::try_from(count).unwrap_or(usize::MAX),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            }
            let deleted = QueryV2Repository::clear_metrics_range_for_repair(
                &self.database,
                bucket_start,
                bucket_end,
                i64::try_from(params.limit).unwrap_or(5_000),
            )
            .await?;
            let reconciliation = self
                .reconcile_request_records_unlocked(MetricsReconciliationParams {
                    start_time: bucket_start,
                    end_time: bucket_end,
                    limit: params.limit,
                    dry_run: false,
                })
                .await?;
            Ok(MetricsRepairSummary {
                requested_start_time: params.start_time,
                requested_end_time: params.end_time,
                expanded_ingest_start_time: bucket_start,
                expanded_ingest_end_time: bucket_end,
                deleted_ingest_markers: deleted.deleted_ingest_markers,
                deleted_request_rollups: deleted.deleted_request_rollups,
                deleted_usage_rollups: deleted.deleted_usage_rollups,
                reconciliation,
            })
        }
        .await;
        result
    }

    pub async fn tick_reconciliation_worker(&self) -> MetricsWorkerTickResult {
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let recent = i64::try_from(self.config.reconciliation_worker_recent_window_seconds)
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000);
        let lag = i64::try_from(self.config.reconciliation_worker_safety_lag_seconds)
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000);
        match self
            .reconcile_request_records(MetricsReconciliationParams {
                start_time: now.saturating_sub(recent),
                end_time: now.saturating_sub(lag),
                limit: self.config.reconciliation_batch_size.max(1).min(5_000),
                dry_run: false,
            })
            .await
        {
            Ok(summary) => MetricsWorkerTickResult {
                processed: summary.ingested as u64,
                skipped: summary.skipped as u64,
                failed: summary.failed as u64,
            },
            Err(_) => MetricsWorkerTickResult {
                failed: 1,
                ..Default::default()
            },
        }
    }

    pub async fn system_overview_stats(&self) -> Result<SystemOverviewV2, MetricsError> {
        Ok(QueryV2Repository::system_overview(&self.database).await?)
    }
    pub async fn request_stats(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<RequestStatV2, MetricsError> {
        Ok(QueryV2Repository::stat_from_facts(&self.database, from_ms, to_ms).await?)
    }
    pub async fn provider_runtime(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<ProviderRuntimeV2>, MetricsError> {
        Ok(QueryV2Repository::provider_runtime(&self.database, from_ms, to_ms).await?)
    }
    pub async fn usage_metrics(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<UsageMetricV2>, MetricsError> {
        Ok(QueryV2Repository::usage_metrics(&self.database, from_ms, to_ms).await?)
    }
}

fn metrics_execution_failure(error: &MetricsError) -> ExecutionOutcome {
    match error {
        MetricsError::InvalidInput(_) => ExecutionOutcome::Failed(OperationResult::InvalidInput),
        MetricsError::Persistence(error) => {
            crate::service::admin::audit::persistence_failure(error)
                .map_or(ExecutionOutcome::Unknown, ExecutionOutcome::Failed)
        }
        MetricsError::AuditUnavailable(_) | MetricsError::CommandTask => ExecutionOutcome::Unknown,
    }
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for MetricsService {
    async fn on_request_record_persisted(
        &self,
        _context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        // Terminal persistence owns durable REQUEST, USAGE, and MONEY markers.
        // The supervised worker consumes them without holding the Writer's
        // notification queue or a credit lease behind projection I/O.
        Ok(())
    }
}

#[cfg(test)]
#[path = "current_statistics_tests.rs"]
pub(super) mod current_statistics_tests;

#[cfg(test)]
#[path = "execution_audit_tests.rs"]
mod execution_audit_tests;

#[cfg(test)]
mod statistics_recovery_tests {
    use super::*;
    use cyder_database::TestDatabase;
    use cyder_domain::enums::ResponseVisibility;

    const FIXTURE_SQL: &str =
        include_str!("../../../../crates/database/tests/fixtures/r102_query_v2.sql");

    #[tokio::test]
    async fn existing_metrics_owner_rebuilds_history_and_drains_late_usd() {
        let database = TestDatabase::new_sqlite_default("metrics-statistics-owner.sqlite").await;
        database.execute_batch(FIXTURE_SQL).await.unwrap();
        let metrics = MetricsService::new(database.runtime(), MetricsConfig::default());
        assert_eq!(metrics.tick_statistics_worker().await.failed, 0);
        assert_eq!(
            StatisticsRepository::lifetime(&database)
                .await
                .unwrap()
                .request_count,
            3
        );
        assert_eq!(
            StatisticsRepository::projection_status(&database)
                .await
                .unwrap()
                .mode(),
            "LAGGING"
        );
        for request_id in [1001, 1002] {
            QueryV2Repository::ensure_usd_projection(&database, request_id, 200000)
                .await
                .unwrap();
        }
        assert_eq!(metrics.tick_statistics_worker().await.failed, 0);
        assert_eq!(
            StatisticsRepository::projection_status(&database)
                .await
                .unwrap()
                .mode(),
            "READY"
        );
        metrics.start_statistics_rebuild().await.unwrap();
        assert_eq!(
            StatisticsRepository::projection_status(&database)
                .await
                .unwrap()
                .mode(),
            "BUILDING"
        );
        assert_eq!(metrics.tick_statistics_worker().await.failed, 0);
        assert_eq!(
            StatisticsRepository::lifetime(&database)
                .await
                .unwrap()
                .request_count,
            3
        );
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn persisted_sink_defers_immediately_while_repair_gate_is_busy() {
        let database = TestDatabase::new_sqlite_default("metrics-statistics-gate.sqlite").await;
        database.execute_batch(FIXTURE_SQL).await.unwrap();
        database.execute_batch(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) SELECT record_id,'REQUEST','NONE',{},evidence_content_sha256,'PENDING',persisted_at FROM request_record WHERE record_id=1001", database.statistics_schema_epoch())).await.unwrap();
        let metrics = MetricsService::new(database.runtime(), MetricsConfig::default());
        let gate = metrics.operation_gate.lock().await;
        let context = RequestRecordPersistedContext {
            request_record_id: 1001,
            request_id: "00000000-0000-0000-0000-000000001001".into(),
            api_key_id: 50,
            completed_at: 120010,
            credit_account: None,
            user_account: None,
            final_error_stage: None,
            response_visibility: ResponseVisibility::Unknown,
        };
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            metrics.on_request_record_persisted(context),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            StatisticsRepository::pending_items_for_request(&database, 1001)
                .await
                .unwrap()
                .len(),
            1
        );
        drop(gate);
        assert_eq!(metrics.tick_statistics_worker().await.failed, 0);
        assert!(
            StatisticsRepository::pending_items_for_request(&database, 1001)
                .await
                .unwrap()
                .is_empty()
        );
        database.runtime().close_and_drain().await;
    }
}
