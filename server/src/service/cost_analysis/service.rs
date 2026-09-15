use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

use chrono::Utc;
use thiserror::Error;

use {
    crate::config::CostAnalysisConfig,
    crate::service::request_evidence::{
        RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
    },
    cyder_database::{
        cost_analysis::{
            CostAnalysisRepository, CostAnalysisRepositoryError, ProjectionWriteOutcome,
        },
        runtime::{DatabaseRuntime, DatabaseWorkload},
    },
};

use super::projection::{ProjectionBuildError, build_projection};

const PROJECTION_REFRESH_MAX_EPOCH_ATTEMPTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProjectionRefreshResult {
    pub(crate) projection_epoch: i64,
    pub(crate) outcome: ProjectionWriteOutcome,
}

#[derive(Debug, Error)]
pub(crate) enum CostAnalysisRefreshError {
    #[error("RequestRecord is unavailable for Cost Analysis projection")]
    RequestRecordMissing,
    #[error("Cost Analysis projection state is unavailable")]
    State(#[source] CostAnalysisRepositoryError),
    #[error("Cost Analysis projection source load failed")]
    Source(#[source] CostAnalysisRepositoryError),
    #[error("Cost Analysis projection build failed")]
    Projection(#[source] ProjectionBuildError),
    #[error("Cost Analysis projection write failed")]
    Write(#[source] CostAnalysisRepositoryError),
    #[error("Cost Analysis projection epoch changed repeatedly during refresh")]
    EpochChanged,
}

impl CostAnalysisRefreshError {
    pub(crate) const fn category(&self) -> &'static str {
        match self {
            Self::RequestRecordMissing => "request_record_missing",
            Self::State(_) => "state_load_failed",
            Self::Source(_) => "source_load_failed",
            Self::Projection { .. } => "projection_build_failed",
            Self::Write { .. } => "projection_write_failed",
            Self::EpochChanged { .. } => "projection_epoch_changed",
        }
    }
}

pub(crate) struct CostAnalysisService {
    pub(super) database: Arc<DatabaseRuntime>,
    pub(super) config: CostAnalysisConfig,
    pub(super) rebuild_accepting: AtomicBool,
    pub(super) rebuild_active: AtomicBool,
    pub(super) rebuild_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    pub(super) reconciliation_retry_ids: Mutex<BTreeSet<i64>>,
    pub(super) projection_operation_gate: Arc<tokio::sync::Mutex<()>>,
    pub(super) reconciliation_notify: Arc<tokio::sync::Notify>,
    pub(super) usd_backfill: tokio::sync::Mutex<super::usd_backfill::UsdBackfillControl>,
    #[cfg(test)]
    pub(super) rebuild_fail_after_batches: std::sync::atomic::AtomicI64,
    #[cfg(test)]
    refresh_epoch_test_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    #[cfg(test)]
    pub(super) rebuild_epoch_test_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    #[cfg(test)]
    pub(super) usd_backfill_test_pause:
        Mutex<Option<(Arc<tokio::sync::Barrier>, Arc<tokio::sync::Notify>)>>,
}

impl CostAnalysisService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, config: CostAnalysisConfig) -> Self {
        Self {
            database,
            config,
            rebuild_accepting: AtomicBool::new(true),
            rebuild_active: AtomicBool::new(false),
            rebuild_tasks: Mutex::new(Vec::new()),
            reconciliation_retry_ids: Mutex::new(BTreeSet::new()),
            projection_operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            reconciliation_notify: Arc::new(tokio::sync::Notify::new()),
            usd_backfill: tokio::sync::Mutex::new(super::usd_backfill::UsdBackfillControl::new()),
            #[cfg(test)]
            rebuild_fail_after_batches: std::sync::atomic::AtomicI64::new(-1),
            #[cfg(test)]
            refresh_epoch_test_barrier: Mutex::new(None),
            #[cfg(test)]
            rebuild_epoch_test_barrier: Mutex::new(None),
            #[cfg(test)]
            usd_backfill_test_pause: Mutex::new(None),
        }
    }

    #[cfg(test)]
    fn pause_next_refresh_before_write(&self, barrier: Arc<tokio::sync::Barrier>) {
        *self
            .refresh_epoch_test_barrier
            .lock()
            .expect("cost analysis refresh test barrier mutex should not be poisoned") =
            Some(barrier);
    }

    #[cfg(test)]
    pub(crate) fn pause_next_rebuild_after_epoch_start(&self, barrier: Arc<tokio::sync::Barrier>) {
        *self
            .rebuild_epoch_test_barrier
            .lock()
            .expect("cost analysis rebuild test barrier mutex should not be poisoned") =
            Some(barrier);
    }

    #[allow(dead_code)]
    pub(crate) async fn refresh_request_for_background(
        &self,
        request_record_id: i64,
    ) -> Result<ProjectionRefreshResult, CostAnalysisRefreshError> {
        // Explicit refresh callers may wait for the epoch owner. The shared
        // post-commit sink uses try_lock below so bulk work cannot park fanout.
        let _projection_operation = self.projection_operation_gate.lock().await;
        self.refresh_request_under_gate(request_record_id).await
    }

    #[cfg(test)]
    pub(crate) async fn refresh_request(
        &self,
        request_record_id: i64,
    ) -> Result<ProjectionRefreshResult, CostAnalysisRefreshError> {
        self.refresh_request_for_background(request_record_id).await
    }

    async fn refresh_request_under_gate(
        &self,
        request_record_id: i64,
    ) -> Result<ProjectionRefreshResult, CostAnalysisRefreshError> {
        for attempt in 1..=PROJECTION_REFRESH_MAX_EPOCH_ATTEMPTS {
            let state = CostAnalysisRepository::load_state(
                self.database.as_ref(),
                DatabaseWorkload::Background,
            )
            .await
            .map_err(CostAnalysisRefreshError::State)?;
            let mut batch = CostAnalysisRepository::load_source_batch(
                self.database.as_ref(),
                &[request_record_id],
                DatabaseWorkload::Background,
            )
            .await
            .map_err(CostAnalysisRefreshError::Source)?;
            let snapshot = batch
                .snapshots
                .pop()
                .ok_or(CostAnalysisRefreshError::RequestRecordMissing)?;
            let projection = build_projection(
                &snapshot,
                state.active_epoch,
                Utc::now().timestamp_millis().max(0),
            )
            .map_err(CostAnalysisRefreshError::Projection)?;
            #[cfg(test)]
            let refresh_epoch_test_barrier = self
                .refresh_epoch_test_barrier
                .lock()
                .expect("cost analysis refresh test barrier mutex should not be poisoned")
                .take();
            #[cfg(test)]
            if let Some(barrier) = refresh_epoch_test_barrier {
                barrier.wait().await;
                barrier.wait().await;
            }
            let outcome = CostAnalysisRepository::write_projection(
                self.database.as_ref(),
                &projection,
                DatabaseWorkload::Background,
            )
            .await
            .map_err(CostAnalysisRefreshError::Write)?;
            if outcome == ProjectionWriteOutcome::SkippedStaleEpoch {
                if attempt == PROJECTION_REFRESH_MAX_EPOCH_ATTEMPTS {
                    return Err(CostAnalysisRefreshError::EpochChanged);
                }
                crate::debug_event!(
                    "cost_analysis.projection_refresh_epoch_retry",
                    request_record_id = request_record_id,
                    projection_epoch = state.active_epoch,
                    attempt = attempt,
                );
                tokio::task::yield_now().await;
                continue;
            }
            return Ok(ProjectionRefreshResult {
                projection_epoch: state.active_epoch,
                outcome,
            });
        }
        unreachable!("cost analysis projection refresh attempts are non-empty")
    }
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for CostAnalysisService {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        // The committed RequestRecord is the durable reconciliation source.
        // Let the rebuild/rolling reconciliation pick it up without blocking
        // credit, governance, and Metrics on the shared notification worker.
        let Ok(_projection_operation) = self.projection_operation_gate.try_lock() else {
            crate::debug_event!(
                "cost_analysis.projection_refresh_deferred",
                request_record_id = context.request_record_id,
                reason = "projection_operation_active",
            );
            return Ok(());
        };
        match self
            .refresh_request_under_gate(context.request_record_id)
            .await
        {
            Ok(result) => {
                crate::debug_event!(
                    "cost_analysis.projection_refresh_completed",
                    request_record_id = context.request_record_id,
                    outcome = result.outcome.as_str(),
                );
                Ok(())
            }
            Err(error) => {
                crate::warn_event!(
                    "cost_analysis.projection_refresh_degraded",
                    request_record_id = context.request_record_id,
                    outcome = "failed",
                    error_category = error.category(),
                );
                Err(RequestRecordPersistedSinkError::IngestFailed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use {
        crate::service::{app_state::AppState, cost_analysis::CostAnalysisProjectionMode},
        cyder_database::{
            TestDatabase,
            cost_analysis::CostAnalysisRepository,
            request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
        },
        cyder_domain::request_evidence::EvidenceEnvelopeV11,
    };

    #[tokio::test]
    async fn refresh_is_idempotent_and_sink_failure_is_isolated() {
        let database = TestDatabase::new_sqlite_default("r75-cost-analysis-service.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let record =
            success_record_fixture("75a50000-0000-4000-8000-000000000701", 1_700_000_000_000);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        let request_record_id =
            match RequestRecordRepository::persist_envelope(&database, &envelope)
                .await
                .unwrap()
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                outcome => panic!("unexpected persistence outcome: {outcome:?}"),
            };
        let service = CostAnalysisService::new(database.runtime(), CostAnalysisConfig::default());
        let inserted = service.refresh_request(request_record_id).await.unwrap();
        assert_eq!(inserted.outcome, ProjectionWriteOutcome::Inserted);
        let duplicate = service.refresh_request(request_record_id).await.unwrap();
        assert_eq!(duplicate.outcome, ProjectionWriteOutcome::NoOp);
        let stored = CostAnalysisRepository::load_projection(
            &database,
            request_record_id,
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(stored.parent.request_record_id, request_record_id);

        database.runtime().close_and_drain().await;
        assert_eq!(
            service
                .on_request_record_persisted(RequestRecordPersistedContext {
                    request_record_id,
                    request_id: "75a50000-0000-4000-8000-000000000701".into(),
                    api_key_id: 101,
                    completed_at: 1_700_000_000_050,
                    credit_account: None,
                    final_error_stage: None,
                    response_visibility: cyder_domain::enums::ResponseVisibility::HeadersCommitted,
                })
                .await,
            Err(RequestRecordPersistedSinkError::IngestFailed)
        );
    }

    #[tokio::test]
    async fn app_state_fanout_projects_after_commit_and_shutdown_drains() {
        let database = TestDatabase::new_sqlite_default("r75-cost-analysis-fanout.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let state = AppState::new_for_test(database.clone()).await;
        let request_id = "75a50000-0000-4000-8000-000000000702";
        let record = success_record_fixture(request_id, 1_700_000_100_000);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        assert!(
            state
                .evidence_writer()
                .admit_envelope(envelope)
                .await
                .accepted()
        );
        let report = state.evidence_writer().flush().await.unwrap();
        assert_eq!(report.inserted, 1);
        assert_eq!(report.notification_completed, 1);
        let request = RequestRecordRepository::get_by_request_id(&database, request_id)
            .await
            .unwrap();
        let stored = CostAnalysisRepository::load_projection(
            &database,
            request.record_id(),
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .expect("post-commit Cost Analysis projection should exist");
        assert_eq!(stored.parent.request_record_id, request.record_id());
        state.shutdown_persistence().await;
        assert_eq!(state.evidence_writer().snapshot().notification_pending, 0);
    }

    #[tokio::test]
    async fn rebuild_does_not_block_post_commit_notifications_and_reconciles_deferred_records() {
        let database =
            TestDatabase::new_sqlite_default("cost-analysis-deferred-fanout.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let state = AppState::new_for_test(database.clone()).await;
        let service = state.cost_analysis();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        service.pause_next_rebuild_after_epoch_start(Arc::clone(&barrier));
        let rebuilding = Arc::clone(service);
        let rebuild =
            tokio::spawn(async move { rebuilding.rebuild_to_completion_for_test().await });
        tokio::time::timeout(Duration::from_secs(5), barrier.wait())
            .await
            .unwrap();

        let mut request_ids = Vec::new();
        for suffix in 1..=3 {
            let request_id = format!("75a50000-0000-4000-8000-{suffix:012}");
            let record = success_record_fixture(&request_id, Utc::now().timestamp_millis() - 1_000);
            let envelope = EvidenceEnvelopeV11::try_new(
                record.request_id.clone(),
                record,
                Vec::new(),
                Vec::new(),
            )
            .unwrap();
            assert!(
                state
                    .evidence_writer()
                    .admit_envelope(envelope)
                    .await
                    .accepted()
            );
            request_ids.push(request_id);
        }
        let flushed =
            tokio::time::timeout(Duration::from_secs(2), state.evidence_writer().flush()).await;
        // Always release the paused rebuild, including on regression failure.
        barrier.wait().await;
        let rebuilt = rebuild.await.unwrap();
        assert!(
            rebuilt.is_ok(),
            "rebuild failed: {rebuilt:?}; status: {:?}",
            service.status().await
        );
        let flushed = flushed
            .expect("shared notifications must finish while rebuild is paused")
            .unwrap();
        assert_eq!(flushed.notification_completed, 3);
        assert_eq!(state.evidence_writer().snapshot().notification_pending, 0);
        tokio::time::timeout(Duration::from_secs(5), async {
            while service.status().await.unwrap().mode != CostAnalysisProjectionMode::Ready {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        for request_id in request_ids {
            let record = RequestRecordRepository::get_by_request_id(&database, &request_id)
                .await
                .unwrap();
            assert!(
                CostAnalysisRepository::load_projection(
                    &database,
                    record.record_id(),
                    DatabaseWorkload::Foreground
                )
                .await
                .unwrap()
                .is_some()
            );
        }
        state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn refresh_and_rebuild_are_serialized_without_stale_epoch() {
        let database =
            TestDatabase::new_sqlite_default("r75-cost-analysis-epoch-retry.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let record =
            success_record_fixture("75a50000-0000-4000-8000-000000000703", 1_700_000_200_000);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        let request_record_id =
            match RequestRecordRepository::persist_envelope(&database, &envelope)
                .await
                .unwrap()
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                outcome => panic!("unexpected persistence outcome: {outcome:?}"),
            };
        let service = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        service.pause_next_refresh_before_write(Arc::clone(&barrier));
        let refresh_service = Arc::clone(&service);
        let refresh =
            tokio::spawn(async move { refresh_service.refresh_request(request_record_id).await });
        barrier.wait().await;
        let rebuild_service = Arc::clone(&service);
        let rebuild = tokio::spawn(async move { rebuild_service.start_rebuild().await });
        tokio::task::yield_now().await;
        assert!(
            !rebuild.is_finished(),
            "rebuild must wait for the in-flight projection refresh owner"
        );
        barrier.wait().await;
        let refreshed = refresh.await.unwrap().unwrap();
        let rebuild = rebuild.await.unwrap().unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if service.status().await.unwrap().mode == CostAnalysisProjectionMode::Ready {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("rebuild should return to READY");
        assert!(refreshed.projection_epoch < rebuild.projection_epoch);
        assert_ne!(refreshed.outcome, ProjectionWriteOutcome::SkippedStaleEpoch);
        let stored = CostAnalysisRepository::load_projection(
            &database,
            request_record_id,
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(stored.parent.projection_epoch, rebuild.projection_epoch);
        service.cancel_rebuild_tasks().await;
    }
}
