use std::sync::{Arc, atomic::Ordering};

use chrono::Utc;

use cyder_database::{
    cost_analysis::{
        CostAnalysisProjectionStateRow, CostAnalysisRebuildOwner, CostAnalysisRebuildValidation,
        CostAnalysisRepository, ProjectionWriteOutcome,
    },
    runtime::{DatabaseBackendKind, DatabaseWorkload},
};

use super::{
    CostAnalysisError, CostAnalysisRebuildResult, PROJECTION_REBUILD_INTERRUPTED_SAFE_CODE,
    RebuildStartOutcome,
    reconciliation::{ClassifiedProjection, classify_projection},
    service::CostAnalysisService,
};

#[cfg(test)]
use super::PROJECTION_SCHEMA_UPGRADE_REQUIRED_SAFE_CODE;

const REBUILD_STABLE_VALIDATION_PASSES: usize = 2;
const REBUILD_MAX_VALIDATION_PASSES: usize = 8;

struct RebuildActiveGuard(Arc<CostAnalysisService>);

impl Drop for RebuildActiveGuard {
    fn drop(&mut self) {
        self.0.rebuild_active.store(false, Ordering::Release);
    }
}

#[derive(Debug)]
enum RebuildExecutionError {
    Storage,
    Integrity,
    Unstable,
    #[cfg(test)]
    Injected,
}

impl RebuildExecutionError {
    const fn safe_code(&self) -> &'static str {
        match self {
            Self::Storage => "REBUILD_STORAGE_FAILED",
            Self::Integrity => "REBUILD_INTEGRITY_FAILED",
            Self::Unstable => "REBUILD_DID_NOT_STABILIZE",
            #[cfg(test)]
            Self::Injected => "REBUILD_INJECTED_FAILURE",
        }
    }
}

impl CostAnalysisService {
    pub(crate) async fn record_interrupted_rebuild_on_startup(
        &self,
    ) -> Result<bool, CostAnalysisError> {
        let rebuilding_state = CostAnalysisRepository::load_state(
            self.database.as_ref(),
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        if rebuilding_state.mode != "REBUILDING" {
            return Ok(false);
        }
        let owner = rebuild_owner(&rebuilding_state)?;
        let now = Utc::now()
            .timestamp_millis()
            .max(rebuilding_state.updated_at.saturating_add(1));
        let mut failed = rebuilding_state.clone();
        failed.mode = "REBUILD_FAILED".into();
        failed.health = "DEGRADED".into();
        failed.last_observed_failed = failed.last_observed_failed.max(1);
        failed.consecutive_failures = failed.consecutive_failures.max(1);
        failed.last_safe_error_code = Some(PROJECTION_REBUILD_INTERRUPTED_SAFE_CODE.into());
        failed.updated_at = now;
        CostAnalysisRepository::finish_rebuild(
            self.database.as_ref(),
            owner,
            &failed,
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?
        .then_some(true)
        .ok_or(CostAnalysisError::ProjectionIntegrity)
    }

    pub(crate) async fn start_rebuild(
        self: &Arc<Self>,
    ) -> Result<CostAnalysisRebuildResult, CostAnalysisError> {
        self.acquire_rebuild()?;
        let guard = RebuildActiveGuard(Arc::clone(self));
        let projection_operation = Arc::clone(&self.projection_operation_gate)
            .lock_owned()
            .await;
        let rebuilding_state = match self.begin_rebuild_epoch().await {
            Ok(state) => state,
            Err(error) => return Err(error),
        };
        let projection_epoch = rebuilding_state.active_epoch;
        let owner = match rebuild_owner(&rebuilding_state) {
            Ok(owner) => owner,
            Err(error) => return Err(error),
        };
        let mut rebuild_tasks = self
            .rebuild_tasks
            .lock()
            .expect("cost analysis rebuild task mutex should not be poisoned");
        if !self.rebuild_accepting.load(Ordering::Acquire) {
            drop(rebuild_tasks);
            self.fail_rebuild(owner, &rebuilding_state, "REBUILD_SHUTDOWN")
                .await;
            return Err(CostAnalysisError::Storage);
        }
        let service = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let _projection_operation = projection_operation;
            let result = service.execute_rebuild(owner).await;
            match result {
                Ok(validation) => {
                    if service
                        .complete_rebuild(owner, &rebuilding_state, &validation)
                        .await
                        .is_ok()
                    {
                        crate::info_event!(
                            "cost_analysis.rebuild_completed",
                            projection_epoch = rebuilding_state.active_epoch,
                            source_count = validation.source_count,
                        );
                    } else {
                        service
                            .fail_rebuild(owner, &rebuilding_state, "REBUILD_FINALIZE_FAILED")
                            .await;
                        crate::warn_event!(
                            "cost_analysis.rebuild_failed",
                            projection_epoch = rebuilding_state.active_epoch,
                            error_category = "finalize_failed",
                        );
                    }
                }
                Err(error) => {
                    service
                        .fail_rebuild(owner, &rebuilding_state, error.safe_code())
                        .await;
                    crate::warn_event!(
                        "cost_analysis.rebuild_failed",
                        projection_epoch = rebuilding_state.active_epoch,
                        error_category = error.safe_code(),
                    );
                }
            }
            drop(guard);
        });
        rebuild_tasks.push(handle);
        Ok(CostAnalysisRebuildResult {
            outcome: RebuildStartOutcome::Started,
            projection_epoch,
        })
    }

    #[cfg(test)]
    pub(crate) async fn cancel_rebuild_tasks(&self) -> CostAnalysisDrainReport {
        self.cancel_rebuild_tasks_until(
            tokio::time::Instant::now() + self.database.operation_deadline(),
        )
        .await
    }

    pub(crate) async fn cancel_rebuild_tasks_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> CostAnalysisDrainReport {
        let handles = {
            let mut tasks = self
                .rebuild_tasks
                .lock()
                .expect("cost analysis rebuild task mutex should not be poisoned");
            self.rebuild_accepting.store(false, Ordering::Release);
            std::mem::take(&mut *tasks)
        };
        let task_count = handles.len();
        let mut report = CostAnalysisDrainReport::default();
        let mut retained = Vec::new();
        let mut handles = handles.into_iter();
        while let Some(mut handle) = handles.next() {
            let was_finished = handle.is_finished();
            handle.abort();
            if !was_finished {
                report.aborted = report.aborted.saturating_add(1);
            }
            match tokio::time::timeout_at(deadline, &mut handle).await {
                Ok(_) => report.completed_count = report.completed_count.saturating_add(1),
                Err(_) => {
                    report.timed_out = true;
                    report.unfinished = report.unfinished.saturating_add(1);
                    retained.push(handle);
                    for handle in handles {
                        if !handle.is_finished() {
                            report.aborted = report.aborted.saturating_add(1);
                        }
                        handle.abort();
                        report.unfinished = report.unfinished.saturating_add(1);
                        retained.push(handle);
                    }
                    break;
                }
            }
        }
        self.rebuild_tasks
            .lock()
            .expect("cost analysis rebuild task mutex should not be poisoned")
            .extend(retained);
        report.completed = !report.timed_out && report.completed_count == task_count;
        report
    }

    fn acquire_rebuild(&self) -> Result<(), CostAnalysisError> {
        if !self.rebuild_accepting.load(Ordering::Acquire) {
            return Err(CostAnalysisError::RebuildInProgress);
        }
        self.rebuild_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| CostAnalysisError::RebuildInProgress)
    }

    async fn begin_rebuild_epoch(
        &self,
    ) -> Result<CostAnalysisProjectionStateRow, CostAnalysisError> {
        for _ in 0..3 {
            let current = CostAnalysisRepository::load_state(
                self.database.as_ref(),
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| CostAnalysisError::Storage)?;
            let now = Utc::now()
                .timestamp_millis()
                .max(current.updated_at.saturating_add(1));
            let active_epoch = current
                .active_epoch
                .checked_add(1)
                .ok_or(CostAnalysisError::ProjectionIntegrity)?;
            let mut replacement = current.clone();
            replacement.active_epoch = active_epoch;
            replacement.mode = "REBUILDING".into();
            replacement.health = "DEGRADED".into();
            replacement.rolling_audit_cursor_request_record_id = None;
            replacement.source_watermark_at = None;
            replacement.projected_watermark_at = None;
            replacement.last_rebuild_started_at = Some(now);
            replacement.last_rebuild_completed_at = None;
            replacement.last_observed_pending = 0;
            replacement.last_observed_scanned = 0;
            replacement.last_observed_repaired = 0;
            replacement.last_observed_failed = 0;
            replacement.consecutive_failures = 0;
            replacement.last_safe_error_code = None;
            replacement.updated_at = now;
            if CostAnalysisRepository::begin_rebuild(
                self.database.as_ref(),
                &current,
                &replacement,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| CostAnalysisError::Storage)?
            {
                return Ok(replacement);
            }
        }
        Err(CostAnalysisError::RebuildInProgress)
    }

    async fn execute_rebuild(
        &self,
        owner: CostAnalysisRebuildOwner,
    ) -> Result<CostAnalysisRebuildValidation, RebuildExecutionError> {
        self.rebuild_sweep(owner, true).await?;
        let mut stable_passes = 0;
        for _ in 0..REBUILD_MAX_VALIDATION_PASSES {
            let repaired = self.rebuild_sweep(owner, false).await?;
            let validation = CostAnalysisRepository::validate_rebuild(
                self.database.as_ref(),
                owner.active_epoch,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| RebuildExecutionError::Storage)?;
            let consistent = validation.source_count == validation.projection_count
                && validation.source_count == validation.measure_projection_count
                && validation.inconsistent_count == 0
                && validation.orphan_measure_count == 0
                && repaired == 0;
            if consistent {
                stable_passes += 1;
                if stable_passes == REBUILD_STABLE_VALIDATION_PASSES {
                    return Ok(validation);
                }
            } else {
                stable_passes = 0;
            }
            tokio::task::yield_now().await;
        }
        Err(RebuildExecutionError::Unstable)
    }

    async fn rebuild_sweep(
        &self,
        owner: CostAnalysisRebuildOwner,
        apply_test_failpoint: bool,
    ) -> Result<u64, RebuildExecutionError> {
        let mut cursor = 0;
        let mut repaired = 0_u64;
        let mut batch_index = 0_i64;
        loop {
            let ids = CostAnalysisRepository::list_request_record_ids_after(
                self.database.as_ref(),
                cursor,
                self.config.reconciliation_batch_size,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| RebuildExecutionError::Storage)?;
            if ids.is_empty() {
                return Ok(repaired);
            }
            cursor = *ids.last().ok_or(RebuildExecutionError::Integrity)?;
            let source = CostAnalysisRepository::load_source_batch(
                self.database.as_ref(),
                &ids,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| RebuildExecutionError::Storage)?;
            let stored = CostAnalysisRepository::load_projection_batch(
                self.database.as_ref(),
                &ids,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| RebuildExecutionError::Storage)?;
            let projected_at = Utc::now().timestamp_millis().max(0);
            for snapshot in source.snapshots {
                let request_record_id = snapshot.request.request_record_id;
                if let Some(candidate) = classify_projection(
                    snapshot,
                    stored.get(&request_record_id),
                    owner.active_epoch,
                    projected_at,
                ) {
                    self.repair_rebuild_candidate(owner, candidate).await?;
                    repaired = repaired.saturating_add(1);
                    if self.database.backend() == DatabaseBackendKind::Sqlite && repaired % 32 == 1
                    {
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    }
                }
            }
            #[cfg(test)]
            if apply_test_failpoint
                && self.rebuild_fail_after_batches.load(Ordering::Acquire) == batch_index
            {
                return Err(RebuildExecutionError::Injected);
            }
            let _ = apply_test_failpoint;
            batch_index = batch_index.saturating_add(1);
            tokio::task::yield_now().await;
        }
    }

    async fn repair_rebuild_candidate(
        &self,
        owner: CostAnalysisRebuildOwner,
        candidate: ClassifiedProjection,
    ) -> Result<(), RebuildExecutionError> {
        use super::ReconciliationClassification::{
            CorruptChild, FingerprintConflict, InvalidReference, MissingProjection,
        };
        let result = match (candidate.classification, candidate.expected.as_ref()) {
            (MissingProjection | CorruptChild | FingerprintConflict, Some(expected)) => {
                CostAnalysisRepository::write_rebuild_projection(
                    self.database.as_ref(),
                    owner,
                    expected,
                    DatabaseWorkload::Background,
                )
                .await
            }
            (FingerprintConflict | InvalidReference | CorruptChild, _)
            | (MissingProjection, None) => {
                return Err(RebuildExecutionError::Integrity);
            }
        };
        match result {
            Ok(
                ProjectionWriteOutcome::Inserted
                | ProjectionWriteOutcome::Replaced
                | ProjectionWriteOutcome::NoOp,
            ) => Ok(()),
            Ok(ProjectionWriteOutcome::SkippedStaleEpoch) => Err(RebuildExecutionError::Unstable),
            Err(_) => Err(RebuildExecutionError::Storage),
        }
    }

    async fn complete_rebuild(
        &self,
        owner: CostAnalysisRebuildOwner,
        rebuilding_state: &CostAnalysisProjectionStateRow,
        validation: &CostAnalysisRebuildValidation,
    ) -> Result<(), CostAnalysisError> {
        let now = Utc::now()
            .timestamp_millis()
            .max(rebuilding_state.updated_at.saturating_add(1));
        let mut ready = rebuilding_state.clone();
        ready.mode = "READY".into();
        ready.health = "HEALTHY".into();
        ready.source_watermark_at = validation.source_watermark_at;
        ready.projected_watermark_at = validation.projected_watermark_at;
        ready.last_success_at = Some(now);
        ready.last_rebuild_completed_at = Some(now);
        ready.last_observed_pending = 0;
        ready.last_observed_scanned = validation.source_count;
        ready.last_observed_repaired = validation.projection_count;
        ready.last_observed_failed = 0;
        ready.consecutive_failures = 0;
        ready.last_safe_error_code = None;
        ready.updated_at = now;
        let updated = CostAnalysisRepository::finish_rebuild(
            self.database.as_ref(),
            owner,
            &ready,
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        if updated {
            Ok(())
        } else {
            Err(CostAnalysisError::RebuildInProgress)
        }
    }

    async fn fail_rebuild(
        &self,
        owner: CostAnalysisRebuildOwner,
        rebuilding_state: &CostAnalysisProjectionStateRow,
        code: &str,
    ) {
        let now = Utc::now()
            .timestamp_millis()
            .max(rebuilding_state.updated_at.saturating_add(1));
        let mut failed = rebuilding_state.clone();
        failed.mode = "REBUILD_FAILED".into();
        failed.health = "DEGRADED".into();
        failed.last_observed_failed = 1;
        failed.consecutive_failures = 1;
        failed.last_safe_error_code = Some(code.into());
        failed.updated_at = now;
        let _ = CostAnalysisRepository::finish_rebuild(
            self.database.as_ref(),
            owner,
            &failed,
            DatabaseWorkload::Background,
        )
        .await;
    }

    #[cfg(test)]
    pub(crate) async fn rebuild_to_completion_for_test(
        self: &Arc<Self>,
    ) -> Result<i64, CostAnalysisError> {
        self.acquire_rebuild()?;
        let guard = RebuildActiveGuard(Arc::clone(self));
        let _projection_operation = self.projection_operation_gate.lock().await;
        let state = self.begin_rebuild_epoch().await?;
        let rebuild_epoch_test_barrier = self
            .rebuild_epoch_test_barrier
            .lock()
            .expect("cost analysis rebuild test barrier mutex should not be poisoned")
            .take();
        if let Some(barrier) = rebuild_epoch_test_barrier {
            barrier.wait().await;
            barrier.wait().await;
        }
        let owner = rebuild_owner(&state)?;
        let result = self.execute_rebuild(owner).await;
        match result {
            Ok(validation) => self.complete_rebuild(owner, &state, &validation).await?,
            Err(error) => {
                self.fail_rebuild(owner, &state, error.safe_code()).await;
                drop(guard);
                return Err(CostAnalysisError::Storage);
            }
        }
        let epoch = state.active_epoch;
        drop(guard);
        Ok(epoch)
    }

    #[cfg(test)]
    pub(super) fn inject_rebuild_failure_after_batches(&self, batches: i64) {
        self.rebuild_fail_after_batches
            .store(batches, Ordering::Release);
    }
}

fn rebuild_owner(
    state: &CostAnalysisProjectionStateRow,
) -> Result<CostAnalysisRebuildOwner, CostAnalysisError> {
    Ok(CostAnalysisRebuildOwner {
        active_epoch: state.active_epoch,
        started_at: state
            .last_rebuild_started_at
            .ok_or(CostAnalysisError::ProjectionIntegrity)?,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CostAnalysisDrainReport {
    pub(crate) completed: bool,
    pub(crate) timed_out: bool,
    pub(crate) completed_count: usize,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use {
        crate::config::CostAnalysisConfig,
        crate::service::{
            bootstrap::TestAppStateBuilder,
            cost_analysis::{
                CostAnalysisInterval, CostAnalysisPeriodSummaryRequest,
                CostAnalysisProjectionHealth, CostAnalysisProjectionMode, CostAnalysisScopeRequest,
                CostAnalysisTimezone,
            },
        },
        cyder_database::{
            TestDatabase,
            request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
        },
        cyder_domain::{
            cost::analysis::{CostAnalysisFilter, CostAnalysisTimeRange},
            request_evidence::EvidenceEnvelopeV11,
        },
    };

    #[tokio::test(start_paused = true)]
    async fn rebuild_expired_deadline_aborts_retains_and_closes_admission() {
        let database = TestDatabase::new_sqlite_default("cost-analysis-expired-drain.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let service = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        service
            .rebuild_tasks
            .lock()
            .expect("rebuild task registry should not poison")
            .push(tokio::spawn(async { std::future::pending::<()>().await }));

        let first = service
            .cancel_rebuild_tasks_until(tokio::time::Instant::now())
            .await;
        assert!(!first.completed);
        assert!(first.timed_out);
        assert_eq!(first.completed_count, 0);
        assert_eq!(first.aborted, 1);
        assert_eq!(first.unfinished, 1);
        assert_eq!(
            service
                .rebuild_tasks
                .lock()
                .expect("rebuild task registry should not poison")
                .len(),
            1
        );
        assert_eq!(
            service.start_rebuild().await,
            Err(CostAnalysisError::RebuildInProgress)
        );

        tokio::task::yield_now().await;
        let repeated = service
            .cancel_rebuild_tasks_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await;
        assert!(repeated.completed);
        assert_eq!(repeated.completed_count, 1);
        assert!(
            service
                .rebuild_tasks
                .lock()
                .expect("rebuild task registry should not poison")
                .is_empty()
        );
    }

    async fn insert_request(database: &TestDatabase, suffix: u64, received_at: i64) -> i64 {
        let request_id = format!("75b00000-0000-4000-8000-{suffix:012x}");
        let record = success_record_fixture(&request_id, received_at);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        for attempt in 0..50 {
            match RequestRecordRepository::persist_envelope(database, &envelope).await {
                Ok(PersistOutcome::Inserted {
                    request_record_id, ..
                })
                | Ok(PersistOutcome::AlreadyPersisted { request_record_id }) => {
                    return request_record_id;
                }
                Ok(outcome) => panic!("unexpected persistence outcome: {outcome:?}"),
                Err(error) if error.is_transient() && attempt < 49 => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => panic!("request persistence failed after retry: {error:?}"),
            }
        }
        unreachable!("request persistence retry loop must return")
    }

    async fn wait_for_terminal(service: &CostAnalysisService) -> super::super::CostAnalysisStatus {
        for _ in 0..200 {
            let status = service.status().await.unwrap();
            if status.mode != CostAnalysisProjectionMode::Rebuilding {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("rebuild did not reach a terminal state");
    }

    #[tokio::test]
    async fn clean_projection_stays_ready_without_rebuild() {
        let database = TestDatabase::new_sqlite_default("cost-analysis-clean-startup.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;

        let app_state = TestAppStateBuilder::new(database).build().await;
        let status = app_state.cost_analysis().status().await.unwrap();
        assert_eq!(status.mode, CostAnalysisProjectionMode::Ready);
        assert_eq!(status.health, CostAnalysisProjectionHealth::Healthy);
        assert_eq!(status.active_epoch, 1);
        assert_eq!(status.last_rebuild_started_at, None);
        app_state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn schema_upgrade_projection_waits_for_explicit_rebuild() {
        let database =
            TestDatabase::new_sqlite_default("cost-analysis-manual-recovery.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let now = Utc::now().timestamp_millis();
        insert_request(&database, 901, now - 1_000).await;

        let initial = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        assert_eq!(initial.rebuild_to_completion_for_test().await.unwrap(), 2);
        database
            .execute_sqlite_batch(format!(
                "UPDATE cost_analysis_projection_state
                 SET mode = 'REBUILD_FAILED',
                     health = 'DEGRADED',
                     last_safe_error_code = '{PROJECTION_SCHEMA_UPGRADE_REQUIRED_SAFE_CODE}',
                     updated_at = updated_at + 1
                 WHERE id = 1;"
            ))
            .await
            .unwrap();

        let request = CostAnalysisPeriodSummaryRequest {
            scope: CostAnalysisScopeRequest {
                range: CostAnalysisTimeRange::try_new(now - 10_000, now + 10_000).unwrap(),
                timezone: Some("UTC".into()),
                filters: CostAnalysisFilter::default(),
            },
            interval: CostAnalysisInterval::Day,
        };
        let app_state = TestAppStateBuilder::new(database.clone()).build().await;
        let status = app_state.cost_analysis().status().await.unwrap();
        assert_eq!(status.mode, CostAnalysisProjectionMode::RebuildFailed);
        assert_eq!(status.health, CostAnalysisProjectionHealth::Degraded);
        assert_eq!(status.active_epoch, 2);
        assert_eq!(
            status.last_safe_error_code.as_deref(),
            Some(PROJECTION_SCHEMA_UPGRADE_REQUIRED_SAFE_CODE),
        );
        assert_eq!(
            app_state
                .cost_analysis()
                .period_summary(request.clone(), CostAnalysisTimezone::parse("UTC").unwrap())
                .await,
            Err(CostAnalysisError::ProjectionUnavailable),
        );

        let started = app_state.cost_analysis().start_rebuild().await.unwrap();
        assert_eq!(started.outcome, RebuildStartOutcome::Started);
        assert_eq!(started.projection_epoch, 3);
        let status = wait_for_terminal(app_state.cost_analysis()).await;
        assert_eq!(status.mode, CostAnalysisProjectionMode::Ready);
        assert_eq!(status.health, CostAnalysisProjectionHealth::Healthy);
        assert_eq!(status.active_epoch, 3);
        let summary = app_state
            .cost_analysis()
            .period_summary(request, CostAnalysisTimezone::parse("UTC").unwrap())
            .await
            .unwrap();
        assert_eq!(summary.totals.request_count, 1);
        app_state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn interrupted_projection_is_marked_failed_without_restarting() {
        let database =
            TestDatabase::new_sqlite_default("cost-analysis-interrupted-recovery.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        database
            .execute_sqlite_batch(
                "UPDATE cost_analysis_projection_state
                 SET active_epoch = 2,
                     mode = 'REBUILDING',
                     health = 'DEGRADED',
                     last_rebuild_started_at = updated_at + 1,
                     updated_at = updated_at + 1
                 WHERE id = 1;",
            )
            .await
            .unwrap();

        let app_state = TestAppStateBuilder::new(database).build().await;
        let status = app_state.cost_analysis().status().await.unwrap();
        assert_eq!(status.mode, CostAnalysisProjectionMode::RebuildFailed);
        assert_eq!(status.health, CostAnalysisProjectionHealth::Degraded);
        assert_eq!(status.active_epoch, 2);
        assert_eq!(status.last_rebuild_completed_at, None);
        assert_eq!(
            status.last_safe_error_code.as_deref(),
            Some(PROJECTION_REBUILD_INTERRUPTED_SAFE_CODE),
        );
        assert_eq!(status.consecutive_failures, 1);
        app_state.shutdown_persistence().await;
    }

    async fn rebuild_contract(database: &TestDatabase) {
        let now = Utc::now().timestamp_millis();
        let mut ids = Vec::new();
        for suffix in 1..=20 {
            ids.push(insert_request(database, suffix, now - 30_000 + suffix as i64).await);
        }
        let service = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig {
                reconciliation_batch_size: 1,
                reconciliation_worker_interval_seconds: 60,
                reconciliation_safety_lag_seconds: 0,
            },
        ));
        let started = service.start_rebuild().await.unwrap();
        assert_eq!(started.outcome, RebuildStartOutcome::Started);
        assert_eq!(started.projection_epoch, 2);
        assert_eq!(
            service.start_rebuild().await,
            Err(CostAnalysisError::RebuildInProgress)
        );

        ids.push(insert_request(database, 21, now - 500).await);

        let status = wait_for_terminal(&service).await;
        assert_eq!(status.mode, CostAnalysisProjectionMode::Ready);
        assert_eq!(status.health, CostAnalysisProjectionHealth::Healthy);
        assert_eq!(status.active_epoch, 2);
        assert_eq!(status.last_observed_pending, 0);
        let validation =
            CostAnalysisRepository::validate_rebuild(database, 2, DatabaseWorkload::Foreground)
                .await
                .unwrap();
        assert_eq!(validation.source_count, 21);
        assert_eq!(validation.projection_count, 21);
        assert_eq!(validation.measure_projection_count, 21);
        assert_eq!(validation.inconsistent_count, 0);
        assert_eq!(validation.orphan_measure_count, 0);
        let projections = CostAnalysisRepository::load_projection_batch(
            database,
            &ids,
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap();
        assert_eq!(projections.len(), ids.len());
        assert!(
            projections
                .values()
                .all(|projection| projection.parent.projection_epoch == 2)
        );
    }

    #[tokio::test]
    async fn sqlite_rebuild_handles_empty_concurrency_double_submit_failure_and_restart() {
        let database = TestDatabase::new_sqlite_default("r75-rebuild.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let empty = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        assert_eq!(empty.rebuild_to_completion_for_test().await.unwrap(), 2);
        let empty_validation =
            CostAnalysisRepository::validate_rebuild(&database, 2, DatabaseWorkload::Foreground)
                .await
                .unwrap();
        assert_eq!(empty_validation.source_count, 0);
        assert_eq!(empty_validation.projection_count, 0);

        let now = Utc::now().timestamp_millis();
        for suffix in 101..=103 {
            insert_request(&database, suffix, now - 1_000).await;
        }
        let failing = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig {
                reconciliation_batch_size: 1,
                ..CostAnalysisConfig::default()
            },
        ));
        failing.inject_rebuild_failure_after_batches(0);
        assert_eq!(
            failing.rebuild_to_completion_for_test().await,
            Err(CostAnalysisError::Storage)
        );
        let failed = failing.status().await.unwrap();
        assert_eq!(failed.mode, CostAnalysisProjectionMode::RebuildFailed);
        assert_eq!(failed.health, CostAnalysisProjectionHealth::Degraded);
        assert_eq!(
            failed.last_safe_error_code.as_deref(),
            Some("REBUILD_INJECTED_FAILURE")
        );

        let crashed = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        let rebuilding = crashed.begin_rebuild_epoch().await.unwrap();
        assert_eq!(rebuilding.mode, "REBUILDING");
        drop(crashed);
        let restarted = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        let recovered_epoch = restarted.rebuild_to_completion_for_test().await.unwrap();
        assert_eq!(recovered_epoch, rebuilding.active_epoch + 1);
        assert_eq!(
            restarted.status().await.unwrap().mode,
            CostAnalysisProjectionMode::Ready
        );

        let second_database =
            TestDatabase::new_sqlite_default("r75-rebuild-concurrency.sqlite").await;
        second_database
            .seed_terminal_evidence_identity_fixture()
            .await;
        rebuild_contract(&second_database).await;

        let cancelled_database =
            TestDatabase::new_sqlite_default("r75-rebuild-cancel.sqlite").await;
        cancelled_database
            .seed_terminal_evidence_identity_fixture()
            .await;
        for suffix in 201..=220 {
            insert_request(&cancelled_database, suffix, now - 2_000).await;
        }
        let cancelled = Arc::new(CostAnalysisService::new(
            cancelled_database.runtime(),
            CostAnalysisConfig {
                reconciliation_batch_size: 1,
                ..CostAnalysisConfig::default()
            },
        ));
        cancelled.start_rebuild().await.unwrap();
        cancelled.cancel_rebuild_tasks().await;
        assert_eq!(
            cancelled.status().await.unwrap().mode,
            CostAnalysisProjectionMode::Rebuilding,
            "cancellation must preserve a diagnostic mode for restart recovery"
        );
        let restart_after_cancel = Arc::new(CostAnalysisService::new(
            cancelled_database.runtime(),
            CostAnalysisConfig::default(),
        ));
        restart_after_cancel
            .rebuild_to_completion_for_test()
            .await
            .unwrap();
        assert_eq!(
            restart_after_cancel.status().await.unwrap().mode,
            CostAnalysisProjectionMode::Ready
        );
    }

    #[tokio::test]
    #[ignore = "requires dedicated PostgreSQL 17 database cyder_r75_migration_test"]
    async fn postgres17_rebuild_concurrency_and_validation_contract() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_r75_migration_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        database.seed_terminal_evidence_identity_fixture().await;
        rebuild_contract(&database).await;
    }
}
