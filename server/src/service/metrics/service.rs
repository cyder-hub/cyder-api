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
    runtime::DatabaseRuntime,
};

use super::{MetricsError, types::*};

#[derive(Debug)]
pub struct MetricsService {
    database: Arc<DatabaseRuntime>,
    config: MetricsConfig,
    operation_gate: tokio::sync::Mutex<()>,
    repair_in_progress: AtomicBool,
}

impl MetricsService {
    pub fn new(database: Arc<DatabaseRuntime>, config: MetricsConfig) -> Self {
        Self {
            database,
            config,
            operation_gate: tokio::sync::Mutex::new(()),
            repair_in_progress: AtomicBool::new(false),
        }
    }
    pub fn config(&self) -> &MetricsConfig {
        &self.config
    }
    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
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

    pub async fn reconcile_request_records(
        &self,
        params: MetricsReconciliationParams,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        if params.start_time >= params.end_time || !(1..=5_000).contains(&params.limit) {
            return Err(MetricsError::InvalidInput(Some(
                "invalid reconciliation range or limit".into(),
            )));
        }
        let _guard = self.operation_gate.lock().await;
        self.reconcile_request_records_unlocked(params).await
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

    pub async fn repair_request_records(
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
        self.repair_in_progress.store(true, Ordering::Release);
        let _guard = self.operation_gate.lock().await;
        let bucket_start = params.start_time - params.start_time.rem_euclid(60_000);
        let bucket_end = params.end_time.checked_add(59_999).ok_or_else(|| {
            MetricsError::InvalidInput(Some("metric repair range overflow".into()))
        })? / 60_000
            * 60_000;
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
        self.repair_in_progress.store(false, Ordering::Release);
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

#[async_trait::async_trait]
impl RequestRecordPersistedSink for MetricsService {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        let _guard = self.operation_gate.lock().await;
        QueryV2Repository::ingest_metrics(
            &self.database,
            context.request_record_id,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await
        .map(|_| ())
        .map_err(|_| RequestRecordPersistedSinkError::IngestFailed)
    }
}
