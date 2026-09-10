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
    #[cfg(test)]
    pub(super) rebuild_fail_after_batches: std::sync::atomic::AtomicI64,
    #[cfg(test)]
    refresh_epoch_test_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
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
            #[cfg(test)]
            rebuild_fail_after_batches: std::sync::atomic::AtomicI64::new(-1),
            #[cfg(test)]
            refresh_epoch_test_barrier: Mutex::new(None),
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

    pub(crate) async fn refresh_request(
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
        match self.refresh_request(context.request_record_id).await {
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
    async fn refresh_retries_when_rebuild_advances_the_projection_epoch() {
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
        let rebuild = service.start_rebuild().await.unwrap();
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
        barrier.wait().await;

        let refreshed = refresh.await.unwrap().unwrap();
        assert_eq!(refreshed.projection_epoch, rebuild.projection_epoch);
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
