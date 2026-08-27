use super::registry::WorkerRegistry;
use crate::service::app_state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShutdownPhase {
    PeriodicWorkers,
    CostAnalysisRebuild,
    RequestCleanup,
    RequestArtifactReconciler,
    RequestArtifactDrain,
    RequestEvidenceFinalization,
    RequestRecordDrain,
    DatabaseRuntime,
}

impl ShutdownPhase {
    #[cfg(test)]
    pub(super) const ORDERED: [Self; 8] = [
        Self::PeriodicWorkers,
        Self::CostAnalysisRebuild,
        Self::RequestCleanup,
        Self::RequestArtifactReconciler,
        Self::RequestArtifactDrain,
        Self::RequestEvidenceFinalization,
        Self::RequestRecordDrain,
        Self::DatabaseRuntime,
    ];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::PeriodicWorkers => "periodic_workers",
            Self::CostAnalysisRebuild => "cost_analysis_rebuild",
            Self::RequestCleanup => "request_cleanup",
            Self::RequestArtifactReconciler => "request_artifact_reconciler",
            Self::RequestArtifactDrain => "request_artifact_drain",
            Self::RequestEvidenceFinalization => "request_evidence_finalization",
            Self::RequestRecordDrain => "request_record_drain",
            Self::DatabaseRuntime => "database_runtime",
        }
    }
}

pub(super) async fn run(app_state: &AppState, registry: &WorkerRegistry) {
    phase_started(ShutdownPhase::PeriodicWorkers);
    registry
        .stop_and_join(app_state.database().operation_deadline())
        .await;
    phase_completed(ShutdownPhase::PeriodicWorkers);

    phase_started(ShutdownPhase::CostAnalysisRebuild);
    app_state.cost_analysis().cancel_rebuild_tasks().await;
    phase_completed(ShutdownPhase::CostAnalysisRebuild);

    phase_started(ShutdownPhase::RequestCleanup);
    app_state
        .infra()
        .drain_request_cleanup_tasks(app_state.database().operation_deadline())
        .await;
    phase_completed(ShutdownPhase::RequestCleanup);

    let artifact_shutdown_deadline =
        tokio::time::Instant::now() + app_state.artifact_shutdown_timeout();
    phase_started(ShutdownPhase::RequestArtifactReconciler);
    app_state
        .artifact_reconciler()
        .shutdown_until(artifact_shutdown_deadline)
        .await;
    phase_completed(ShutdownPhase::RequestArtifactReconciler);

    phase_started(ShutdownPhase::RequestArtifactDrain);
    app_state
        .artifact_writer()
        .close_and_drain_until(artifact_shutdown_deadline)
        .await;
    phase_completed(ShutdownPhase::RequestArtifactDrain);

    phase_started(ShutdownPhase::RequestEvidenceFinalization);
    app_state.evidence_finalizer().close_and_drain().await;
    phase_completed(ShutdownPhase::RequestEvidenceFinalization);

    phase_started(ShutdownPhase::RequestRecordDrain);
    app_state.evidence_writer().close_and_drain().await;
    phase_completed(ShutdownPhase::RequestRecordDrain);

    phase_started(ShutdownPhase::DatabaseRuntime);
    app_state.database().close_and_drain().await;
    phase_completed(ShutdownPhase::DatabaseRuntime);
}

fn phase_started(phase: ShutdownPhase) {
    crate::info_event!("persistence.shutdown_phase_started", phase = phase.as_str(),);
}

fn phase_completed(phase: ShutdownPhase) {
    crate::info_event!(
        "persistence.shutdown_phase_completed",
        phase = phase.as_str(),
    );
}
