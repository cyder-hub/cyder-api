use std::sync::{Arc, atomic::Ordering};

use chrono::Utc;

use crate::database::{
    cost_analysis::{
        CostAnalysisProjectionStateRow, CostAnalysisRebuildValidation, CostAnalysisRepository,
        ProjectionWriteOutcome,
    },
    runtime::{DatabaseBackendKind, DatabaseWorkload},
};

use super::{
    CostAnalysisError, CostAnalysisRebuildResult, RebuildStartOutcome,
    reconciliation::{ClassifiedProjection, classify_projection},
    service::CostAnalysisService,
};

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
    Injected,
}

impl RebuildExecutionError {
    const fn safe_code(&self) -> &'static str {
        match self {
            Self::Storage => "REBUILD_STORAGE_FAILED",
            Self::Integrity => "REBUILD_INTEGRITY_FAILED",
            Self::Unstable => "REBUILD_DID_NOT_STABILIZE",
            Self::Injected => "REBUILD_INJECTED_FAILURE",
        }
    }
}

impl CostAnalysisService {
    pub(crate) async fn start_rebuild(
        self: &Arc<Self>,
    ) -> Result<CostAnalysisRebuildResult, CostAnalysisError> {
        self.acquire_rebuild()?;
        let rebuilding_state = match self.begin_rebuild_epoch().await {
            Ok(state) => state,
            Err(error) => {
                self.rebuild_active.store(false, Ordering::Release);
                return Err(error);
            }
        };
        let projection_epoch = rebuilding_state.active_epoch;
        let service = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let guard = RebuildActiveGuard(Arc::clone(&service));
            let result = service.execute_rebuild(rebuilding_state.clone()).await;
            match result {
                Ok(validation) => {
                    if service
                        .complete_rebuild(&rebuilding_state, &validation)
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
                            .fail_rebuild(&rebuilding_state, "REBUILD_FINALIZE_FAILED")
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
                        .fail_rebuild(&rebuilding_state, error.safe_code())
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
        self.rebuild_tasks
            .lock()
            .expect("cost analysis rebuild task mutex should not be poisoned")
            .push(handle);
        Ok(CostAnalysisRebuildResult {
            outcome: RebuildStartOutcome::Started,
            projection_epoch,
        })
    }

    pub(crate) async fn cancel_rebuild_tasks(&self) {
        let handles = std::mem::take(
            &mut *self
                .rebuild_tasks
                .lock()
                .expect("cost analysis rebuild task mutex should not be poisoned"),
        );
        for handle in handles {
            handle.abort();
            let _ = handle.await;
        }
    }

    fn acquire_rebuild(&self) -> Result<(), CostAnalysisError> {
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
            replacement.health = "HEALTHY".into();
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
        rebuilding_state: CostAnalysisProjectionStateRow,
    ) -> Result<CostAnalysisRebuildValidation, RebuildExecutionError> {
        self.rebuild_sweep(rebuilding_state.active_epoch, true)
            .await?;
        let mut stable_passes = 0;
        for _ in 0..REBUILD_MAX_VALIDATION_PASSES {
            let repaired = self
                .rebuild_sweep(rebuilding_state.active_epoch, false)
                .await?;
            let validation = CostAnalysisRepository::validate_rebuild(
                self.database.as_ref(),
                rebuilding_state.active_epoch,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(|_| RebuildExecutionError::Storage)?;
            let consistent = validation.source_count == validation.projection_count
                && validation.inconsistent_count == 0
                && validation.orphan_gap_count == 0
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
        projection_epoch: i64,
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
                    projection_epoch,
                    projected_at,
                ) {
                    self.repair_rebuild_candidate(candidate).await?;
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
        candidate: ClassifiedProjection,
    ) -> Result<(), RebuildExecutionError> {
        use super::ReconciliationClassification::{
            CorruptChild, FingerprintConflict, InvalidReference, MissingProjection, StaleRevision,
        };
        let result = match (candidate.classification, candidate.expected.as_ref()) {
            (MissingProjection | StaleRevision, Some(expected)) => {
                CostAnalysisRepository::write_projection(
                    self.database.as_ref(),
                    expected,
                    DatabaseWorkload::Background,
                )
                .await
            }
            (CorruptChild, Some(expected)) => {
                CostAnalysisRepository::repair_projection_content(
                    self.database.as_ref(),
                    expected,
                    DatabaseWorkload::Background,
                )
                .await
            }
            (FingerprintConflict | InvalidReference | CorruptChild, _)
            | (MissingProjection | StaleRevision, None) => {
                return Err(RebuildExecutionError::Integrity);
            }
        };
        match result {
            Ok(
                ProjectionWriteOutcome::Inserted
                | ProjectionWriteOutcome::Replaced
                | ProjectionWriteOutcome::NoOp,
            ) => Ok(()),
            Ok(
                ProjectionWriteOutcome::SkippedLowerRevision
                | ProjectionWriteOutcome::SkippedStaleEpoch,
            ) => Err(RebuildExecutionError::Unstable),
            Err(_) => Err(RebuildExecutionError::Storage),
        }
    }

    async fn complete_rebuild(
        &self,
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
        let updated = CostAnalysisRepository::compare_and_set_state(
            self.database.as_ref(),
            rebuilding_state.active_epoch,
            &rebuilding_state.mode,
            rebuilding_state.updated_at,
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

    async fn fail_rebuild(&self, rebuilding_state: &CostAnalysisProjectionStateRow, code: &str) {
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
        let _ = CostAnalysisRepository::compare_and_set_state(
            self.database.as_ref(),
            rebuilding_state.active_epoch,
            &rebuilding_state.mode,
            rebuilding_state.updated_at,
            &failed,
            DatabaseWorkload::Background,
        )
        .await;
    }

    #[cfg(test)]
    pub(super) async fn rebuild_to_completion_for_test(
        self: &Arc<Self>,
    ) -> Result<i64, CostAnalysisError> {
        self.acquire_rebuild()?;
        let guard = RebuildActiveGuard(Arc::clone(self));
        let state = self.begin_rebuild_epoch().await?;
        let result = self.execute_rebuild(state.clone()).await;
        match result {
            Ok(validation) => self.complete_rebuild(&state, &validation).await?,
            Err(error) => {
                self.fail_rebuild(&state, error.safe_code()).await;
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        config::CostAnalysisConfig,
        cost::rating::{CostFactDraft, RatingFingerprint, RatingTrigger},
        database::{
            TestDatabase,
            cost_fact::{CostFactRepository, PersistedCostFact},
            request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
        },
        service::{
            cost_analysis::{CostAnalysisProjectionHealth, CostAnalysisProjectionMode},
            request_evidence::EvidenceEnvelopeV10,
        },
    };

    async fn insert_request(database: &TestDatabase, suffix: u64, received_at: i64) -> i64 {
        let request_id = format!("75b00000-0000-4000-8000-{suffix:012x}");
        let record = success_record_fixture(&request_id, received_at);
        let envelope =
            EvidenceEnvelopeV10::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        for attempt in 0..50 {
            match RequestRecordRepository::persist_envelope(database, &envelope).await {
                Ok(PersistOutcome::Inserted { request_record_id })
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

    async fn latest_cost_fact(
        database: &TestDatabase,
        request_record_id: i64,
    ) -> PersistedCostFact {
        let source = CostAnalysisRepository::load_source_batch(
            database,
            &[request_record_id],
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .snapshots
        .pop()
        .unwrap();
        let super::super::projection::LatestCostFactSource::Valid(cost_fact) =
            source.latest_cost_fact
        else {
            panic!("fixture should have valid CostFact");
        };
        cost_fact
    }

    fn rerate(source: &PersistedCostFact) -> CostFactDraft {
        CostFactDraft::try_new(
            RatingTrigger::ManualRerate,
            Some("concurrent rebuild rerate".into()),
            source.fact.status(),
            source.fact.context().cloned(),
            source.fact.calculated().cloned(),
            source.fact.known_subtotal().cloned(),
            source.fact.lines().to_vec(),
            source.fact.issues().to_vec(),
            RatingFingerprint::from_bytes([92; 32]),
        )
        .unwrap()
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

    async fn rebuild_contract(database: &TestDatabase) {
        let now = Utc::now().timestamp_millis();
        let mut ids = Vec::new();
        for suffix in 1..=20 {
            ids.push(insert_request(database, suffix, now - 30_000 + suffix as i64).await);
        }
        let first_cost_fact = latest_cost_fact(database, ids[0]).await;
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

        let appended =
            CostFactRepository::append_manual(database, ids[0], &rerate(&first_cost_fact))
                .await
                .unwrap();
        assert_eq!(appended.aggregate.revision, 2);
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
        assert_eq!(validation.inconsistent_count, 0);
        assert_eq!(validation.orphan_gap_count, 0);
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
        assert_eq!(projections[&ids[0]].parent.source_cost_fact_revision, 2);
    }

    #[tokio::test]
    async fn sqlite_rebuild_handles_empty_concurrency_double_submit_failure_and_restart() {
        let database = TestDatabase::new_sqlite_default("r75-rebuild.sqlite").await;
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
        rebuild_contract(&second_database).await;

        let cancelled_database =
            TestDatabase::new_sqlite_default("r75-rebuild-cancel.sqlite").await;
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
        rebuild_contract(&database).await;
    }
}
