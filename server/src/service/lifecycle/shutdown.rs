use std::time::Duration;

use tokio::time::Instant;

use super::{
    AppLifecycle, ShutdownCause, ShutdownPhase,
    registry::{WorkerDrainReport, WorkerRegistry},
};
use crate::service::{
    app_state::AppState,
    artifact::{ArtifactDrainReport, reconciler::ArtifactReconcilerDrainReport},
    infra::RequestCleanupDrainReport,
    request_evidence::finalizer::EvidenceFinalizerDrainReport,
};
use cyder_database::runtime::DatabaseDrainReport;
use cyder_domain::request_evidence::EvidenceDrainReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PersistenceShutdownPhase {
    RequestCleanup,
    RequestArtifactReconciler,
    RequestArtifactDrain,
    RequestEvidenceFinalization,
    RequestRecordDrain,
    OperationsOwners,
    PeriodicWorkers,
    QueryReads,
    DatabaseRuntime,
    PerformanceLog,
}

impl PersistenceShutdownPhase {
    #[cfg(test)]
    pub(super) const ORDERED: [Self; 10] = [
        Self::RequestCleanup,
        Self::RequestArtifactReconciler,
        Self::RequestArtifactDrain,
        Self::RequestEvidenceFinalization,
        Self::RequestRecordDrain,
        Self::OperationsOwners,
        Self::PeriodicWorkers,
        Self::QueryReads,
        Self::DatabaseRuntime,
        Self::PerformanceLog,
    ];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::RequestCleanup => "request_cleanup",
            Self::RequestArtifactReconciler => "request_artifact_reconciler",
            Self::RequestArtifactDrain => "request_artifact_drain",
            Self::RequestEvidenceFinalization => "request_evidence_finalization",
            Self::RequestRecordDrain => "request_record_drain",
            Self::OperationsOwners => "operations_owners",
            Self::PeriodicWorkers => "periodic_workers",
            Self::QueryReads => "query_reads",
            Self::DatabaseRuntime => "database_runtime",
            Self::PerformanceLog => "performance_log",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ShutdownReport {
    pub(crate) completed: bool,
    pub(crate) completed_count: usize,
    pub(crate) timed_out: usize,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
    pub(crate) gaps: u64,
    pub(crate) remaining_budget: Duration,
}

#[derive(Debug, Clone, Copy, Default)]
struct ComponentDrainReport {
    completed: bool,
    completed_count: usize,
    timed_out: bool,
    aborted: usize,
    unfinished: usize,
    gaps: u64,
}

impl ShutdownReport {
    fn record(&mut self, report: ComponentDrainReport) {
        self.completed_count = self.completed_count.saturating_add(report.completed_count);
        self.timed_out = self.timed_out.saturating_add(usize::from(report.timed_out));
        self.aborted = self.aborted.saturating_add(report.aborted);
        self.unfinished = self.unfinished.saturating_add(report.unfinished);
        self.gaps = self.gaps.saturating_add(report.gaps);
    }
}

pub(super) async fn run(
    app_state: &AppState,
    lifecycle: &AppLifecycle,
    registry: &WorkerRegistry,
) -> ShutdownReport {
    if lifecycle.lifecycle_snapshot().phase == ShutdownPhase::Running {
        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
    }

    // Producers stop at DRAINING. Their owner-held handles are joined later in
    // dependency order, after request terminal work has had its grace window.
    registry.request_stop();
    app_state.artifact_reconciler().request_stop();

    if lifecycle.lifecycle_snapshot().phase == ShutdownPhase::Draining {
        let _ = lifecycle.advance_shutdown_phase(ShutdownPhase::RequestGrace);
    }

    if lifecycle.lifecycle_snapshot().phase == ShutdownPhase::RequestGrace {
        let snapshot = lifecycle.lifecycle_snapshot();
        let deadline = earlier_deadline(snapshot.request_grace_deadline, snapshot.global_deadline);
        if wait_for_request_guards(lifecycle, ShutdownPhase::RequestGrace, deadline).await {
            advance_if_current(
                lifecycle,
                ShutdownPhase::RequestGrace,
                ShutdownPhase::PersistenceDrain,
            );
        } else {
            lifecycle.advance_for_elapsed_shutdown_deadline();
        }
    }

    let mut report = ShutdownReport::default();
    let cleanup_deadline = if lifecycle.lifecycle_snapshot().phase == ShutdownPhase::ForceCancel {
        let snapshot = lifecycle.lifecycle_snapshot();
        let deadline = earlier_deadline(snapshot.force_cancel_deadline, snapshot.global_deadline);
        let _ = wait_for_request_guards(lifecycle, ShutdownPhase::ForceCancel, deadline).await;
        deadline
    } else {
        component_deadline(lifecycle, app_state.database().operation_deadline())
    };

    phase_started(lifecycle, PersistenceShutdownPhase::RequestCleanup);
    let mut cleanup = ComponentDrainReport::from(
        app_state
            .infra()
            .drain_request_cleanup_tasks_until(cleanup_deadline)
            .await,
    );
    // Sensitive-content jobs are owned by AppState, including saves whose
    // browser waiter disappeared. Drain them before persistence and DB closure.
    if !app_state
        .sensitive_content()
        .close_and_drain_until(cleanup_deadline)
        .await
    {
        cleanup.completed = false;
        cleanup.timed_out = true;
        cleanup.unfinished = cleanup.unfinished.saturating_add(1);
    }
    phase_completed(lifecycle, PersistenceShutdownPhase::RequestCleanup, cleanup);
    report.record(cleanup);

    if lifecycle.lifecycle_snapshot().phase == ShutdownPhase::ForceCancel {
        advance_if_current(
            lifecycle,
            ShutdownPhase::ForceCancel,
            ShutdownPhase::PersistenceDrain,
        );
    }

    let artifact_deadline = component_deadline(lifecycle, app_state.artifact_shutdown_timeout());
    phase_started(
        lifecycle,
        PersistenceShutdownPhase::RequestArtifactReconciler,
    );
    let reconciler = ComponentDrainReport::from(
        app_state
            .artifact_reconciler()
            .shutdown_until(artifact_deadline)
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::RequestArtifactReconciler,
        reconciler,
    );
    report.record(reconciler);

    phase_started(lifecycle, PersistenceShutdownPhase::RequestArtifactDrain);
    let artifact = ComponentDrainReport::from(
        app_state
            .artifact_writer()
            .close_and_drain_until(artifact_deadline)
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::RequestArtifactDrain,
        artifact,
    );
    report.record(artifact);

    phase_started(
        lifecycle,
        PersistenceShutdownPhase::RequestEvidenceFinalization,
    );
    let finalizer = ComponentDrainReport::from(
        app_state
            .evidence_finalizer()
            .close_and_drain_until(component_deadline(
                lifecycle,
                app_state.evidence_writer().drain_overdue_after(),
            ))
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::RequestEvidenceFinalization,
        finalizer,
    );
    report.record(finalizer);

    phase_started(lifecycle, PersistenceShutdownPhase::RequestRecordDrain);
    let evidence = ComponentDrainReport::from(
        app_state
            .evidence_writer()
            .close_and_drain_until(component_deadline(
                lifecycle,
                app_state.evidence_writer().drain_overdue_after(),
            ))
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::RequestRecordDrain,
        evidence,
    );
    report.record(evidence);

    advance_if_current(
        lifecycle,
        ShutdownPhase::PersistenceDrain,
        ShutdownPhase::WorkerDependencyStop,
    );

    phase_started(lifecycle, PersistenceShutdownPhase::OperationsOwners);
    let deadline = lifecycle.clamp_shutdown_deadline(
        Instant::now()
            + Duration::from_millis(
                (cyder_domain::operations::ATTEMPT_DEADLINE_MS
                    + cyder_domain::operations::EVALUATION_BUDGET_MS) as u64,
            ),
    );
    let commands = lifecycle
        .operations_control
        .drain_commands_until(deadline)
        .await;
    let evaluation = app_state.operations_events().drain_until(deadline).await;
    let delivery = app_state
        .operations_delivery()
        .cancel_and_join_until(deadline)
        .await;
    let operations = ComponentDrainReport {
        completed: commands && evaluation && delivery,
        completed_count: usize::from(commands) + usize::from(evaluation) + usize::from(delivery),
        timed_out: !(commands && evaluation && delivery),
        unfinished: usize::from(!commands) + usize::from(!evaluation) + usize::from(!delivery),
        ..Default::default()
    };
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::OperationsOwners,
        operations,
    );
    report.record(operations);

    phase_started(lifecycle, PersistenceShutdownPhase::PeriodicWorkers);
    let workers = ComponentDrainReport::from(
        registry
            .stop_and_join_until(component_deadline(
                lifecycle,
                app_state.database().operation_deadline(),
            ))
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::PeriodicWorkers,
        workers,
    );
    report.record(workers);

    phase_started(lifecycle, PersistenceShutdownPhase::QueryReads);
    let reads_complete = app_state
        .metrics()
        .drain_query_reads_until(component_deadline(
            lifecycle,
            app_state.database().operation_deadline(),
        ))
        .await;
    let reads = ComponentDrainReport {
        completed: reads_complete,
        completed_count: usize::from(reads_complete),
        timed_out: !reads_complete,
        ..Default::default()
    };
    phase_completed(lifecycle, PersistenceShutdownPhase::QueryReads, reads);
    report.record(reads);

    phase_started(lifecycle, PersistenceShutdownPhase::DatabaseRuntime);
    let database = ComponentDrainReport::from(
        app_state
            .database()
            .close_and_drain_until(component_deadline(
                lifecycle,
                app_state.database().operation_deadline(),
            ))
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::DatabaseRuntime,
        database,
    );
    report.record(database);

    phase_started(lifecycle, PersistenceShutdownPhase::PerformanceLog);
    let performance = ComponentDrainReport::from(
        app_state
            .performance_log()
            .close_and_drain_until(component_deadline(
                lifecycle,
                app_state.database().operation_deadline(),
            ))
            .await,
    );
    phase_completed(
        lifecycle,
        PersistenceShutdownPhase::PerformanceLog,
        performance,
    );
    report.record(performance);

    advance_if_current(
        lifecycle,
        ShutdownPhase::WorkerDependencyStop,
        ShutdownPhase::Exit,
    );
    let snapshot = lifecycle.lifecycle_snapshot();
    report.unfinished = report
        .unfinished
        .saturating_add(snapshot.proxy_requests.active);
    report.remaining_budget = snapshot
        .remaining_budget(Instant::now())
        .unwrap_or_default();
    let global_expired = snapshot
        .global_deadline
        .is_some_and(|deadline| Instant::now() >= deadline);
    report.completed = !global_expired && report.timed_out == 0 && report.unfinished == 0;
    crate::info_event!(
        "shutdown.drain_completed",
        completed = report.completed,
        completed_count = report.completed_count,
        timed_out = report.timed_out,
        aborted = report.aborted,
        unfinished = report.unfinished,
        gaps = report.gaps,
        remaining_ms = report.remaining_budget.as_millis(),
    );
    report
}

async fn wait_for_request_guards(
    lifecycle: &AppLifecycle,
    expected_phase: ShutdownPhase,
    deadline: Instant,
) -> bool {
    let mut changes = lifecycle.subscribe_lifecycle();
    loop {
        let notified = lifecycle.request_idle.notified();
        let snapshot = *changes.borrow_and_update();
        if snapshot.proxy_requests.active == 0 {
            return true;
        }
        if snapshot.phase != expected_phase || Instant::now() >= deadline {
            return false;
        }
        tokio::select! {
            biased;
            () = notified => {}
            changed = changes.changed() => {
                if changed.is_err() {
                    return false;
                }
            }
            () = tokio::time::sleep_until(deadline) => return false,
        }
    }
}

fn component_deadline(lifecycle: &AppLifecycle, duration: Duration) -> Instant {
    lifecycle.clamp_shutdown_deadline(
        Instant::now()
            .checked_add(duration)
            .expect("validated component duration must fit a monotonic Instant"),
    )
}

fn earlier_deadline(first: Option<Instant>, second: Option<Instant>) -> Instant {
    first
        .into_iter()
        .chain(second)
        .min()
        .unwrap_or_else(Instant::now)
}

fn advance_if_current(lifecycle: &AppLifecycle, current: ShutdownPhase, requested: ShutdownPhase) {
    if lifecycle.lifecycle_snapshot().phase == current {
        let _ = lifecycle.advance_shutdown_phase(requested);
    }
}

fn phase_started(lifecycle: &AppLifecycle, phase: PersistenceShutdownPhase) {
    crate::info_event!(
        "persistence.shutdown_phase_started",
        phase = phase.as_str(),
        remaining_ms = lifecycle
            .remaining_shutdown_budget()
            .unwrap_or_default()
            .as_millis(),
    );
}

fn phase_completed(
    lifecycle: &AppLifecycle,
    phase: PersistenceShutdownPhase,
    report: ComponentDrainReport,
) {
    let remaining_ms = lifecycle
        .remaining_shutdown_budget()
        .unwrap_or_default()
        .as_millis();
    if report.timed_out || report.unfinished > 0 {
        crate::warn_event!(
            "persistence.shutdown_phase_incomplete",
            phase = phase.as_str(),
            completed = report.completed,
            completed_count = report.completed_count,
            timed_out = report.timed_out,
            aborted = report.aborted,
            unfinished = report.unfinished,
            gaps = report.gaps,
            remaining_ms = remaining_ms,
        );
    } else {
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = phase.as_str(),
            completed = report.completed,
            completed_count = report.completed_count,
            timed_out = report.timed_out,
            aborted = report.aborted,
            unfinished = report.unfinished,
            gaps = report.gaps,
            remaining_ms = remaining_ms,
        );
    }
}

macro_rules! impl_component_report {
    ($type:ty) => {
        impl From<$type> for ComponentDrainReport {
            fn from(report: $type) -> Self {
                Self {
                    completed: report.completed,
                    completed_count: report.completed_count,
                    timed_out: report.timed_out,
                    aborted: report.aborted,
                    unfinished: report.unfinished,
                    gaps: 0,
                }
            }
        }
    };
}

impl_component_report!(RequestCleanupDrainReport);
impl_component_report!(ArtifactReconcilerDrainReport);
impl_component_report!(WorkerDrainReport);
impl_component_report!(DatabaseDrainReport);

impl From<crate::service::performance_log::PerformanceDrainReport> for ComponentDrainReport {
    fn from(report: crate::service::performance_log::PerformanceDrainReport) -> Self {
        Self {
            completed: report.completed,
            completed_count: report.completed_count,
            timed_out: report.timed_out,
            aborted: report.aborted,
            unfinished: report.unfinished,
            gaps: report.gaps,
        }
    }
}

impl From<ArtifactDrainReport> for ComponentDrainReport {
    fn from(report: ArtifactDrainReport) -> Self {
        Self {
            completed: report.completed,
            completed_count: report.completed_count,
            timed_out: report.timed_out,
            aborted: report.aborted,
            unfinished: report.unfinished,
            gaps: report.gaps,
        }
    }
}

impl From<EvidenceFinalizerDrainReport> for ComponentDrainReport {
    fn from(report: EvidenceFinalizerDrainReport) -> Self {
        Self {
            completed: report.completed,
            completed_count: report.completed_count,
            timed_out: report.timed_out,
            aborted: report.aborted,
            unfinished: report.unfinished,
            gaps: report.gaps,
        }
    }
}

impl From<EvidenceDrainReport> for ComponentDrainReport {
    fn from(report: EvidenceDrainReport) -> Self {
        Self {
            completed: report.completed,
            completed_count: report.completed_count,
            timed_out: report.timed_out,
            aborted: report.aborted,
            unfinished: report.unfinished,
            gaps: report.gaps,
        }
    }
}
