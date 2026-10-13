mod deadline;
mod registry;
mod request_registry;
mod shutdown;
mod state;
mod supervision;
mod workers;

use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::config::ShutdownConfig;
use registry::WorkerRegistry;
pub(crate) use request_registry::{
    DispatchPermissionError, ProxyRequestGuard, ProxyRequestRegistrationError, RequestCancellation,
    RequestCancellationCause, RequestDispatchPermission,
};
pub(crate) use state::{InvalidShutdownPhaseTransition, LifecycleSnapshot, ShutdownPhase};
use state::{LifecycleState, LifecycleTransition};
#[cfg(test)]
pub(crate) use supervision::TASK_CATALOG;
pub(crate) use supervision::{
    CriticalTaskFault, StartupBarrierError, TASK_COUNT, TaskFailureCategory, TaskId, TaskPolicy,
    TaskReporter, TaskState, TaskSupervisionSnapshot, TaskSupervisor, TaskSupervisorError,
    TaskTerminalGuard, TaskTickOutcome,
};

use super::app_state::AppState;

#[derive(Debug, Clone, Copy)]
pub(crate) struct WorkerPolicy {
    pub(crate) fx_rate: bool,
    pub(crate) credit_replenishment: bool,
    pub(crate) credit_runtime: bool,
    pub(crate) operations: bool,
}

#[cfg(test)]
impl Default for WorkerPolicy {
    fn default() -> Self {
        Self {
            fx_rate: false,
            credit_replenishment: false,
            credit_runtime: false,
            operations: false,
        }
    }
}

pub(crate) struct AppLifecycle {
    registry: WorkerRegistry,
    operations_control: Arc<crate::service::operations::control::OperationsControl>,
    policy: WorkerPolicy,
    supervisor: Arc<TaskSupervisor>,
    task_reporters: Mutex<[Option<TaskReporter>; TASK_COUNT]>,
    state: Mutex<LifecycleState>,
    state_sender: tokio::sync::watch::Sender<LifecycleSnapshot>,
    request_idle: tokio::sync::Notify,
    shutdown_report: tokio::sync::OnceCell<shutdown::ShutdownReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShutdownCause {
    ExternalSignal,
    CriticalTask(CriticalTaskFault),
}

impl ShutdownCause {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ExternalSignal => "external_signal",
            Self::CriticalTask(_) => "critical_task",
        }
    }

    pub(crate) const fn process_exit_code(self) -> u8 {
        match self {
            Self::ExternalSignal => 0,
            Self::CriticalTask(_) => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LifecycleStartupError {
    RegistrationInvariant,
    CriticalTask(CriticalTaskFault),
}

impl AppLifecycle {
    pub(crate) fn new(policy: WorkerPolicy, shutdown_config: ShutdownConfig) -> Self {
        let state = LifecycleState::new(shutdown_config);
        let (state_sender, _) = tokio::sync::watch::channel(state.snapshot());
        Self {
            registry: WorkerRegistry::new(),
            operations_control: Arc::new(Default::default()),
            policy,
            supervisor: TaskSupervisor::new(),
            task_reporters: Mutex::new(std::array::from_fn(|_| None)),
            state: Mutex::new(state),
            state_sender,
            request_idle: tokio::sync::Notify::new(),
            shutdown_report: tokio::sync::OnceCell::new(),
        }
    }

    pub(crate) fn operations_control(
        &self,
    ) -> Arc<crate::service::operations::control::OperationsControl> {
        Arc::clone(&self.operations_control)
    }
    pub(crate) fn register_task(
        &self,
        task_id: TaskId,
        enabled: bool,
    ) -> Result<TaskReporter, TaskSupervisorError> {
        let reporter = self
            .supervisor
            .register(task_id, task_id.policy(), enabled)?;
        self.task_reporters
            .lock()
            .expect("task reporter registry mutex should not be poisoned")[task_id.index()] =
            Some(reporter.clone());
        Ok(reporter)
    }

    fn task_reporter(&self, task_id: TaskId) -> Option<TaskReporter> {
        self.task_reporters
            .lock()
            .expect("task reporter registry mutex should not be poisoned")[task_id.index()]
        .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn disable_unstarted_workers_for_test(&self) {
        self.supervisor.disable_unstarted_workers_for_test();
    }
    pub(crate) fn task_supervision_snapshot(&self) -> TaskSupervisionSnapshot {
        self.supervisor.snapshot()
    }

    pub(crate) fn subscribe_critical_fault(
        &self,
    ) -> tokio::sync::watch::Receiver<Option<CriticalTaskFault>> {
        self.supervisor.subscribe_critical_fault()
    }

    pub(crate) async fn start(
        self: &Arc<Self>,
        app_state: &Arc<AppState>,
    ) -> Result<(), LifecycleStartupError> {
        workers::start(self, app_state);
        self.supervisor
            .seal()
            .map_err(|_| LifecycleStartupError::RegistrationInvariant)?;
        self.supervisor
            .wait_for_startup()
            .await
            .map_err(|error| match error {
                StartupBarrierError::CriticalTask(fault) => {
                    LifecycleStartupError::CriticalTask(fault)
                }
                StartupBarrierError::RegistrationNotSealed => {
                    LifecycleStartupError::RegistrationInvariant
                }
            })
    }

    pub(crate) fn begin_shutdown(&self, cause: ShutdownCause) -> ShutdownCause {
        self.begin_shutdown_at(cause, tokio::time::Instant::now())
    }

    fn begin_shutdown_at(&self, cause: ShutdownCause, now: tokio::time::Instant) -> ShutdownCause {
        let transition = {
            let mut state = self
                .state
                .lock()
                .expect("lifecycle state mutex should not be poisoned");
            let transition = state.accept_cause(cause, now);
            if transition.started {
                self.operations_control.request_stop();
            }
            transition
        };
        if transition.started {
            self.supervisor.request_stop();
            self.registry.request_stop();
        }
        self.publish_transition(transition, now);
        transition
            .snapshot
            .cause
            .expect("an accepted shutdown event must freeze a cause")
    }

    pub(crate) fn lifecycle_snapshot(&self) -> LifecycleSnapshot {
        self.state
            .lock()
            .expect("lifecycle state mutex should not be poisoned")
            .snapshot()
    }

    pub(crate) fn subscribe_lifecycle(&self) -> tokio::sync::watch::Receiver<LifecycleSnapshot> {
        self.state_sender.subscribe()
    }

    pub(crate) fn register_proxy_request(
        self: &Arc<Self>,
    ) -> Result<ProxyRequestGuard, ProxyRequestRegistrationError> {
        let (registration_id, cancellation, snapshot) = {
            let mut state = self
                .state
                .lock()
                .expect("lifecycle state mutex should not be poisoned");
            let (registration_id, cancellation) = state.register_proxy_request()?;
            (registration_id, cancellation, state.snapshot())
        };
        self.state_sender.send_replace(snapshot);
        Ok(ProxyRequestGuard::new(
            Arc::downgrade(self),
            registration_id,
            cancellation,
        ))
    }

    fn complete_proxy_request(&self, registration_id: u64) {
        let (became_idle, snapshot) = {
            let mut state = self
                .state
                .lock()
                .expect("lifecycle state mutex should not be poisoned");
            let became_idle = state.complete_proxy_request(registration_id);
            (became_idle, state.snapshot())
        };
        self.state_sender.send_replace(snapshot);
        if became_idle {
            self.request_idle.notify_waiters();
        }
    }

    fn acquire_dispatch_permission(
        &self,
        registration_id: u64,
    ) -> Result<RequestDispatchPermission, DispatchPermissionError> {
        let (permission, snapshot) = {
            let mut state = self
                .state
                .lock()
                .expect("lifecycle state mutex should not be poisoned");
            let permission = state.acquire_dispatch_permission(registration_id)?;
            (permission, state.snapshot())
        };
        self.state_sender.send_replace(snapshot);
        Ok(permission)
    }

    #[cfg(test)]
    pub(crate) async fn wait_for_proxy_requests_idle(&self) {
        loop {
            let notified = self.request_idle.notified();
            if self.lifecycle_snapshot().proxy_requests.active == 0 {
                return;
            }
            notified.await;
        }
    }

    pub(crate) fn advance_shutdown_phase(
        &self,
        phase: ShutdownPhase,
    ) -> Result<LifecycleSnapshot, InvalidShutdownPhaseTransition> {
        self.advance_shutdown_phase_at(phase, tokio::time::Instant::now())
    }

    fn advance_shutdown_phase_at(
        &self,
        phase: ShutdownPhase,
        now: tokio::time::Instant,
    ) -> Result<LifecycleSnapshot, InvalidShutdownPhaseTransition> {
        let transition = self
            .state
            .lock()
            .expect("lifecycle state mutex should not be poisoned")
            .advance(phase, now)?;
        self.publish_transition(transition, now);
        Ok(transition.snapshot)
    }

    pub(crate) fn advance_for_elapsed_shutdown_deadline(&self) -> LifecycleSnapshot {
        self.advance_for_elapsed_shutdown_deadline_at(tokio::time::Instant::now())
    }

    fn advance_for_elapsed_shutdown_deadline_at(
        &self,
        now: tokio::time::Instant,
    ) -> LifecycleSnapshot {
        let transition = self
            .state
            .lock()
            .expect("lifecycle state mutex should not be poisoned")
            .advance_for_elapsed_deadline(now);
        self.publish_transition(transition, now);
        transition.snapshot
    }

    pub(crate) fn remaining_shutdown_budget(&self) -> Option<Duration> {
        self.state
            .lock()
            .expect("lifecycle state mutex should not be poisoned")
            .remaining_budget(tokio::time::Instant::now())
    }

    pub(crate) fn clamp_shutdown_deadline(
        &self,
        component_deadline: tokio::time::Instant,
    ) -> tokio::time::Instant {
        self.state
            .lock()
            .expect("lifecycle state mutex should not be poisoned")
            .clamp_deadline(component_deadline)
    }

    fn publish_transition(&self, transition: LifecycleTransition, now: tokio::time::Instant) {
        self.state_sender.send_replace(transition.snapshot);

        let cause = transition
            .snapshot
            .cause
            .map(ShutdownCause::as_str)
            .unwrap_or("none");
        let exit_code = transition
            .snapshot
            .process_exit_code
            .map(|code| code.to_string())
            .unwrap_or_else(|| "none".to_string());
        let elapsed_ms = transition
            .snapshot
            .shutdown_started_at
            .map(|started| now.saturating_duration_since(started).as_millis())
            .unwrap_or(0);
        let remaining_ms = transition
            .snapshot
            .remaining_budget(now)
            .map(|remaining| remaining.as_millis())
            .unwrap_or(0);

        if transition.started {
            crate::info_event!(
                "shutdown.started",
                cause = cause,
                exit_code = &exit_code,
                phase = transition.snapshot.phase.as_str(),
                remaining_ms = remaining_ms,
            );
        }
        if transition.phase_changed() {
            crate::info_event!(
                "shutdown.phase_completed",
                phase = transition.previous_phase.as_str(),
                elapsed_ms = elapsed_ms,
                remaining_ms = remaining_ms,
            );
            crate::info_event!(
                "shutdown.phase_started",
                phase = transition.snapshot.phase.as_str(),
                elapsed_ms = elapsed_ms,
                remaining_ms = remaining_ms,
            );
        }
        if let Some(reason) = transition.escalation {
            crate::warn_event!(
                "shutdown.escalated",
                cause = cause,
                exit_code = &exit_code,
                phase = transition.snapshot.phase.as_str(),
                reason = reason.as_str(),
                external_signal_count = transition.snapshot.external_signal_count,
                elapsed_ms = elapsed_ms,
                remaining_ms = remaining_ms,
            );
        }
        if transition.deadline_exhausted {
            crate::error_event!(
                "shutdown.deadline_exhausted",
                cause = cause,
                exit_code = &exit_code,
                phase = transition.snapshot.phase.as_str(),
                elapsed_ms = elapsed_ms,
                remaining_ms = remaining_ms,
            );
        }
    }

    pub(crate) fn begin_startup_failure(&self, error: LifecycleStartupError) {
        match error {
            LifecycleStartupError::CriticalTask(fault) => {
                self.begin_shutdown(ShutdownCause::CriticalTask(fault));
            }
            LifecycleStartupError::RegistrationInvariant => {
                self.supervisor.request_stop();
            }
        }
    }

    pub(crate) async fn select_shutdown_cause<F>(&self, external_signal: F) -> ShutdownCause
    where
        F: Future<Output = ()>,
    {
        let mut critical_fault = self.subscribe_critical_fault();
        tokio::pin!(external_signal);
        tokio::select! {
            () = &mut external_signal => self.begin_shutdown(ShutdownCause::ExternalSignal),
            fault = wait_for_critical_fault(&mut critical_fault) => {
                self.begin_shutdown(ShutdownCause::CriticalTask(fault))
            }
        }
    }

    pub(crate) async fn shutdown(&self, app_state: &AppState) -> shutdown::ShutdownReport {
        self.shutdown_report
            .get_or_init(|| shutdown::run(app_state, self, &self.registry))
            .await
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn worker_count(&self) -> usize {
        self.registry.handle_count()
    }

    #[cfg(test)]
    pub(crate) async fn tick_manager_session_cleanup(&self, app_state: &AppState) -> Option<usize> {
        workers::tick_manager_session_cleanup(app_state).await
    }
}

async fn wait_for_critical_fault(
    receiver: &mut tokio::sync::watch::Receiver<Option<CriticalTaskFault>>,
) -> CriticalTaskFault {
    loop {
        if let Some(fault) = *receiver.borrow_and_update() {
            return fault;
        }
        receiver
            .changed()
            .await
            .expect("Task Supervisor critical fault sender must outlive AppLifecycle");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;

    use tokio::sync::Semaphore;

    use super::{
        AppLifecycle, CriticalTaskFault, ShutdownCause, ShutdownPhase, StartupBarrierError,
        TaskFailureCategory, TaskId, TaskSupervisor, WorkerPolicy, WorkerRegistry,
        shutdown::PersistenceShutdownPhase,
    };

    fn register_catalog(
        supervisor: &Arc<TaskSupervisor>,
        enabled: impl Fn(TaskId) -> bool,
    ) -> Vec<super::TaskReporter> {
        TaskId::ALL
            .into_iter()
            .map(|task_id| {
                supervisor
                    .register(task_id, task_id.policy(), enabled(task_id))
                    .expect("fixed task should register")
            })
            .collect()
    }

    async fn invoke_listener_after_barrier(
        supervisor: Arc<TaskSupervisor>,
        listener_calls: Arc<AtomicUsize>,
    ) -> Result<(), StartupBarrierError> {
        supervisor.wait_for_startup().await?;
        listener_calls.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    #[test]
    fn shutdown_phase_order_is_stable() {
        assert_eq!(
            PersistenceShutdownPhase::ORDERED.map(PersistenceShutdownPhase::as_str),
            [
                "request_cleanup",
                "request_artifact_reconciler",
                "request_artifact_drain",
                "request_evidence_finalization",
                "request_record_drain",
                "operations_owners",
                "periodic_workers",
                "query_reads",
                "database_runtime",
                "performance_log",
            ]
        );
    }

    #[tokio::test]
    async fn registry_starts_once_cancels_and_drains_without_restart() {
        let registry = Arc::new(WorkerRegistry::new());
        assert!(registry.start_once());
        assert!(!registry.start_once());
        let cancellation = registry.cancellation();
        let stopped = Arc::new(Semaphore::new(0));
        let ticks = Arc::new(AtomicUsize::new(0));
        registry.push(tokio::spawn({
            let stopped = Arc::clone(&stopped);
            let ticks = Arc::clone(&ticks);
            async move {
                ticks.fetch_add(1, Ordering::AcqRel);
                cancellation.cancelled().await;
                stopped.add_permits(1);
            }
        }));

        let report = registry.stop_and_join(Duration::from_secs(1)).await;

        assert_eq!(ticks.load(Ordering::Acquire), 1);
        assert_eq!(report.completed_count, 1);
        assert!(report.completed);
        assert!(!report.timed_out);
        assert_eq!(registry.handle_count(), 0);
        assert!(
            !registry.start_once(),
            "a drained registry must not restart"
        );
        stopped
            .acquire()
            .await
            .expect("worker stop signal should remain open")
            .forget();
    }

    #[tokio::test(start_paused = true)]
    async fn registry_expired_deadline_aborts_but_retains_ownership_until_reaped() {
        let registry = WorkerRegistry::new();
        registry.push(tokio::spawn(std::future::pending()));

        let report = registry
            .stop_and_join_until(tokio::time::Instant::now())
            .await;
        assert!(!report.completed);
        assert!(report.timed_out);
        assert_eq!(report.completed_count, 0);
        assert_eq!(report.aborted, 1);
        assert_eq!(report.unfinished, 1);
        assert_eq!(registry.handle_count(), 1);

        tokio::task::yield_now().await;
        let repeated = registry
            .stop_and_join_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await;
        assert!(repeated.completed);
        assert_eq!(repeated.completed_count, 1);
        assert_eq!(registry.handle_count(), 0);
    }

    #[tokio::test]
    async fn registry_owned_task_stays_stopping_until_cancelled_worker_actually_joins() {
        let registry = Arc::new(WorkerRegistry::new());
        let supervisor = TaskSupervisor::new();
        let reporter = supervisor
            .register(
                TaskId::CreditRuntimeReconciliation,
                TaskId::CreditRuntimeReconciliation.policy(),
                true,
            )
            .expect("fixed task should register");
        let entered = Arc::new(Semaphore::new(0));
        let cancelled = Arc::new(Semaphore::new(0));
        let release = Arc::new(Semaphore::new(0));
        let cancellation = registry.cancellation();
        registry.push_supervised(reporter.spawn({
            let entered = Arc::clone(&entered);
            let cancelled = Arc::clone(&cancelled);
            let release = Arc::clone(&release);
            async move {
                entered.add_permits(1);
                cancellation.cancelled().await;
                cancelled.add_permits(1);
                release
                    .acquire()
                    .await
                    .expect("release semaphore should remain open")
                    .forget();
            }
        }));
        entered
            .acquire()
            .await
            .expect("worker should enter its run body")
            .forget();

        assert!(supervisor.request_stop());
        assert_eq!(
            supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()].state,
            super::TaskState::Stopping,
            "STOPPING must be visible before Registry cancellation"
        );

        let drain = tokio::spawn({
            let registry = Arc::clone(&registry);
            async move { registry.stop_and_join(Duration::from_secs(1)).await }
        });
        cancelled
            .acquire()
            .await
            .expect("worker should observe Registry cancellation")
            .forget();
        assert_eq!(
            supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()].state,
            super::TaskState::Stopping,
            "cancellation alone must not be reported as STOPPED"
        );

        release.add_permits(1);
        drain.await.expect("Registry drain should join");
        let task = supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()];
        assert_eq!(task.state, super::TaskState::Stopped);
        for category in TaskFailureCategory::ALL {
            assert_eq!(task.failure_counts.get(category), 0);
        }
    }

    #[tokio::test]
    async fn startup_barrier_gates_listener_and_splits_critical_from_degradable_early_exit() {
        let supervisor = TaskSupervisor::new();
        let reporters = register_catalog(&supervisor, |task_id| {
            matches!(
                task_id,
                TaskId::RequestEvidencePersistence | TaskId::CreditRuntimeReconciliation
            )
        });
        supervisor.seal().unwrap();
        let listener_calls = Arc::new(AtomicUsize::new(0));
        let gated = tokio::spawn(invoke_listener_after_barrier(
            Arc::clone(&supervisor),
            Arc::clone(&listener_calls),
        ));
        reporters[TaskId::RequestEvidencePersistence.index()].entered_run_body();
        tokio::task::yield_now().await;
        assert_eq!(listener_calls.load(Ordering::Acquire), 0);
        reporters[TaskId::CreditRuntimeReconciliation.index()].entered_run_body();
        gated.await.unwrap().unwrap();
        assert_eq!(listener_calls.load(Ordering::Acquire), 1);

        let degradable = TaskSupervisor::new();
        let reporters = register_catalog(&degradable, |task_id| {
            task_id == TaskId::CreditRuntimeReconciliation
        });
        degradable.seal().unwrap();
        let handle = reporters[TaskId::CreditRuntimeReconciliation.index()].spawn(async {});
        handle.join().await;
        let listener_calls = Arc::new(AtomicUsize::new(0));
        invoke_listener_after_barrier(Arc::clone(&degradable), Arc::clone(&listener_calls))
            .await
            .expect("degradable early return must allow listener startup");
        assert_eq!(listener_calls.load(Ordering::Acquire), 1);
        assert_eq!(
            degradable.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()].state,
            super::TaskState::Degraded
        );
        assert!(degradable.subscribe_critical_fault().borrow().is_none());

        let critical = TaskSupervisor::new();
        let reporters = register_catalog(&critical, |task_id| {
            task_id == TaskId::RequestEvidencePersistence
        });
        critical.seal().unwrap();
        let handle = reporters[TaskId::RequestEvidencePersistence.index()].spawn(async {});
        handle.join().await;
        let listener_calls = Arc::new(AtomicUsize::new(0));
        assert!(matches!(
            invoke_listener_after_barrier(Arc::clone(&critical), Arc::clone(&listener_calls)).await,
            Err(StartupBarrierError::CriticalTask(_))
        ));
        assert_eq!(listener_calls.load(Ordering::Acquire), 0);
    }

    #[tokio::test]
    async fn shutdown_cause_is_first_wins_and_marks_stop_before_selection_returns() {
        let external = AppLifecycle::new(
            WorkerPolicy::default(),
            crate::config::ShutdownConfig::default(),
        );
        let reporter = external
            .register_task(TaskId::CreditRuntimeReconciliation, true)
            .unwrap();
        let selected = external.begin_shutdown(ShutdownCause::ExternalSignal);
        assert_eq!(selected, ShutdownCause::ExternalSignal);
        assert!(reporter.stop_requested());
        assert_eq!(
            external.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
                task_id: TaskId::RequestEvidencePersistence,
                category: TaskFailureCategory::Panic,
            })),
            ShutdownCause::ExternalSignal
        );

        let critical = AppLifecycle::new(
            WorkerPolicy::default(),
            crate::config::ShutdownConfig::default(),
        );
        let reporter = critical
            .register_task(TaskId::RequestEvidencePersistence, true)
            .unwrap();
        reporter.entered_run_body();
        let fault = CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::UnexpectedReturn,
        };
        reporter.terminal_guard().report_terminal(fault.category);
        let selected = critical.select_shutdown_cause(std::future::pending()).await;
        assert_eq!(selected, ShutdownCause::CriticalTask(fault));
        assert_eq!(
            critical.begin_shutdown(ShutdownCause::ExternalSignal),
            ShutdownCause::CriticalTask(fault)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn paused_time_phase_watch_deadlines_and_escalation_are_deterministic() {
        let lifecycle = AppLifecycle::new(
            WorkerPolicy::default(),
            crate::config::ShutdownConfig {
                request_grace_seconds: 5,
                force_cancel_grace_seconds: 3,
                total_timeout_seconds: 30,
            },
        );
        let mut changes = lifecycle.subscribe_lifecycle();
        let origin = tokio::time::Instant::now();

        assert_eq!(changes.borrow().phase, ShutdownPhase::Running);
        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        changes.changed().await.unwrap();
        assert_eq!(changes.borrow().phase, ShutdownPhase::Draining);
        assert_eq!(changes.borrow().process_exit_code, Some(0));
        assert_eq!(
            changes.borrow().global_deadline,
            Some(origin + Duration::from_secs(30))
        );

        lifecycle
            .advance_shutdown_phase(ShutdownPhase::RequestGrace)
            .unwrap();
        changes.changed().await.unwrap();
        assert_eq!(
            changes.borrow().request_grace_deadline,
            Some(origin + Duration::from_secs(5))
        );

        tokio::time::advance(Duration::from_secs(5)).await;
        let forced = lifecycle.advance_for_elapsed_shutdown_deadline();
        assert_eq!(forced.phase, ShutdownPhase::ForceCancel);
        assert_eq!(
            forced.force_cancel_deadline,
            Some(origin + Duration::from_secs(8))
        );
        assert_eq!(
            lifecycle.remaining_shutdown_budget(),
            Some(Duration::from_secs(25))
        );

        let component = origin + Duration::from_secs(40);
        assert_eq!(
            lifecycle.clamp_shutdown_deadline(component),
            origin + Duration::from_secs(30)
        );

        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        let repeated = lifecycle.lifecycle_snapshot();
        assert_eq!(repeated.external_signal_count, 3);
        assert!(repeated.repeat_signal_escalation_recorded);
        assert_eq!(repeated.cause, Some(ShutdownCause::ExternalSignal));
        assert_eq!(repeated.process_exit_code, Some(0));

        tokio::time::advance(Duration::from_secs(25)).await;
        let exhausted = lifecycle.advance_for_elapsed_shutdown_deadline();
        assert_eq!(exhausted.phase, ShutdownPhase::Exit);
        assert_eq!(
            exhausted.remaining_budget(tokio::time::Instant::now()),
            Some(Duration::ZERO)
        );
    }
}

#[cfg(test)]
mod operations_tests;
