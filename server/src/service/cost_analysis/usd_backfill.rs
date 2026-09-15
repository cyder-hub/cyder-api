use std::{panic::AssertUnwindSafe, sync::Arc};

use chrono::Utc;
use futures::FutureExt;
use thiserror::Error;
use tokio::{sync::Notify, time::Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use cyder_database::cost_usd::{
    CostUsdBackfillRun, CostUsdBackfillRunRepository, CostUsdBackfillStatus,
    CostUsdRepositoryError, MAX_COST_USD_BACKFILL_BATCH_SIZE, ProcessCostUsdBackfillBatchInput,
};

use super::{CostAnalysisDrainReport, CostAnalysisService};

const USD_BACKFILL_BATCH_SIZE: i64 = MAX_COST_USD_BACKFILL_BATCH_SIZE;
const USD_BACKFILL_STORAGE_ERROR_CODE: &str = "USD_BACKFILL_STORAGE_FAILED";
const USD_BACKFILL_INTEGRITY_ERROR_CODE: &str = "USD_BACKFILL_INTEGRITY_FAILED";
const USD_BACKFILL_PANIC_ERROR_CODE: &str = "USD_BACKFILL_PANIC";

pub(crate) struct UsdBackfillControl {
    accepting: bool,
    task: Option<tokio::task::JoinHandle<()>>,
    cancellation: Option<CancellationToken>,
}

impl UsdBackfillControl {
    pub(crate) fn new() -> Self {
        Self {
            accepting: true,
            task: None,
            cancellation: None,
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum UsdBackfillStartError {
    #[error("USD backfill is already running")]
    AlreadyRunning(CostUsdBackfillRun),
    #[error("USD backfill is not accepting new runs")]
    ShuttingDown,
    #[error("there are no CostFact rows to backfill")]
    NoWork,
    #[error("USD backfill storage operation failed")]
    Storage(#[source] CostUsdRepositoryError),
}

impl CostAnalysisService {
    pub(crate) async fn recover_usd_backfill(&self) -> Result<Vec<String>, CostUsdRepositoryError> {
        let interrupted_at = Utc::now().timestamp_millis().max(0);
        let interrupted =
            CostUsdBackfillRunRepository::interrupt_running(self.database.as_ref(), interrupted_at)
                .await?;
        if !interrupted.is_empty() {
            crate::warn_event!(
                "cost_analysis.usd_backfill_recovered",
                interrupted_count = interrupted.len(),
            );
        }
        Ok(interrupted)
    }

    pub(crate) async fn start_usd_backfill(
        self: &Arc<Self>,
    ) -> Result<CostUsdBackfillRun, UsdBackfillStartError> {
        let mut control = self.usd_backfill.lock().await;
        if !control.accepting {
            return Err(UsdBackfillStartError::ShuttingDown);
        }
        if let Some(handle) = control.task.take() {
            if !handle.is_finished() {
                control.task = Some(handle);
                let run = self
                    .latest_running_usd_backfill()
                    .await
                    .map_err(UsdBackfillStartError::Storage)?
                    .ok_or_else(|| {
                        UsdBackfillStartError::Storage(CostUsdRepositoryError::Integrity(
                            "USD backfill owner has no running database row".to_string(),
                        ))
                    })?;
                return Err(UsdBackfillStartError::AlreadyRunning(run));
            }
            let _ = handle.await;
            control.cancellation = None;
        }

        let upper = CostUsdBackfillRunRepository::capture_scan_upper_bound(self.database.as_ref())
            .await
            .map_err(UsdBackfillStartError::Storage)?
            .ok_or(UsdBackfillStartError::NoWork)?;
        let started_at = Utc::now().timestamp_millis().max(0);
        let run = match CostUsdBackfillRunRepository::start(
            self.database.as_ref(),
            cyder_database::cost_usd::StartCostUsdBackfillInput {
                run_id: Uuid::new_v4().hyphenated().to_string(),
                scan_upper_created_at: upper.created_at,
                scan_upper_request_record_id: upper.request_record_id,
                started_at,
            },
        )
        .await
        {
            Ok(run) => run,
            Err(CostUsdRepositoryError::BackfillAlreadyRunning) => {
                let run = self
                    .latest_running_usd_backfill()
                    .await
                    .map_err(UsdBackfillStartError::Storage)?
                    .ok_or_else(|| {
                        UsdBackfillStartError::Storage(CostUsdRepositoryError::Integrity(
                            "USD backfill database owner has no running row".to_string(),
                        ))
                    })?;
                return Err(UsdBackfillStartError::AlreadyRunning(run));
            }
            Err(error) => return Err(UsdBackfillStartError::Storage(error)),
        };

        self.install_usd_backfill_task(&mut control, run.run_id.clone());
        Ok(run)
    }

    pub(crate) async fn usd_backfill_status(
        &self,
    ) -> Result<Option<CostUsdBackfillRun>, CostUsdRepositoryError> {
        CostUsdBackfillRunRepository::latest(self.database.as_ref()).await
    }

    async fn latest_running_usd_backfill(
        &self,
    ) -> Result<Option<CostUsdBackfillRun>, CostUsdRepositoryError> {
        Ok(self
            .usd_backfill_status()
            .await?
            .filter(|run| run.status == CostUsdBackfillStatus::Running))
    }

    #[cfg(test)]
    pub(crate) async fn start_usd_backfill_for_run_for_test(
        self: &Arc<Self>,
        run_id: String,
    ) -> Result<(), UsdBackfillStartError> {
        let mut control = self.usd_backfill.lock().await;
        if !control.accepting {
            return Err(UsdBackfillStartError::ShuttingDown);
        }
        if let Some(handle) = control.task.take() {
            if !handle.is_finished() {
                control.task = Some(handle);
                let run = self
                    .latest_running_usd_backfill()
                    .await
                    .map_err(UsdBackfillStartError::Storage)?
                    .ok_or_else(|| {
                        UsdBackfillStartError::Storage(CostUsdRepositoryError::Integrity(
                            "USD backfill owner has no running database row".to_string(),
                        ))
                    })?;
                return Err(UsdBackfillStartError::AlreadyRunning(run));
            }
            let _ = handle.await;
            control.cancellation = None;
        }
        self.install_usd_backfill_task(&mut control, run_id);
        Ok(())
    }

    fn install_usd_backfill_task(
        self: &Arc<Self>,
        control: &mut UsdBackfillControl,
        run_id: String,
    ) {
        let cancellation = CancellationToken::new();
        let task_cancellation = cancellation.clone();
        let service = Arc::clone(self);
        let task_run_id = run_id;
        let handle = tokio::spawn(async move {
            run_usd_backfill_supervised(service, task_run_id, task_cancellation).await;
        });
        control.cancellation = Some(cancellation);
        control.task = Some(handle);
    }

    pub(crate) async fn cancel_usd_backfill_tasks_until(
        &self,
        deadline: Instant,
    ) -> CostAnalysisDrainReport {
        let (handle, cancellation) = {
            let mut control = self.usd_backfill.lock().await;
            control.accepting = false;
            (control.task.take(), control.cancellation.take())
        };
        let Some(mut handle) = handle else {
            return CostAnalysisDrainReport {
                completed: true,
                ..CostAnalysisDrainReport::default()
            };
        };
        if let Some(cancellation) = cancellation {
            cancellation.cancel();
        }

        let mut report = CostAnalysisDrainReport::default();
        match tokio::time::timeout_at(deadline, &mut handle).await {
            Ok(_) => {
                report.completed_count = 1;
            }
            Err(_) => {
                report.timed_out = true;
                report.unfinished = 1;
                handle.abort();
                let _ = handle.await;
                report.aborted = 1;
            }
        }
        report.completed = !report.timed_out && report.completed_count == 1;
        report
    }

    pub(crate) async fn cancel_background_tasks_until(
        &self,
        deadline: Instant,
    ) -> CostAnalysisDrainReport {
        let mut report = self.cancel_rebuild_tasks_until(deadline).await;
        report.merge(self.cancel_usd_backfill_tasks_until(deadline).await);
        report
    }

    pub(crate) fn enqueue_reconciliation_retry(
        &self,
        request_record_ids: impl IntoIterator<Item = i64>,
    ) {
        let mut retry_ids = self
            .reconciliation_retry_ids
            .lock()
            .expect("cost analysis retry id mutex should not be poisoned");
        retry_ids.extend(request_record_ids);
    }

    pub(crate) fn notify_reconciliation(&self) {
        self.reconciliation_notify.notify_one();
    }

    pub(crate) fn reconciliation_notification(&self) -> &Notify {
        self.reconciliation_notify.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn pause_next_usd_backfill_for_test(
        &self,
        barrier: Arc<tokio::sync::Barrier>,
        pause: Arc<tokio::sync::Notify>,
    ) {
        *self
            .usd_backfill_test_pause
            .lock()
            .expect("USD backfill test pause mutex should not be poisoned") =
            Some((barrier, pause));
    }

    async fn refresh_backfill_projection(&self, request_record_id: i64) {
        if let Err(error) = self.refresh_request_for_background(request_record_id).await {
            self.enqueue_reconciliation_retry([request_record_id]);
            crate::warn_event!(
                "cost_analysis.usd_backfill_projection_deferred",
                request_record_id = request_record_id,
                error_category = error.category(),
            );
        }
    }
}

async fn run_usd_backfill(
    service: Arc<CostAnalysisService>,
    run_id: String,
    cancellation: CancellationToken,
) {
    loop {
        #[cfg(test)]
        let test_pause = service
            .usd_backfill_test_pause
            .lock()
            .expect("USD backfill test pause mutex should not be poisoned")
            .take();
        #[cfg(test)]
        if let Some((barrier, pause)) = test_pause {
            barrier.wait().await;
            tokio::select! {
                biased;
                () = cancellation.cancelled() => {
                    finish_interrupted(&service, &run_id).await;
                    return;
                }
                () = pause.notified() => {}
            }
        }
        let processed_at = Utc::now().timestamp_millis().max(0);
        let batch = tokio::select! {
            biased;
            () = cancellation.cancelled() => {
                finish_interrupted(&service, &run_id).await;
                return;
            }
            result = CostUsdBackfillRunRepository::process_batch(
                service.database.as_ref(),
                ProcessCostUsdBackfillBatchInput {
                    run_id: run_id.clone(),
                    batch_size: USD_BACKFILL_BATCH_SIZE,
                    processed_at,
                },
            ) => result,
        };

        let batch = match batch {
            Ok(batch) => batch,
            Err(error) => {
                finish_failed(&service, &run_id, safe_error_code(&error)).await;
                crate::warn_event!(
                    "cost_analysis.usd_backfill_failed",
                    run_id = run_id,
                    error_code = safe_error_code(&error),
                );
                return;
            }
        };

        for request_record_id in batch.succeeded_request_record_ids {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => {
                    finish_interrupted(&service, &run_id).await;
                    return;
                }
                () = service.refresh_backfill_projection(request_record_id) => {}
            }
        }
        service.notify_reconciliation();
        if batch.run.status == CostUsdBackfillStatus::Completed {
            crate::info_event!(
                "cost_analysis.usd_backfill_completed",
                run_id = run_id,
                scanned_count = batch.run.scanned_count,
                succeeded_count = batch.run.succeeded_count,
                skipped_count = batch.run.skipped_count,
            );
            return;
        }
        tokio::task::yield_now().await;
    }
}

async fn run_usd_backfill_supervised(
    service: Arc<CostAnalysisService>,
    run_id: String,
    cancellation: CancellationToken,
) {
    let result = AssertUnwindSafe(run_usd_backfill(
        Arc::clone(&service),
        run_id.clone(),
        cancellation,
    ))
    .catch_unwind()
    .await;
    if result.is_err() {
        finish_failed(&service, &run_id, USD_BACKFILL_PANIC_ERROR_CODE).await;
        crate::error_event!(
            "cost_analysis.usd_backfill_panicked",
            run_id = run_id,
            error_code = USD_BACKFILL_PANIC_ERROR_CODE,
        );
    }
}

async fn finish_interrupted(service: &CostAnalysisService, run_id: &str) {
    let interrupted_at = Utc::now().timestamp_millis().max(0);
    if let Err(_error) = CostUsdBackfillRunRepository::mark_interrupted(
        service.database.as_ref(),
        run_id,
        interrupted_at,
    )
    .await
    {
        crate::warn_event!(
            "cost_analysis.usd_backfill_interrupt_failed",
            run_id = run_id,
            error_category = "storage",
            error_code = "USD_BACKFILL_INTERRUPT_STATE_WRITE_FAILED",
        );
    }
}

async fn finish_failed(service: &CostAnalysisService, run_id: &str, error_code: &str) {
    let failed_at = Utc::now().timestamp_millis().max(0);
    if let Err(_error) = CostUsdBackfillRunRepository::mark_failed(
        service.database.as_ref(),
        run_id,
        failed_at,
        error_code,
    )
    .await
    {
        crate::warn_event!(
            "cost_analysis.usd_backfill_terminal_state_failed",
            run_id = run_id,
            error_category = "storage",
            error_code = "USD_BACKFILL_TERMINAL_STATE_WRITE_FAILED",
        );
    }
}

fn safe_error_code(error: &CostUsdRepositoryError) -> &'static str {
    match error {
        CostUsdRepositoryError::Database { .. } | CostUsdRepositoryError::Persistence(_) => {
            USD_BACKFILL_STORAGE_ERROR_CODE
        }
        CostUsdRepositoryError::Domain(_)
        | CostUsdRepositoryError::Integrity(_)
        | CostUsdRepositoryError::ContentConflict(_)
        | CostUsdRepositoryError::CostFactNotFound(_)
        | CostUsdRepositoryError::RunIdConflict(_)
        | CostUsdRepositoryError::BackfillAlreadyRunning
        | CostUsdRepositoryError::BackfillRunNotFound(_)
        | CostUsdRepositoryError::InvalidBackfillTransition(_)
        | CostUsdRepositoryError::InvalidBackfillBatchSize => USD_BACKFILL_INTEGRITY_ERROR_CODE,
    }
}

impl CostAnalysisDrainReport {
    pub(crate) fn merge(&mut self, other: Self) {
        self.completed &= other.completed;
        self.timed_out |= other.timed_out;
        self.completed_count = self.completed_count.saturating_add(other.completed_count);
        self.aborted = self.aborted.saturating_add(other.aborted);
        self.unfinished = self.unfinished.saturating_add(other.unfinished);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::{
        TestDatabase,
        cost_usd::{CostUsdBackfillRunRepository, StartCostUsdBackfillInput},
    };

    #[tokio::test]
    async fn owner_rejects_a_second_run_and_marks_cancelled_work_interrupted() {
        let database = TestDatabase::new_sqlite_default("usd-backfill-owner.sqlite").await;
        let service = Arc::new(CostAnalysisService::new(
            database.runtime(),
            crate::config::CostAnalysisConfig::default(),
        ));
        let run = CostUsdBackfillRunRepository::start(
            database.runtime().as_ref(),
            StartCostUsdBackfillInput {
                run_id: "10000000-0000-4000-8000-000000000101".to_string(),
                scan_upper_created_at: 1,
                scan_upper_request_record_id: 1,
                started_at: 1,
            },
        )
        .await
        .unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let pause = Arc::new(tokio::sync::Notify::new());
        service.pause_next_usd_backfill_for_test(Arc::clone(&barrier), pause);
        service
            .start_usd_backfill_for_run_for_test(run.run_id.clone())
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(1), barrier.wait())
            .await
            .unwrap();
        assert!(matches!(
            service
                .start_usd_backfill_for_run_for_test(run.run_id.clone())
                .await,
            Err(UsdBackfillStartError::AlreadyRunning(_))
        ));
        let report = service
            .cancel_usd_backfill_tasks_until(Instant::now() + std::time::Duration::from_secs(1))
            .await;
        assert!(report.completed);
        let stored = CostUsdBackfillRunRepository::load(database.runtime().as_ref(), run.run_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.status, CostUsdBackfillStatus::Interrupted);
    }

    #[tokio::test]
    async fn startup_recovery_interrupts_orphaned_running_runs() {
        let database = TestDatabase::new_sqlite_default("usd-backfill-recovery.sqlite").await;
        let run = CostUsdBackfillRunRepository::start(
            database.runtime().as_ref(),
            StartCostUsdBackfillInput {
                run_id: "10000000-0000-4000-8000-000000000102".to_string(),
                scan_upper_created_at: 1,
                scan_upper_request_record_id: 1,
                started_at: 1,
            },
        )
        .await
        .unwrap();
        let service = CostAnalysisService::new(
            database.runtime(),
            crate::config::CostAnalysisConfig::default(),
        );
        let interrupted = service.recover_usd_backfill().await.unwrap();
        assert_eq!(interrupted, vec![run.run_id.clone()]);
        let stored = CostUsdBackfillRunRepository::load(service.database.as_ref(), run.run_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.status, CostUsdBackfillStatus::Interrupted);
    }

    #[tokio::test]
    async fn app_state_rejects_a_new_backfill_after_shutdown_begins() {
        let database = TestDatabase::new_sqlite_default("usd-backfill-shutdown-gate.sqlite").await;
        let state = crate::service::app_state::AppState::new_for_test(database).await;
        assert_eq!(
            state.notify_external_shutdown(),
            crate::service::app_state::ServeOutcome::ExternalShutdown
        );
        assert!(matches!(
            state.start_usd_backfill().await,
            Err(UsdBackfillStartError::ShuttingDown)
        ));
        state.shutdown_persistence().await;
    }
}
