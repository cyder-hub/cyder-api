use chrono::Utc;

use crate::{
    config::CostAnalysisConfig,
    database::{
        cost_analysis::{
            CostAnalysisProjectionStateRow, CostAnalysisRepository, ProjectionWriteOutcome,
            StoredCostAnalysisProjection,
        },
        runtime::DatabaseWorkload,
    },
};

use super::{
    CostAnalysisError, CostAnalysisProjectionHealth, CostAnalysisProjectionMode,
    CostAnalysisReconciliationRequest, CostAnalysisReconciliationResult, CostAnalysisStatus,
    MAX_ANALYSIS_RANGE_MS, MAX_RECONCILIATION_BATCH_SIZE, ProjectionFreshness,
    ReconciliationClassification, ReconciliationCounts,
    projection::{
        CostAnalysisSourceSnapshot, ProjectedCostAnalysisRequest, ProjectionBuildError,
        build_projection,
    },
    service::CostAnalysisService,
};

#[derive(Debug)]
pub(super) struct ClassifiedProjection {
    pub(super) request_record_id: i64,
    pub(super) classification: ReconciliationClassification,
    pub(super) expected: Option<ProjectedCostAnalysisRequest>,
}

impl CostAnalysisService {
    pub(crate) fn config(&self) -> &CostAnalysisConfig {
        &self.config
    }

    pub(crate) async fn status(&self) -> Result<CostAnalysisStatus, CostAnalysisError> {
        let state = CostAnalysisRepository::load_state(
            self.database.as_ref(),
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        status_from_state(&state, Utc::now().timestamp_millis().max(0))
    }

    pub(crate) async fn preview_reconciliation(
        &self,
        request: CostAnalysisReconciliationRequest,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        self.reconcile(request, true, false, None).await
    }

    pub(crate) async fn run_reconciliation(
        &self,
        request: CostAnalysisReconciliationRequest,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        self.reconcile(request, false, false, None).await
    }

    pub(crate) async fn tick_reconciliation_worker(
        &self,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        let now = Utc::now().timestamp_millis().max(0);
        let safety_lag_ms =
            i64::try_from(self.config.reconciliation_safety_lag().as_millis()).unwrap_or(i64::MAX);
        let end_time = now.saturating_sub(safety_lag_ms).max(1);
        let start_time = end_time.saturating_sub(MAX_ANALYSIS_RANGE_MS);
        let range = super::CostAnalysisTimeRange::try_new(start_time, end_time)
            .map_err(|error| CostAnalysisError::InvalidRequest(error.to_string()))?;
        let limit = u16::try_from(self.config.reconciliation_batch_size).map_err(|_| {
            CostAnalysisError::InvalidRequest("reconciliation limit is invalid".into())
        })?;
        self.reconcile(
            CostAnalysisReconciliationRequest { range, limit },
            false,
            true,
            Some(end_time),
        )
        .await
    }

    async fn reconcile(
        &self,
        request: CostAnalysisReconciliationRequest,
        dry_run: bool,
        update_rolling_cursor: bool,
        persisted_before_or_at: Option<i64>,
    ) -> Result<CostAnalysisReconciliationResult, CostAnalysisError> {
        if request.limit == 0 || usize::from(request.limit) > MAX_RECONCILIATION_BATCH_SIZE {
            return Err(CostAnalysisError::InvalidRequest(format!(
                "reconciliation limit must be between 1 and {MAX_RECONCILIATION_BATCH_SIZE}"
            )));
        }
        let state = CostAnalysisRepository::load_state(
            self.database.as_ref(),
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        if state.mode != "READY" {
            if update_rolling_cursor {
                return Ok(CostAnalysisReconciliationResult {
                    range: request.range,
                    limit: request.limit,
                    dry_run,
                    counts: ReconciliationCounts::default(),
                });
            }
            return Err(CostAnalysisError::RebuildInProgress);
        }
        let now = Utc::now().timestamp_millis().max(0);
        let requested_limit = usize::from(request.limit);
        let (has_retry_tracking, retry_ids) = if update_rolling_cursor {
            let tracked = self
                .reconciliation_retry_ids
                .lock()
                .map_err(|_| CostAnalysisError::Storage)?;
            let retry_ids = if requested_limit > 1 {
                let retry_capacity = (requested_limit / 4).max(1);
                tracked
                    .iter()
                    .take(retry_capacity)
                    .copied()
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            (!tracked.is_empty(), retry_ids)
        } else {
            (false, Vec::new())
        };
        let mut scan = CostAnalysisRepository::scan_reconciliation_candidates(
            self.database.as_ref(),
            request.range.start_time,
            request.range.end_time,
            persisted_before_or_at.unwrap_or(now),
            state.active_epoch,
            update_rolling_cursor
                .then_some(state.rolling_audit_cursor_request_record_id)
                .flatten(),
            requested_limit.saturating_sub(retry_ids.len()).max(1),
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        scan.request_record_ids.extend(retry_ids);
        scan.request_record_ids.sort_unstable();
        scan.request_record_ids.dedup();
        scan.request_record_ids.truncate(requested_limit);
        let source = CostAnalysisRepository::load_source_batch(
            self.database.as_ref(),
            &scan.request_record_ids,
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        let stored = CostAnalysisRepository::load_projection_batch(
            self.database.as_ref(),
            &scan.request_record_ids,
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;

        let mut counts = ReconciliationCounts {
            scanned: u64::try_from(scan.request_record_ids.len()).unwrap_or(u64::MAX),
            ..ReconciliationCounts::default()
        };
        let mut classified = Vec::new();
        for snapshot in source.snapshots {
            let request_record_id = snapshot_id(&snapshot);
            if let Some(candidate) = classify_projection(
                snapshot,
                stored.get(&request_record_id),
                state.active_epoch,
                now,
            ) {
                record_classification(&mut counts, candidate.classification);
                classified.push(candidate);
            }
        }
        counts.pending = u64::try_from(classified.len()).unwrap_or(u64::MAX);

        if !dry_run {
            let mut failed_request_ids = Vec::new();
            for candidate in classified {
                let outcome = match (candidate.classification, candidate.expected.as_ref()) {
                    (
                        ReconciliationClassification::MissingProjection
                        | ReconciliationClassification::StaleRevision,
                        Some(expected),
                    ) => {
                        CostAnalysisRepository::write_projection(
                            self.database.as_ref(),
                            expected,
                            DatabaseWorkload::Background,
                        )
                        .await
                    }
                    (ReconciliationClassification::CorruptChild, Some(expected)) => {
                        CostAnalysisRepository::repair_projection_content(
                            self.database.as_ref(),
                            expected,
                            DatabaseWorkload::Background,
                        )
                        .await
                    }
                    _ => {
                        failed_request_ids.push(candidate.request_record_id);
                        counts.failed = counts.failed.saturating_add(1);
                        continue;
                    }
                };
                match outcome {
                    Ok(
                        ProjectionWriteOutcome::Inserted
                        | ProjectionWriteOutcome::Replaced
                        | ProjectionWriteOutcome::NoOp,
                    ) => counts.repaired = counts.repaired.saturating_add(1),
                    Ok(
                        ProjectionWriteOutcome::SkippedLowerRevision
                        | ProjectionWriteOutcome::SkippedStaleEpoch,
                    )
                    | Err(_) => {
                        failed_request_ids.push(candidate.request_record_id);
                        counts.failed = counts.failed.saturating_add(1);
                    }
                }
            }
            if update_rolling_cursor {
                let tracked_failed = {
                    let mut retry_ids = self
                        .reconciliation_retry_ids
                        .lock()
                        .map_err(|_| CostAnalysisError::Storage)?;
                    for request_record_id in &scan.request_record_ids {
                        retry_ids.remove(request_record_id);
                    }
                    retry_ids.extend(failed_request_ids);
                    u64::try_from(retry_ids.len()).unwrap_or(u64::MAX)
                };
                let unresolved_failed = if tracked_failed == 0
                    && !has_retry_tracking
                    && state.last_observed_failed > 0
                    && !scan.rolling_audit_wrapped
                {
                    u64::try_from(state.last_observed_failed).unwrap_or(u64::MAX)
                } else {
                    tracked_failed
                };
                self.update_reconciliation_state(state, &scan, &counts, unresolved_failed, now)
                    .await?;
            }
        }

        Ok(CostAnalysisReconciliationResult {
            range: request.range,
            limit: request.limit,
            dry_run,
            counts,
        })
    }

    async fn update_reconciliation_state(
        &self,
        previous: CostAnalysisProjectionStateRow,
        scan: &crate::database::cost_analysis::CostAnalysisReconciliationScan,
        counts: &ReconciliationCounts,
        unresolved_failed: u64,
        now: i64,
    ) -> Result<(), CostAnalysisError> {
        let mut replacement = previous.clone();
        replacement.last_reconciliation_at = Some(now);
        let repaired = i64::try_from(counts.repaired).unwrap_or(i64::MAX);
        let failed = i64::try_from(unresolved_failed).unwrap_or(i64::MAX);
        replacement.last_observed_pending = scan.pending_count.saturating_sub(repaired).max(failed);
        replacement.last_observed_scanned = i64::try_from(counts.scanned).unwrap_or(i64::MAX);
        replacement.last_observed_repaired = i64::try_from(counts.repaired).unwrap_or(i64::MAX);
        replacement.last_observed_failed = failed;
        replacement.source_watermark_at = scan.source_watermark_at;
        replacement.projected_watermark_at =
            if scan.pending_count > 0 && replacement.last_observed_pending == 0 {
                scan.source_watermark_at.or(scan.projected_watermark_at)
            } else {
                scan.projected_watermark_at
            };
        if unresolved_failed == 0 {
            replacement.health = "HEALTHY".into();
            replacement.last_success_at = Some(now);
            replacement.consecutive_failures = 0;
            replacement.last_safe_error_code = None;
        } else {
            replacement.health = "DEGRADED".into();
            replacement.consecutive_failures = replacement.consecutive_failures.saturating_add(1);
            replacement.last_safe_error_code = Some("RECONCILIATION_ITEM_FAILED".into());
        }
        replacement.rolling_audit_cursor_request_record_id = scan
            .next_rolling_cursor_request_record_id
            .or(previous.rolling_audit_cursor_request_record_id);
        replacement.updated_at = now.max(previous.updated_at.saturating_add(1));
        let updated = CostAnalysisRepository::compare_and_set_state(
            self.database.as_ref(),
            previous.active_epoch,
            &previous.mode,
            previous.updated_at,
            &replacement,
            DatabaseWorkload::Background,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        if !updated {
            return Err(CostAnalysisError::Storage);
        }
        Ok(())
    }
}

fn snapshot_id(snapshot: &CostAnalysisSourceSnapshot) -> i64 {
    snapshot.request.request_record_id
}

pub(super) fn classify_projection(
    snapshot: CostAnalysisSourceSnapshot,
    stored: Option<&StoredCostAnalysisProjection>,
    active_epoch: i64,
    projected_at: i64,
) -> Option<ClassifiedProjection> {
    let request_record_id = snapshot_id(&snapshot);
    let expected = match build_projection(&snapshot, active_epoch, projected_at) {
        Ok(expected) => expected,
        Err(ProjectionBuildError::CorruptLatestCostFact { .. }) => {
            return Some(ClassifiedProjection {
                request_record_id,
                classification: ReconciliationClassification::CorruptChild,
                expected: None,
            });
        }
        Err(_) => {
            return Some(ClassifiedProjection {
                request_record_id,
                classification: ReconciliationClassification::InvalidReference,
                expected: None,
            });
        }
    };
    let Some(stored) = stored else {
        return Some(ClassifiedProjection {
            request_record_id,
            classification: ReconciliationClassification::MissingProjection,
            expected: Some(expected),
        });
    };
    if stored.parent.projection_epoch != active_epoch
        || stored.parent.source_cost_fact_revision != expected.parent.source_cost_fact_revision
    {
        return Some(ClassifiedProjection {
            request_record_id,
            classification: ReconciliationClassification::StaleRevision,
            expected: Some(expected),
        });
    }
    if stored.parent.source_fingerprint != expected.parent.source_fingerprint {
        return Some(ClassifiedProjection {
            request_record_id,
            classification: ReconciliationClassification::FingerprintConflict,
            expected: None,
        });
    }
    let mut comparable_parent = expected.parent.clone();
    comparable_parent.projected_at = stored.parent.projected_at;
    if serde_json::to_value(&comparable_parent).ok() != serde_json::to_value(&stored.parent).ok()
        || serde_json::to_value(&expected.gaps).ok() != serde_json::to_value(&stored.gaps).ok()
    {
        return Some(ClassifiedProjection {
            request_record_id,
            classification: ReconciliationClassification::CorruptChild,
            expected: Some(expected),
        });
    }
    None
}

fn record_classification(
    counts: &mut ReconciliationCounts,
    classification: ReconciliationClassification,
) {
    let value = match classification {
        ReconciliationClassification::MissingProjection => &mut counts.missing_projection,
        ReconciliationClassification::StaleRevision => &mut counts.stale_revision,
        ReconciliationClassification::FingerprintConflict => &mut counts.fingerprint_conflict,
        ReconciliationClassification::CorruptChild => &mut counts.corrupt_child,
        ReconciliationClassification::InvalidReference => &mut counts.invalid_reference,
    };
    *value = value.saturating_add(1);
}

pub(super) fn status_from_state(
    state: &CostAnalysisProjectionStateRow,
    generated_at: i64,
) -> Result<CostAnalysisStatus, CostAnalysisError> {
    let mode = match state.mode.as_str() {
        "READY" => CostAnalysisProjectionMode::Ready,
        "REBUILDING" => CostAnalysisProjectionMode::Rebuilding,
        "REBUILD_FAILED" => CostAnalysisProjectionMode::RebuildFailed,
        _ => return Err(CostAnalysisError::ProjectionIntegrity),
    };
    let health = match state.health.as_str() {
        "HEALTHY" => CostAnalysisProjectionHealth::Healthy,
        "DEGRADED" => CostAnalysisProjectionHealth::Degraded,
        _ => return Err(CostAnalysisError::ProjectionIntegrity),
    };
    let freshness_lag_ms = match (state.source_watermark_at, state.projected_watermark_at) {
        (Some(source), Some(projected)) => source.saturating_sub(projected).max(0),
        (Some(source), None) => generated_at.saturating_sub(source).max(0),
        _ => 0,
    };
    let as_u64 =
        |value: i64| u64::try_from(value).map_err(|_| CostAnalysisError::ProjectionIntegrity);
    Ok(CostAnalysisStatus {
        mode,
        health,
        active_epoch: state.active_epoch,
        last_success_at: state.last_success_at,
        last_reconciliation_at: state.last_reconciliation_at,
        last_rebuild_started_at: state.last_rebuild_started_at,
        last_rebuild_completed_at: state.last_rebuild_completed_at,
        last_observed_pending: as_u64(state.last_observed_pending)?,
        last_observed_scanned: as_u64(state.last_observed_scanned)?,
        last_observed_repaired: as_u64(state.last_observed_repaired)?,
        last_observed_failed: as_u64(state.last_observed_failed)?,
        consecutive_failures: as_u64(state.consecutive_failures)?,
        last_safe_error_code: state.last_safe_error_code.clone(),
        freshness: ProjectionFreshness {
            source_watermark_at: state.source_watermark_at,
            projected_watermark_at: state.projected_watermark_at,
            freshness_lag_ms,
            generated_at,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rating::{CostFactDraft, RatingFingerprint, RatingTrigger},
        database::{
            TestDatabase,
            cost_fact::{CostFactRepository, PersistedCostFact},
            request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
        },
        service::{
            cost_analysis::projection::LatestCostFactSource, request_evidence::EvidenceEnvelopeV10,
        },
    };

    fn manual_rerate(source: &PersistedCostFact) -> CostFactDraft {
        CostFactDraft::try_new(
            RatingTrigger::ManualRerate,
            Some("reconciliation stale revision".into()),
            source.fact.status(),
            source.fact.context().cloned(),
            source.fact.calculated().cloned(),
            source.fact.known_subtotal().cloned(),
            source.fact.lines().to_vec(),
            source.fact.issues().to_vec(),
            RatingFingerprint::from_bytes([91; 32]),
        )
        .unwrap()
    }

    async fn insert_request(database: &TestDatabase, suffix: u64, received_at: i64) -> i64 {
        let request_id = format!("75a90000-0000-4000-8000-{suffix:012x}");
        let record = success_record_fixture(&request_id, received_at);
        let envelope =
            EvidenceEnvelopeV10::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        match RequestRecordRepository::persist_envelope(database, &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted { request_record_id } => request_record_id,
            outcome => panic!("unexpected persistence outcome: {outcome:?}"),
        }
    }

    #[tokio::test]
    async fn scoped_reconciliation_repairs_items_without_replacing_global_health() {
        let database = TestDatabase::new_sqlite_default("r75-reconciliation.sqlite").await;
        let now = Utc::now().timestamp_millis();
        let ids = vec![
            insert_request(&database, 1, now - 4_000).await,
            insert_request(&database, 2, now - 3_000).await,
            insert_request(&database, 3, now - 2_000).await,
            insert_request(&database, 4, now - 1_000).await,
        ];
        let service = CostAnalysisService::new(database.runtime(), CostAnalysisConfig::default());
        let request = CostAnalysisReconciliationRequest {
            range: super::super::CostAnalysisTimeRange::try_new(now - 10_000, now + 10_000)
                .unwrap(),
            limit: 4,
        };

        let preview = service
            .preview_reconciliation(request.clone())
            .await
            .unwrap();
        assert_eq!(preview.counts.missing_projection, 4);
        assert_eq!(preview.counts.pending, 4);
        assert_eq!(preview.counts.repaired, 0);
        assert!(
            CostAnalysisRepository::load_projection(
                &database,
                ids[0],
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .is_none(),
            "preview must not write projection or state"
        );
        let initial = service.run_reconciliation(request.clone()).await.unwrap();
        assert_eq!(initial.counts.missing_projection, 4);
        assert_eq!(initial.counts.repaired, 4);
        let global_state =
            CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
                .await
                .unwrap();
        let mut degraded_global = global_state.clone();
        degraded_global.health = "DEGRADED".into();
        degraded_global.last_observed_pending = 9;
        degraded_global.last_observed_scanned = 11;
        degraded_global.last_observed_repaired = 5;
        degraded_global.last_observed_failed = 7;
        degraded_global.consecutive_failures = 3;
        degraded_global.last_safe_error_code = Some("GLOBAL_RECONCILIATION_FAILURE".into());
        degraded_global.updated_at = now.max(global_state.updated_at.saturating_add(1));
        assert!(
            CostAnalysisRepository::compare_and_set_state(
                &database,
                global_state.active_epoch,
                &global_state.mode,
                global_state.updated_at,
                &degraded_global,
                DatabaseWorkload::Background,
            )
            .await
            .unwrap()
        );

        let source = CostAnalysisRepository::load_source_batch(
            &database,
            &[ids[0]],
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .snapshots
        .pop()
        .unwrap();
        let LatestCostFactSource::Valid(cost_fact) = source.latest_cost_fact else {
            panic!("fixture should have a valid CostFact");
        };
        let delayed_at = now.saturating_add(50_000);
        CostFactRepository::append_manual_at(
            &database,
            ids[0],
            &manual_rerate(&cost_fact),
            delayed_at,
        )
        .await
        .unwrap();
        let watermark_scan = CostAnalysisRepository::scan_reconciliation_candidates(
            &database,
            request.range.start_time,
            request.range.end_time,
            delayed_at.saturating_add(1),
            1,
            None,
            4,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap();
        assert_eq!(
            watermark_scan.source_watermark_at,
            Some(delayed_at),
            "the source watermark must include a delayed CostFact"
        );
        CostAnalysisRepository::corrupt_projection_for_test(
            &database,
            ids[1],
            None,
            Some("corrupt snapshot label".into()),
        )
        .await
        .unwrap();
        CostAnalysisRepository::corrupt_projection_for_test(
            &database,
            ids[2],
            Some("f".repeat(64)),
            None,
        )
        .await
        .unwrap();

        let classified = service
            .preview_reconciliation(request.clone())
            .await
            .unwrap();
        assert_eq!(classified.counts.pending, 3);
        assert_eq!(classified.counts.stale_revision, 1);
        assert_eq!(classified.counts.corrupt_child, 1);
        assert_eq!(classified.counts.fingerprint_conflict, 1);
        let repaired = service.run_reconciliation(request.clone()).await.unwrap();
        assert_eq!(repaired.counts.stale_revision, 1);
        assert_eq!(repaired.counts.corrupt_child, 1);
        assert_eq!(repaired.counts.fingerprint_conflict, 1);
        assert_eq!(repaired.counts.repaired, 2);
        assert_eq!(repaired.counts.failed, 1);
        let restored = CostAnalysisRepository::load_projection(
            &database,
            ids[1],
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .unwrap();
        assert_ne!(restored.parent.api_key_name, "corrupt snapshot label");

        let status = service.status().await.unwrap();
        assert_eq!(status.mode, CostAnalysisProjectionMode::Ready);
        assert_eq!(status.health, CostAnalysisProjectionHealth::Degraded);
        assert_eq!(status.last_observed_pending, 9);
        assert_eq!(status.last_observed_scanned, 11);
        assert_eq!(status.last_observed_repaired, 5);
        assert_eq!(status.last_observed_failed, 7);
        assert_eq!(
            status.last_safe_error_code.as_deref(),
            Some("GLOBAL_RECONCILIATION_FAILURE")
        );

        let source = CostAnalysisRepository::load_source_batch(
            &database,
            &[ids[3]],
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .snapshots
        .pop()
        .unwrap();
        let stored = CostAnalysisRepository::load_projection(
            &database,
            ids[3],
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .unwrap();
        let mut invalid_source = source.clone();
        invalid_source.request.request_id = "invalid-reference".into();
        assert_eq!(
            classify_projection(invalid_source.clone(), Some(&stored), 1, now)
                .unwrap()
                .classification,
            ReconciliationClassification::InvalidReference
        );
        let mut corrupt_source = source;
        corrupt_source.latest_cost_fact = LatestCostFactSource::Corrupt { revision: 1 };
        assert_eq!(
            classify_projection(corrupt_source, Some(&stored), 1, now)
                .unwrap()
                .classification,
            ReconciliationClassification::CorruptChild
        );
    }

    #[tokio::test]
    async fn rolling_cursor_survives_service_restart_and_worker_uses_own_config() {
        let database = TestDatabase::new_sqlite_default("r75-reconciliation-cursor.sqlite").await;
        let now = Utc::now().timestamp_millis();
        let first = insert_request(&database, 11, now - 2_000).await;
        let second = insert_request(&database, 12, now - 1_000).await;
        let config = CostAnalysisConfig {
            reconciliation_batch_size: 1,
            reconciliation_worker_interval_seconds: 1,
            reconciliation_safety_lag_seconds: 0,
        };
        let service = CostAnalysisService::new(database.runtime(), config.clone());
        service
            .run_reconciliation(CostAnalysisReconciliationRequest {
                range: super::super::CostAnalysisTimeRange::try_new(now - 10_000, now + 10_000)
                    .unwrap(),
                limit: 2,
            })
            .await
            .unwrap();
        CostAnalysisRepository::corrupt_projection_for_test(
            &database,
            first,
            Some("f".repeat(64)),
            None,
        )
        .await
        .unwrap();
        let first_tick = service.tick_reconciliation_worker().await.unwrap();
        assert_eq!(first_tick.counts.scanned, 1);
        assert_eq!(first_tick.counts.failed, 1);
        let state = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
            .await
            .unwrap();
        assert_eq!(state.rolling_audit_cursor_request_record_id, Some(first));

        let restarted = CostAnalysisService::new(database.runtime(), config);
        let second_tick = restarted.tick_reconciliation_worker().await.unwrap();
        assert_eq!(second_tick.counts.scanned, 1);
        let state = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
            .await
            .unwrap();
        assert_eq!(state.rolling_audit_cursor_request_record_id, Some(second));
        assert_eq!(state.health, "DEGRADED");
        assert_eq!(state.last_observed_failed, 1);
    }

    #[tokio::test]
    #[ignore = "requires dedicated PostgreSQL 17 database cyder_r75_migration_test"]
    async fn postgres17_reconciliation_preview_run_and_cursor_contract() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_r75_migration_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        let now = Utc::now().timestamp_millis();
        let first = insert_request(&database, 21, now - 2_000).await;
        let second = insert_request(&database, 22, now - 1_000).await;
        let service = CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig {
                reconciliation_batch_size: 1,
                reconciliation_worker_interval_seconds: 1,
                reconciliation_safety_lag_seconds: 0,
            },
        );
        let request = CostAnalysisReconciliationRequest {
            range: super::super::CostAnalysisTimeRange::try_new(now - 10_000, now + 10_000)
                .unwrap(),
            limit: 2,
        };
        assert_eq!(
            service
                .preview_reconciliation(request.clone())
                .await
                .unwrap()
                .counts
                .missing_projection,
            2
        );
        assert_eq!(
            service
                .run_reconciliation(request)
                .await
                .unwrap()
                .counts
                .repaired,
            2
        );
        service.tick_reconciliation_worker().await.unwrap();
        assert_eq!(
            CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
                .await
                .unwrap()
                .rolling_audit_cursor_request_record_id,
            Some(first)
        );
        let restarted = CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig {
                reconciliation_batch_size: 1,
                reconciliation_worker_interval_seconds: 1,
                reconciliation_safety_lag_seconds: 0,
            },
        );
        restarted.tick_reconciliation_worker().await.unwrap();
        assert_eq!(
            CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
                .await
                .unwrap()
                .rolling_audit_cursor_request_record_id,
            Some(second)
        );
    }
}
