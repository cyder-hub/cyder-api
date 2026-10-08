use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;

use crate::{
    config::CostAnalysisConfig,
    service::request_evidence::{
        RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
    },
};
use cyder_database::{
    error::PersistenceError,
    query_v2::{QueryV2Repository, UsdBackfillRunStateV2},
    runtime::DatabaseRuntime,
};

pub mod time;
pub use time::{
    CostAnalysisBucket, CostAnalysisBucketGranularity, CostAnalysisInterval, CostAnalysisTimezone,
    CostAnalysisTimezoneError, LocalDateTimeResolution, resolve_effective_timezone,
};

pub const MAX_BUCKETS: usize = 1_000;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CostAnalysisError {
    #[error("cost reconciliation audit admission failed")]
    AuditUnavailable,
    #[error("cost reconciliation command owner failed")]
    CommandTask,
    #[error("analysis request is invalid: {0}")]
    InvalidRequest(String),
    #[error("Cost Analysis storage operation failed")]
    Storage,
    #[error("Cost Analysis projection is inconsistent")]
    ProjectionIntegrity,
    #[error("Cost Analysis query scope is too large")]
    QueryScopeTooLarge,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ReconciliationCounts {
    pub pending: usize,
    pub repaired: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CostAnalysisReconciliationResult {
    pub counts: ReconciliationCounts,
    pub generated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CostAnalysisStatus {
    pub schema_version: u16,
    pub projection_mode: &'static str,
    pub accepting_background_work: bool,
    pub generated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsdBackfillRunV2 {
    pub run_id: String,
    pub status: String,
    pub scanned_count: usize,
    pub succeeded_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub started_at: i64,
    pub finished_at: i64,
}

#[derive(Debug, Error)]
pub enum UsdBackfillStartError {
    #[error(transparent)]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error("USD backfill command owner failed")]
    CommandTask,
    #[error("USD backfill has no work")]
    NoWork,
    #[error("USD backfill is unavailable during shutdown")]
    ShuttingDown,
    #[error("USD backfill is already running")]
    AlreadyRunning,
    #[error("USD backfill storage operation failed")]
    Storage(#[from] PersistenceError),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CostAnalysisDrainReport {
    pub(crate) completed: bool,
    pub(crate) timed_out: bool,
    pub(crate) completed_count: usize,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
}

pub(crate) struct CostAnalysisService {
    database: Arc<DatabaseRuntime>,
    config: CostAnalysisConfig,
    reconciliation_notify: Arc<tokio::sync::Notify>,
    accepting: AtomicBool,
    backfill_running: AtomicBool,
    operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
}

impl CostAnalysisService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        config: CostAnalysisConfig,
        operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
    ) -> Self {
        Self {
            database,
            config,
            reconciliation_notify: Arc::new(tokio::sync::Notify::new()),
            accepting: AtomicBool::new(true),
            backfill_running: AtomicBool::new(false),
            operation_audit,
        }
    }

    pub(crate) const fn config(&self) -> &CostAnalysisConfig {
        &self.config
    }

    pub(crate) fn reconciliation_notification(&self) -> &tokio::sync::Notify {
        &self.reconciliation_notify
    }

    pub(crate) async fn recover_usd_backfill(&self) -> Result<(), PersistenceError> {
        let Some(run) = QueryV2Repository::latest_usd_backfill_run(&self.database, true).await?
        else {
            return Ok(());
        };
        if self
            .backfill_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(());
        }
        let result = self.run_usd_backfill(run).await;
        self.backfill_running.store(false, Ordering::Release);
        result.map(|_| ())
    }

    pub(crate) async fn record_interrupted_rebuild_on_startup(
        &self,
    ) -> Result<bool, CostAnalysisError> {
        Ok(false)
    }

    pub(crate) async fn status(&self) -> Result<CostAnalysisStatus, CostAnalysisError> {
        Ok(CostAnalysisStatus {
            schema_version: 2,
            projection_mode: "READY",
            accepting_background_work: self.accepting.load(Ordering::Acquire),
            generated_at: Utc::now().timestamp_millis(),
        })
    }

    pub(crate) async fn tick_reconciliation_worker(
        &self,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        let now = Utc::now().timestamp_millis().max(1);
        let lag =
            i64::try_from(self.config.reconciliation_safety_lag().as_millis()).unwrap_or(i64::MAX);
        self.reconcile_range(
            0,
            now.saturating_sub(lag),
            self.config.reconciliation_batch_size,
        )
        .await
    }

    async fn reconcile_range(
        &self,
        from_ms: i64,
        to_ms: i64,
        limit: usize,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        let ids = QueryV2Repository::pending_analysis_request_ids(
            &self.database,
            from_ms,
            to_ms,
            i64::try_from(limit).unwrap_or(5_000).clamp(1, 5_000),
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        let mut counts = ReconciliationCounts {
            pending: ids.len(),
            ..Default::default()
        };
        let projected_at = Utc::now().timestamp_millis().max(0);
        for id in ids {
            match project_request(&self.database, id, projected_at).await {
                Ok(()) => counts.repaired += 1,
                Err(_) => counts.failed += 1,
            }
        }
        Ok(CostAnalysisReconciliationResult {
            counts,
            generated_at: projected_at,
        })
    }

    pub(crate) async fn reconcile_range_audited(
        self: &Arc<Self>,
        actor: &crate::service::operation_audit::VerifiedOperationActor,
        from_ms: i64,
        to_ms: i64,
        limit: usize,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        use crate::service::operation_audit::execution::{ExecutionAudit, ExecutionOutcome};
        use cyder_domain::operation_audit::{
            OperationKind, OperationLinks, OperationResult, OperationTarget,
        };
        if from_ms < 0 || from_ms >= to_ms || !(1..=5_000).contains(&limit) {
            return Err(CostAnalysisError::InvalidRequest(
                "invalid reconciliation range or limit".into(),
            ));
        }
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        crate::service::admin::await_cancellation_safe(async move {
            let guard = ExecutionAudit::start(
                Arc::clone(&service.operation_audit),
                &actor,
                OperationKind::CostReconcile,
                OperationTarget::CostAnalysis {},
                OperationLinks::default(),
            )
            .await
            .map_err(|_| CostAnalysisError::AuditUnavailable)?;
            let result = service.reconcile_range(from_ms, to_ms, limit).await;
            let outcome = match &result {
                Ok(result) if result.counts.failed == 0 => ExecutionOutcome::Succeeded,
                Ok(_) => ExecutionOutcome::Failed(OperationResult::StorageUnavailable),
                // The previous storage facade erased driver certainty; preserve
                // an unknown result rather than inventing a rollback.
                Err(_) => ExecutionOutcome::Unknown,
            };
            guard.finish(outcome, None).await;
            result
        })
        .await
        .map_err(|_| CostAnalysisError::CommandTask)?
    }

    pub(crate) async fn start_usd_backfill_audited(
        self: &Arc<Self>,
        actor: &crate::service::operation_audit::VerifiedOperationActor,
    ) -> Result<UsdBackfillRunV2, UsdBackfillStartError> {
        use crate::service::operation_audit::execution::{ExecutionAudit, ExecutionOutcome};
        use cyder_domain::operation_audit::{
            OperationKind, OperationLinks, OperationResult, OperationTarget,
        };
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        crate::service::admin::await_cancellation_safe(async move {
            let guard = ExecutionAudit::start(
                Arc::clone(&service.operation_audit),
                &actor,
                OperationKind::CostUsdBackfill,
                OperationTarget::CostAnalysis {},
                OperationLinks::default(),
            )
            .await?;
            let result = service.start_usd_backfill().await;
            let outcome = match &result {
                Ok(run) if run.failed_count == 0 => ExecutionOutcome::Succeeded,
                Ok(_) => ExecutionOutcome::Failed(OperationResult::StorageUnavailable),
                Err(UsdBackfillStartError::NoWork) => {
                    ExecutionOutcome::Failed(OperationResult::NotFound)
                }
                Err(UsdBackfillStartError::AlreadyRunning) => {
                    ExecutionOutcome::Failed(OperationResult::Conflict)
                }
                Err(UsdBackfillStartError::ShuttingDown) => {
                    ExecutionOutcome::Failed(OperationResult::Cancelled)
                }
                Err(UsdBackfillStartError::Storage(error)) => {
                    crate::service::admin::audit::persistence_failure(error)
                        .map_or(ExecutionOutcome::Unknown, ExecutionOutcome::Failed)
                }
                Err(_) => ExecutionOutcome::Unknown,
            };
            guard.finish(outcome, None).await;
            result
        })
        .await
        .map_err(|_| UsdBackfillStartError::CommandTask)?
    }

    async fn start_usd_backfill(
        self: &Arc<Self>,
    ) -> Result<UsdBackfillRunV2, UsdBackfillStartError> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err(UsdBackfillStartError::ShuttingDown);
        }
        if self
            .backfill_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(UsdBackfillStartError::AlreadyRunning);
        }
        let result = async {
            let upper = QueryV2Repository::usd_backfill_upper_bound(&self.database)
                .await?
                .ok_or(UsdBackfillStartError::NoWork)?;
            let started_at = Utc::now().timestamp_millis().max(0);
            let run = QueryV2Repository::create_usd_backfill_run(
                &self.database,
                uuid::Uuid::new_v4().to_string(),
                upper,
                started_at,
            )
            .await?;
            self.run_usd_backfill(run).await.map_err(Into::into)
        }
        .await;
        self.backfill_running.store(false, Ordering::Release);
        result
    }

    async fn run_usd_backfill(
        &self,
        mut run: UsdBackfillRunStateV2,
    ) -> Result<UsdBackfillRunV2, PersistenceError> {
        loop {
            let rows =
                QueryV2Repository::scan_usd_backfill(&self.database, run.upper, run.cursor, 100)
                    .await?;
            if rows.is_empty() {
                break;
            }
            for candidate in &rows {
                run.scanned_count = run.scanned_count.saturating_add(1);
                match QueryV2Repository::ensure_missing_usd_projections(
                    &self.database,
                    candidate.request_record_id,
                    Utc::now().timestamp_millis().max(0),
                )
                .await
                {
                    Ok(cyder_database::query_v2::MetricIngestOutcomeV2::Inserted) => {
                        run.succeeded_count = run.succeeded_count.saturating_add(1)
                    }
                    Ok(cyder_database::query_v2::MetricIngestOutcomeV2::Existing) => {
                        run.skipped_count = run.skipped_count.saturating_add(1)
                    }
                    Err(_) => run.failed_count = run.failed_count.saturating_add(1),
                }
            }
            run.cursor = rows
                .last()
                .map(|row| cyder_database::query_v2::UsdBackfillCursorV2 {
                    created_at: row.cost_created_at,
                    request_record_id: row.request_record_id,
                });
            run.updated_at = Utc::now().timestamp_millis().max(run.started_at);
            QueryV2Repository::update_usd_backfill_run(&self.database, run.clone()).await?;
            if rows.len() < 100 {
                break;
            }
        }
        run.status = if run.failed_count == 0 {
            "COMPLETED".into()
        } else {
            "COMPLETED_WITH_ERRORS".into()
        };
        let finished_at = Utc::now().timestamp_millis().max(run.started_at);
        run.finished_at = Some(finished_at);
        run.updated_at = finished_at;
        QueryV2Repository::update_usd_backfill_run(&self.database, run.clone()).await?;
        Ok(project_backfill_run(run))
    }

    pub(crate) async fn usd_backfill_status(&self) -> Option<UsdBackfillRunV2> {
        QueryV2Repository::latest_usd_backfill_run(&self.database, false)
            .await
            .ok()
            .flatten()
            .map(project_backfill_run)
    }

    pub(crate) async fn cancel_background_tasks_until(
        &self,
        _deadline: tokio::time::Instant,
    ) -> CostAnalysisDrainReport {
        self.accepting.store(false, Ordering::Release);
        CostAnalysisDrainReport {
            completed: true,
            completed_count: 1,
            ..Default::default()
        }
    }
}

fn project_backfill_run(run: UsdBackfillRunStateV2) -> UsdBackfillRunV2 {
    UsdBackfillRunV2 {
        run_id: run.run_id,
        status: run.status,
        scanned_count: usize::try_from(run.scanned_count).unwrap_or(usize::MAX),
        succeeded_count: usize::try_from(run.succeeded_count).unwrap_or(usize::MAX),
        skipped_count: usize::try_from(run.skipped_count).unwrap_or(usize::MAX),
        failed_count: usize::try_from(run.failed_count).unwrap_or(usize::MAX),
        started_at: run.started_at,
        finished_at: run.finished_at.unwrap_or(run.updated_at),
    }
}

#[cfg(test)]
#[path = "execution_audit_tests.rs"]
mod execution_audit_tests;

async fn project_request(
    database: &DatabaseRuntime,
    request_record_id: i64,
    projected_at: i64,
) -> Result<(), PersistenceError> {
    #[cfg(test)]
    let started = std::time::Instant::now();
    QueryV2Repository::rebuild_analysis_request(database, request_record_id, 1, projected_at)
        .await?;
    #[cfg(test)]
    let rebuild_elapsed = started.elapsed();
    let result =
        match QueryV2Repository::ensure_usd_projection(database, request_record_id, projected_at)
            .await
        {
            Ok(_) | Err(PersistenceError::NotFound(_)) => Ok(()),
            Err(error) => Err(error),
        };
    #[cfg(test)]
    {
        static COMPLETED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let completed = COMPLETED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if completed % 100 == 0 {
            eprintln!(
                "cost_analysis_sample completed={} rebuild_ms={} total_ms={}",
                completed,
                rebuild_elapsed.as_millis(),
                started.elapsed().as_millis(),
            );
        }
    }
    result
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for CostAnalysisService {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        project_request(
            &self.database,
            context.request_record_id,
            context.completed_at.max(0),
        )
        .await
        .map_err(|error| {
            #[cfg(test)]
            {
                static LOGGED: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                    eprintln!(
                        "cost_analysis_projection_failure request_record_id={} error={error}",
                        context.request_record_id
                    );
                }
            }
            RequestRecordPersistedSinkError::IngestFailed
        })?;
        self.reconciliation_notify.notify_one();
        Ok(())
    }
}
