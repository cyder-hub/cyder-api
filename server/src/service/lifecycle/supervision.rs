use std::{
    future::Future,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use tokio::sync::{Notify, watch};

pub(crate) const TASK_COUNT: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskPolicy {
    Critical,
    Degradable,
}

impl TaskPolicy {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::Degradable => "DEGRADABLE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskState {
    Disabled,
    Starting,
    Running,
    Degraded,
    Failed,
    Stopping,
    Stopped,
}

impl TaskState {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "DISABLED",
            Self::Starting => "STARTING",
            Self::Running => "RUNNING",
            Self::Degraded => "DEGRADED",
            Self::Failed => "FAILED",
            Self::Stopping => "STOPPING",
            Self::Stopped => "STOPPED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskFailureCategory {
    TickFailed,
    UnexpectedReturn,
    Panic,
    JoinFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskTickOutcome {
    Succeeded,
    Failed,
    Neutral,
}

impl TaskFailureCategory {
    pub(crate) const ALL: [Self; 4] = [
        Self::TickFailed,
        Self::UnexpectedReturn,
        Self::Panic,
        Self::JoinFailed,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::TickFailed => "TICK_FAILED",
            Self::UnexpectedReturn => "UNEXPECTED_RETURN",
            Self::Panic => "PANIC",
            Self::JoinFailed => "JOIN_FAILED",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::TickFailed => 0,
            Self::UnexpectedReturn => 1,
            Self::Panic => 2,
            Self::JoinFailed => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TaskCatalogEntry {
    pub(crate) task_id: TaskId,
    pub(crate) policy: TaskPolicy,
}

macro_rules! define_task_catalog {
    ($( $variant:ident => ($task_id:literal, $policy:ident) ),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub(crate) enum TaskId {
            $( $variant, )+
        }

        impl TaskId {
            pub(crate) const ALL: [Self; TASK_COUNT] = [$( Self::$variant, )+];

            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $task_id, )+
                }
            }

            pub(crate) fn index(self) -> usize {
                Self::ALL
                    .iter()
                    .position(|candidate| *candidate == self)
                    .expect("fixed supervised task must exist in TaskId::ALL")
            }

            pub(crate) const fn policy(self) -> TaskPolicy {
                match self {
                    $( Self::$variant => TaskPolicy::$policy, )+
                }
            }
        }

        pub(crate) const TASK_CATALOG: [TaskCatalogEntry; TASK_COUNT] = [
            $(
                TaskCatalogEntry {
                    task_id: TaskId::$variant,
                    policy: TaskPolicy::$policy,
                },
            )+
        ];
    };
}

define_task_catalog! {
    RequestEvidencePersistence => ("request_evidence_persistence", Critical),
    RequestEvidencePostCommit => ("request_evidence_post_commit", Degradable),
    RequestArtifactWriter => ("request_artifact_writer", Degradable),
    RequestArtifactReconciler => ("request_artifact_reconciler", Degradable),
    CatalogMemoryCacheCleanup => ("catalog_memory_cache_cleanup", Degradable),
    FxRateRefresh => ("fx_rate_refresh", Degradable),
    CreditReplenishment => ("credit_replenishment", Degradable),
    CreditRuntimeReconciliation => ("credit_runtime_reconciliation", Degradable),
    ManagerSessionCleanup => ("manager_session_cleanup", Degradable),
    OpsEventEvaluation => ("ops_event_evaluation", Degradable),
    OpsNotificationDelivery => ("ops_notification_delivery", Degradable),
    PerformanceLogWriter => ("performance_log_writer", Degradable),
}

pub(crate) trait TaskClock: Send + Sync {
    fn now_epoch_millis(&self) -> i64;
}

#[derive(Debug, Default)]
pub(crate) struct SystemTaskClock;

impl TaskClock for SystemTaskClock {
    fn now_epoch_millis(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
            })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TaskFailureCounts {
    values: [u64; TaskFailureCategory::ALL.len()],
}

impl TaskFailureCounts {
    pub(crate) const fn get(self, category: TaskFailureCategory) -> u64 {
        self.values[category.index()]
    }

    fn increment(&mut self, category: TaskFailureCategory) {
        let value = &mut self.values[category.index()];
        *value = value.saturating_add(1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TaskSnapshot {
    pub(crate) task_id: TaskId,
    pub(crate) policy: TaskPolicy,
    pub(crate) state: TaskState,
    pub(crate) started_at: Option<i64>,
    pub(crate) last_success_at: Option<i64>,
    pub(crate) last_failure_at: Option<i64>,
    pub(crate) failure_category: Option<TaskFailureCategory>,
    pub(crate) failure_counts: TaskFailureCounts,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TaskSummary {
    pub(crate) total: usize,
    pub(crate) disabled: usize,
    pub(crate) running: usize,
    pub(crate) degraded: usize,
    pub(crate) failed: usize,
    pub(crate) stopping: usize,
    pub(crate) stopped: usize,
}

impl TaskSummary {
    fn from_tasks(tasks: &[TaskSnapshot; TASK_COUNT]) -> Option<Self> {
        let mut summary = Self {
            total: tasks.len(),
            ..Self::default()
        };
        for task in tasks {
            match task.state {
                TaskState::Disabled => summary.disabled += 1,
                TaskState::Starting => return None,
                TaskState::Running => summary.running += 1,
                TaskState::Degraded => summary.degraded += 1,
                TaskState::Failed => summary.failed += 1,
                TaskState::Stopping => summary.stopping += 1,
                TaskState::Stopped => summary.stopped += 1,
            }
        }
        Some(summary)
    }

    #[cfg(test)]
    pub(crate) const fn classified(self) -> usize {
        self.disabled + self.running + self.degraded + self.failed + self.stopping + self.stopped
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskSupervisionSnapshot {
    pub(crate) evaluated_at: i64,
    pub(crate) summary: Option<TaskSummary>,
    pub(crate) tasks: [TaskSnapshot; TASK_COUNT],
}

impl TaskSupervisionSnapshot {
    pub(crate) fn task_mut(&mut self, task_id: TaskId) -> &mut TaskSnapshot {
        &mut self.tasks[task_id.index()]
    }

    pub(crate) fn recompute_summary(&mut self) {
        self.summary = TaskSummary::from_tasks(&self.tasks);
    }

    #[cfg(test)]
    pub(crate) fn maximum_metric_series_fixture() -> Self {
        let mut runtime = TaskRuntimeCatalog::new(|_| true);
        for task_id in TaskId::ALL {
            let task = runtime.task_mut(task_id);
            task.set_state(TaskState::Running);
            task.record_started(1_000);
            task.record_success(2_000);
            task.last_failure_at = Some(3_000);
            task.failure_category = Some(TaskFailureCategory::JoinFailed);
            task.failure_counts.values = [1; TaskFailureCategory::ALL.len()];
        }
        runtime.snapshot(4_000)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TaskRuntimeState {
    definition: TaskCatalogEntry,
    state: TaskState,
    started_at: Option<i64>,
    last_success_at: Option<i64>,
    last_failure_at: Option<i64>,
    failure_category: Option<TaskFailureCategory>,
    failure_counts: TaskFailureCounts,
    terminal: bool,
    stop_requested: bool,
}

impl TaskRuntimeState {
    const fn new(definition: TaskCatalogEntry, enabled: bool) -> Self {
        Self {
            definition,
            state: if enabled {
                TaskState::Starting
            } else {
                TaskState::Disabled
            },
            started_at: None,
            last_success_at: None,
            last_failure_at: None,
            failure_category: None,
            failure_counts: TaskFailureCounts { values: [0; 4] },
            terminal: false,
            stop_requested: false,
        }
    }

    fn reset(&mut self, enabled: bool) {
        *self = Self::new(self.definition, enabled);
    }

    pub(super) fn set_state(&mut self, state: TaskState) {
        self.state = state;
    }

    pub(super) fn record_started(&mut self, now_epoch_millis: i64) {
        Self::advance_time(&mut self.started_at, now_epoch_millis);
    }

    pub(super) fn record_success(&mut self, now_epoch_millis: i64) {
        Self::advance_time(&mut self.last_success_at, now_epoch_millis);
    }

    pub(super) fn record_failure(&mut self, category: TaskFailureCategory, now_epoch_millis: i64) {
        Self::advance_time(&mut self.last_failure_at, now_epoch_millis);
        self.failure_category = Some(category);
        self.failure_counts.increment(category);
    }

    const fn is_terminal(&self) -> bool {
        self.terminal
    }

    const fn stop_requested(&self) -> bool {
        self.stop_requested
    }

    fn request_stop(&mut self) {
        self.stop_requested = true;
    }

    fn mark_terminal(&mut self) {
        self.terminal = true;
    }

    fn advance_time(current: &mut Option<i64>, candidate: i64) {
        let candidate = candidate.max(0);
        *current = Some(current.map_or(candidate, |previous| previous.max(candidate)));
    }

    const fn snapshot(self) -> TaskSnapshot {
        TaskSnapshot {
            task_id: self.definition.task_id,
            policy: self.definition.policy,
            state: self.state,
            started_at: self.started_at,
            last_success_at: self.last_success_at,
            last_failure_at: self.last_failure_at,
            failure_category: self.failure_category,
            failure_counts: self.failure_counts,
        }
    }
}

#[derive(Debug)]
pub(super) struct TaskRuntimeCatalog {
    tasks: [TaskRuntimeState; TASK_COUNT],
}

impl TaskRuntimeCatalog {
    pub(super) fn new(mut enabled: impl FnMut(TaskId) -> bool) -> Self {
        Self {
            tasks: std::array::from_fn(|index| {
                let definition = TASK_CATALOG[index];
                TaskRuntimeState::new(definition, enabled(definition.task_id))
            }),
        }
    }

    pub(super) fn task_mut(&mut self, task_id: TaskId) -> &mut TaskRuntimeState {
        &mut self.tasks[task_id.index()]
    }

    fn task(&self, task_id: TaskId) -> &TaskRuntimeState {
        &self.tasks[task_id.index()]
    }

    pub(super) fn snapshot(&self, evaluated_at: i64) -> TaskSupervisionSnapshot {
        let tasks = self.tasks.map(TaskRuntimeState::snapshot);
        TaskSupervisionSnapshot {
            evaluated_at: evaluated_at.max(0),
            summary: TaskSummary::from_tasks(&tasks),
            tasks,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CriticalTaskFault {
    pub(crate) task_id: TaskId,
    pub(crate) category: TaskFailureCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskSupervisorError {
    RegistrationSealed,
    DuplicateRegistration(TaskId),
    PolicyMismatch {
        task_id: TaskId,
        expected: TaskPolicy,
        actual: TaskPolicy,
    },
    MissingRegistration(TaskId),
}

impl std::fmt::Display for TaskSupervisorError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RegistrationSealed => formatter.write_str("task registration is sealed"),
            Self::DuplicateRegistration(task_id) => {
                write!(formatter, "task {} is already registered", task_id.as_str())
            }
            Self::PolicyMismatch {
                task_id,
                expected,
                actual,
            } => write!(
                formatter,
                "task {} policy mismatch: expected {}, got {}",
                task_id.as_str(),
                expected.as_str(),
                actual.as_str()
            ),
            Self::MissingRegistration(task_id) => {
                write!(formatter, "task {} is not registered", task_id.as_str())
            }
        }
    }
}

impl std::error::Error for TaskSupervisorError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupBarrierError {
    RegistrationNotSealed,
    CriticalTask(CriticalTaskFault),
}

#[derive(Debug, Clone, Copy)]
struct TaskTransition {
    task_id: TaskId,
    policy: TaskPolicy,
    state: TaskState,
    failure_category: Option<TaskFailureCategory>,
}

struct TaskSupervisorState {
    runtime: TaskRuntimeCatalog,
    registered: [bool; TASK_COUNT],
    sealed: bool,
    stop_requested: bool,
    critical_fault: Option<CriticalTaskFault>,
    last_evaluated_at: i64,
}

impl TaskSupervisorState {
    fn new() -> Self {
        Self {
            runtime: TaskRuntimeCatalog::new(|_| false),
            registered: [false; TASK_COUNT],
            sealed: false,
            stop_requested: false,
            critical_fault: None,
            last_evaluated_at: 0,
        }
    }
}

pub(crate) struct TaskSupervisor {
    clock: Arc<dyn TaskClock>,
    state: Mutex<TaskSupervisorState>,
    changed: Notify,
    critical_fault_sender: watch::Sender<Option<CriticalTaskFault>>,
}

impl std::fmt::Debug for TaskSupervisor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskSupervisor")
            .finish_non_exhaustive()
    }
}

impl TaskSupervisor {
    pub(crate) fn new() -> Arc<Self> {
        Self::with_clock(Arc::new(SystemTaskClock))
    }

    pub(crate) fn with_clock(clock: Arc<dyn TaskClock>) -> Arc<Self> {
        let (critical_fault_sender, _) = watch::channel(None);
        Arc::new(Self {
            clock,
            state: Mutex::new(TaskSupervisorState::new()),
            changed: Notify::new(),
            critical_fault_sender,
        })
    }

    pub(crate) fn register(
        self: &Arc<Self>,
        task_id: TaskId,
        policy: TaskPolicy,
        enabled: bool,
    ) -> Result<TaskReporter, TaskSupervisorError> {
        let transition = {
            let mut state = self.lock_state();
            if state.sealed {
                return Err(TaskSupervisorError::RegistrationSealed);
            }
            let index = task_id.index();
            if state.registered[index] {
                return Err(TaskSupervisorError::DuplicateRegistration(task_id));
            }
            let definition = TASK_CATALOG[index];
            if definition.policy != policy {
                return Err(TaskSupervisorError::PolicyMismatch {
                    task_id,
                    expected: definition.policy,
                    actual: policy,
                });
            }
            state.registered[index] = true;
            let task = state.runtime.task_mut(task_id);
            task.reset(enabled);
            enabled.then_some(TaskTransition {
                task_id,
                policy,
                state: TaskState::Starting,
                failure_category: None,
            })
        };
        self.changed.notify_waiters();
        if let Some(transition) = transition {
            Self::log_transition(transition);
        }
        Ok(TaskReporter {
            supervisor: Arc::clone(self),
            task_id,
            terminal_reported: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn seal(&self) -> Result<(), TaskSupervisorError> {
        {
            let mut state = self.lock_state();
            if state.sealed {
                return Ok(());
            }
            if let Some(index) = state.registered.iter().position(|registered| !registered) {
                return Err(TaskSupervisorError::MissingRegistration(TaskId::ALL[index]));
            }
            state.sealed = true;
        }
        self.changed.notify_waiters();
        Ok(())
    }

    pub(crate) async fn wait_for_startup(&self) -> Result<(), StartupBarrierError> {
        loop {
            let changed = self.changed.notified();
            let status = {
                let state = self.lock_state();
                if !state.sealed {
                    return Err(StartupBarrierError::RegistrationNotSealed);
                }
                if let Some(fault) = state.critical_fault {
                    Some(Err(StartupBarrierError::CriticalTask(fault)))
                } else if state
                    .runtime
                    .tasks
                    .iter()
                    .any(|task| task.state == TaskState::Starting)
                {
                    None
                } else {
                    Some(Ok(()))
                }
            };
            if let Some(status) = status {
                return status;
            }
            changed.await;
        }
    }

    pub(crate) fn subscribe_critical_fault(&self) -> watch::Receiver<Option<CriticalTaskFault>> {
        self.critical_fault_sender.subscribe()
    }

    pub(crate) fn request_stop(&self) -> bool {
        let transitions = {
            let mut state = self.lock_state();
            if state.stop_requested {
                return false;
            }
            state.stop_requested = true;
            let mut transitions = Vec::with_capacity(TASK_COUNT);
            for task_id in TaskId::ALL {
                if !state.registered[task_id.index()] {
                    continue;
                }
                let task = state.runtime.task_mut(task_id);
                task.request_stop();
                if !task.is_terminal()
                    && matches!(
                        task.state,
                        TaskState::Starting | TaskState::Running | TaskState::Degraded
                    )
                {
                    task.set_state(TaskState::Stopping);
                    transitions.push(TaskTransition {
                        task_id,
                        policy: task.definition.policy,
                        state: TaskState::Stopping,
                        failure_category: None,
                    });
                }
            }
            transitions
        };
        self.changed.notify_waiters();
        for transition in transitions {
            Self::log_transition(transition);
        }
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn disable_unstarted_workers_for_test(&self) {
        // Router-only fixtures deliberately omit the periodic supervisor.
        // Owners which have entered their run body keep their real state.
        let mut state = self.lock_state();
        assert!(
            !state.sealed,
            "fixture must not replace a running supervisor"
        );
        assert!(state.registered.iter().all(|registered| *registered));
        for task in &mut state.runtime.tasks {
            if task.state == TaskState::Starting && task.started_at.is_none() {
                task.reset(false);
            }
        }
    }
    pub(crate) fn snapshot(&self) -> TaskSupervisionSnapshot {
        let now = self.clock.now_epoch_millis().max(0);
        let mut state = self.lock_state();
        state.last_evaluated_at = state.last_evaluated_at.max(now);
        state.runtime.snapshot(state.last_evaluated_at)
    }

    fn report_entered(&self, task_id: TaskId) -> bool {
        let now = self.clock.now_epoch_millis();
        let transition = {
            let mut state = self.lock_state();
            let task = state.runtime.task_mut(task_id);
            if task.state != TaskState::Starting || task.is_terminal() || task.stop_requested() {
                return false;
            }
            task.record_started(now);
            task.set_state(TaskState::Running);
            TaskTransition {
                task_id,
                policy: task.definition.policy,
                state: TaskState::Running,
                failure_category: None,
            }
        };
        self.changed.notify_waiters();
        Self::log_transition(transition);
        true
    }

    fn report_tick_success(&self, task_id: TaskId) -> bool {
        let now = self.clock.now_epoch_millis();
        let transition = {
            let mut state = self.lock_state();
            let task = state.runtime.task_mut(task_id);
            if task.is_terminal()
                || task.stop_requested()
                || !matches!(task.state, TaskState::Running | TaskState::Degraded)
            {
                return false;
            }
            let previous = task.state;
            task.record_success(now);
            task.set_state(TaskState::Running);
            (previous != TaskState::Running).then_some(TaskTransition {
                task_id,
                policy: task.definition.policy,
                state: TaskState::Running,
                failure_category: None,
            })
        };
        self.changed.notify_waiters();
        if let Some(transition) = transition {
            Self::log_transition(transition);
        }
        true
    }

    fn report_tick_failure(&self, task_id: TaskId) -> bool {
        let now = self.clock.now_epoch_millis();
        let transition = {
            let mut state = self.lock_state();
            let task = state.runtime.task_mut(task_id);
            if task.is_terminal()
                || task.stop_requested()
                || !matches!(task.state, TaskState::Running | TaskState::Degraded)
            {
                return false;
            }
            let previous = task.state;
            task.record_failure(TaskFailureCategory::TickFailed, now);
            task.set_state(TaskState::Degraded);
            (previous != TaskState::Degraded).then_some(TaskTransition {
                task_id,
                policy: task.definition.policy,
                state: TaskState::Degraded,
                failure_category: Some(TaskFailureCategory::TickFailed),
            })
        };
        self.changed.notify_waiters();
        if let Some(transition) = transition {
            Self::log_transition(transition);
        }
        true
    }

    fn report_stop_requested(&self, task_id: TaskId) -> bool {
        let transition = {
            let mut state = self.lock_state();
            let task = state.runtime.task_mut(task_id);
            if task.is_terminal() || task.state == TaskState::Disabled || task.stop_requested() {
                return false;
            }
            task.request_stop();
            task.set_state(TaskState::Stopping);
            TaskTransition {
                task_id,
                policy: task.definition.policy,
                state: TaskState::Stopping,
                failure_category: None,
            }
        };
        self.changed.notify_waiters();
        Self::log_transition(transition);
        true
    }

    fn report_completion(&self, task_id: TaskId, category: TaskFailureCategory) -> bool {
        debug_assert_ne!(category, TaskFailureCategory::TickFailed);
        let now = self.clock.now_epoch_millis();
        let (transition, fault) = {
            let mut state = self.lock_state();
            let task = state.runtime.task_mut(task_id);
            if task.is_terminal() || task.state == TaskState::Disabled {
                return false;
            }
            if task.stop_requested() && category != TaskFailureCategory::Panic {
                task.mark_terminal();
                task.set_state(TaskState::Stopped);
                (
                    TaskTransition {
                        task_id,
                        policy: task.definition.policy,
                        state: TaskState::Stopped,
                        failure_category: None,
                    },
                    None,
                )
            } else {
                let policy = task.definition.policy;
                task.record_failure(category, now);
                task.mark_terminal();
                let terminal_state = match policy {
                    TaskPolicy::Critical => TaskState::Failed,
                    TaskPolicy::Degradable => TaskState::Degraded,
                };
                task.set_state(terminal_state);
                let fault = (policy == TaskPolicy::Critical && state.critical_fault.is_none())
                    .then_some(CriticalTaskFault { task_id, category });
                if let Some(fault) = fault {
                    state.critical_fault = Some(fault);
                }
                (
                    TaskTransition {
                        task_id,
                        policy,
                        state: terminal_state,
                        failure_category: Some(category),
                    },
                    fault,
                )
            }
        };
        self.changed.notify_waiters();
        Self::log_transition(transition);
        if let Some(fault) = fault {
            self.critical_fault_sender.send_replace(Some(fault));
        }
        true
    }

    fn report_joined_after_stop(&self, task_id: TaskId) -> bool {
        let transition = {
            let mut state = self.lock_state();
            let task = state.runtime.task_mut(task_id);
            if task.is_terminal() || !task.stop_requested() || task.state == TaskState::Disabled {
                return false;
            }
            task.mark_terminal();
            task.set_state(TaskState::Stopped);
            TaskTransition {
                task_id,
                policy: task.definition.policy,
                state: TaskState::Stopped,
                failure_category: None,
            }
        };
        self.changed.notify_waiters();
        Self::log_transition(transition);
        true
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, TaskSupervisorState> {
        self.state
            .lock()
            .expect("task supervisor state mutex should not be poisoned")
    }

    fn log_transition(transition: TaskTransition) {
        let task_id = transition.task_id.as_str();
        let policy = transition.policy.as_str();
        let state = transition.state.as_str();
        let failure_category = transition.failure_category.map(TaskFailureCategory::as_str);
        match transition.state {
            TaskState::Failed => crate::error_event!(
                "task_supervision.state_transition",
                task_id = task_id,
                policy = policy,
                state = state,
                failure_category = failure_category,
            ),
            TaskState::Degraded => crate::warn_event!(
                "task_supervision.state_transition",
                task_id = task_id,
                policy = policy,
                state = state,
                failure_category = failure_category,
            ),
            _ => crate::debug_event!(
                "task_supervision.state_transition",
                task_id = task_id,
                policy = policy,
                state = state,
                failure_category = failure_category,
            ),
        }
    }
}

#[derive(Clone)]
pub(crate) struct TaskReporter {
    supervisor: Arc<TaskSupervisor>,
    task_id: TaskId,
    terminal_reported: Arc<AtomicBool>,
}

impl std::fmt::Debug for TaskReporter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskReporter")
            .field("task_id", &self.task_id)
            .finish_non_exhaustive()
    }
}

impl TaskReporter {
    pub(crate) fn entered_run_body(&self) -> bool {
        self.supervisor.report_entered(self.task_id)
    }

    pub(crate) fn tick_succeeded(&self) -> bool {
        self.supervisor.report_tick_success(self.task_id)
    }

    pub(crate) fn tick_failed(&self) -> bool {
        self.supervisor.report_tick_failure(self.task_id)
    }

    pub(crate) fn report_tick_outcome(&self, outcome: TaskTickOutcome) -> bool {
        match outcome {
            TaskTickOutcome::Succeeded => self.tick_succeeded(),
            TaskTickOutcome::Failed => self.tick_failed(),
            TaskTickOutcome::Neutral => false,
        }
    }

    pub(crate) fn terminal_guard(&self) -> TaskTerminalGuard {
        TaskTerminalGuard {
            reporter: self.clone(),
        }
    }

    pub(crate) fn stop_requested(&self) -> bool {
        self.supervisor
            .lock_state()
            .runtime
            .task(self.task_id)
            .stop_requested()
    }

    pub(crate) fn request_stop(&self) -> bool {
        self.supervisor.report_stop_requested(self.task_id)
    }

    pub(super) fn spawn<F>(&self, future: F) -> SupervisedTaskHandle
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let reporter = self.clone();
        let terminal_guard = self.terminal_guard();
        let worker = tokio::spawn(async move {
            reporter.entered_run_body();
            future.await;
        });
        let abort_handle = worker.abort_handle();
        let observer_guard = terminal_guard.clone();
        let observer = tokio::spawn(async move {
            match worker.await {
                Ok(()) => {
                    terminal_guard.report_terminal(TaskFailureCategory::UnexpectedReturn);
                }
                Err(error) if error.is_panic() => {
                    terminal_guard.report_terminal(TaskFailureCategory::Panic);
                }
                Err(_) => {
                    terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
                }
            }
        });
        SupervisedTaskHandle {
            observer,
            abort_handle,
            terminal_guard: observer_guard,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TaskTerminalGuard {
    reporter: TaskReporter,
}

impl TaskTerminalGuard {
    pub(crate) fn stop_requested(&self) -> bool {
        self.reporter.stop_requested()
    }

    pub(crate) fn request_stop(&self) -> bool {
        self.reporter.request_stop()
    }

    pub(crate) fn report_terminal(&self, category: TaskFailureCategory) -> bool {
        if category == TaskFailureCategory::TickFailed
            || self
                .reporter
                .terminal_reported
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return false;
        }
        self.reporter
            .supervisor
            .report_completion(self.reporter.task_id, category)
    }

    pub(crate) fn report_stopped(&self) -> bool {
        if self
            .reporter
            .terminal_reported
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        self.reporter
            .supervisor
            .report_joined_after_stop(self.reporter.task_id)
    }
}

pub(super) struct SupervisedTaskHandle {
    observer: tokio::task::JoinHandle<()>,
    abort_handle: tokio::task::AbortHandle,
    terminal_guard: TaskTerminalGuard,
}

impl SupervisedTaskHandle {
    pub(super) fn abort(&self) {
        self.abort_handle.abort();
    }

    #[cfg(test)]
    pub(super) async fn join(self) {
        if self.observer.await.is_err() {
            self.terminal_guard
                .report_terminal(TaskFailureCategory::JoinFailed);
        }
    }

    pub(super) async fn join_mut(&mut self) {
        if (&mut self.observer).await.is_err() {
            self.terminal_guard
                .report_terminal(TaskFailureCategory::JoinFailed);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        sync::{
            Barrier,
            atomic::{AtomicI64, AtomicUsize},
        },
    };

    use futures::FutureExt;
    use tokio::sync::oneshot;

    use super::*;

    #[derive(Debug)]
    struct TestClock(AtomicI64);

    impl TestClock {
        fn new(now_epoch_millis: i64) -> Self {
            Self(AtomicI64::new(now_epoch_millis))
        }

        fn set(&self, now_epoch_millis: i64) {
            self.0.store(now_epoch_millis, Ordering::Release);
        }
    }

    impl TaskClock for TestClock {
        fn now_epoch_millis(&self) -> i64 {
            self.0.load(Ordering::Acquire)
        }
    }

    fn register_all(
        supervisor: &Arc<TaskSupervisor>,
        enabled: impl Fn(TaskId) -> bool,
    ) -> [TaskReporter; TASK_COUNT] {
        std::array::from_fn(|index| {
            let entry = TASK_CATALOG[index];
            supervisor
                .register(entry.task_id, entry.policy, enabled(entry.task_id))
                .expect("fixed test registration should succeed")
        })
    }

    #[test]
    fn fixed_catalog_has_the_required_unique_order_policy_and_labels() {
        let expected = [
            ("request_evidence_persistence", "CRITICAL"),
            ("request_evidence_post_commit", "DEGRADABLE"),
            ("request_artifact_writer", "DEGRADABLE"),
            ("request_artifact_reconciler", "DEGRADABLE"),
            ("catalog_memory_cache_cleanup", "DEGRADABLE"),
            ("fx_rate_refresh", "DEGRADABLE"),
            ("credit_replenishment", "DEGRADABLE"),
            ("credit_runtime_reconciliation", "DEGRADABLE"),
            ("manager_session_cleanup", "DEGRADABLE"),
            ("ops_event_evaluation", "DEGRADABLE"),
            ("ops_notification_delivery", "DEGRADABLE"),
            ("performance_log_writer", "DEGRADABLE"),
        ];

        assert_eq!(TASK_CATALOG.len(), TASK_COUNT);
        assert_eq!(TaskId::ALL.len(), TASK_COUNT);
        assert_eq!(
            TASK_CATALOG.map(|entry| entry.task_id),
            TaskId::ALL,
            "the catalog and every snapshot order derive from TaskId::ALL"
        );
        assert_eq!(
            TASK_CATALOG.map(|entry| (entry.task_id.as_str(), entry.policy.as_str())),
            expected
        );
        assert_eq!(
            TASK_CATALOG
                .iter()
                .map(|entry| entry.task_id)
                .collect::<HashSet<_>>()
                .len(),
            TASK_COUNT
        );
    }

    #[test]
    fn state_and_failure_category_labels_are_closed_and_stable() {
        assert_eq!(
            [
                TaskState::Disabled,
                TaskState::Starting,
                TaskState::Running,
                TaskState::Degraded,
                TaskState::Failed,
                TaskState::Stopping,
                TaskState::Stopped,
            ]
            .map(TaskState::as_str),
            [
                "DISABLED", "STARTING", "RUNNING", "DEGRADED", "FAILED", "STOPPING", "STOPPED",
            ]
        );
        assert_eq!(
            TaskFailureCategory::ALL.map(TaskFailureCategory::as_str),
            ["TICK_FAILED", "UNEXPECTED_RETURN", "PANIC", "JOIN_FAILED"]
        );
    }

    #[test]
    fn disabled_initialization_has_null_times_zero_counts_and_conserved_summary() {
        let catalog = TaskRuntimeCatalog::new(|_| false);
        let snapshot = catalog.snapshot(-100);

        assert_eq!(snapshot.evaluated_at, 0);
        assert_eq!(snapshot.tasks.map(|task| task.task_id), TaskId::ALL);
        for task in snapshot.tasks {
            assert_eq!(task.state, TaskState::Disabled);
            assert_eq!(task.started_at, None);
            assert_eq!(task.last_success_at, None);
            assert_eq!(task.last_failure_at, None);
            assert_eq!(task.failure_category, None);
            for category in TaskFailureCategory::ALL {
                assert_eq!(task.failure_counts.get(category), 0);
            }
        }
        let summary = snapshot.summary.expect("no task is STARTING");
        assert_eq!(summary.total, TASK_COUNT);
        assert_eq!(summary.disabled, TASK_COUNT);
        assert_eq!(summary.classified(), TASK_COUNT);
    }

    #[test]
    fn starting_task_prevents_a_serving_summary() {
        let catalog =
            TaskRuntimeCatalog::new(|task_id| task_id == TaskId::RequestEvidencePersistence);
        let snapshot = catalog.snapshot(1);

        assert!(snapshot.summary.is_none());
        assert_eq!(snapshot.tasks[0].state, TaskState::Starting);
        assert!(
            snapshot.tasks[1..]
                .iter()
                .all(|task| task.state == TaskState::Disabled)
        );
    }

    #[test]
    fn task_times_are_non_negative_and_never_move_backwards() {
        let mut catalog = TaskRuntimeCatalog::new(|_| true);
        let task = catalog.task_mut(TaskId::RequestEvidencePersistence);
        task.record_started(-5);
        task.record_started(200);
        task.record_started(100);
        task.record_success(150);
        task.record_success(140);
        task.record_failure(TaskFailureCategory::TickFailed, 175);
        task.record_failure(TaskFailureCategory::Panic, 160);
        let task = catalog.snapshot(50).tasks[0];

        assert_eq!(task.started_at, Some(200));
        assert_eq!(task.last_success_at, Some(150));
        assert_eq!(task.last_failure_at, Some(175));
        assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    }

    #[test]
    fn failure_counters_have_four_fixed_saturating_slots() {
        let mut counts = TaskFailureCounts {
            values: [u64::MAX, 2, 3, 4],
        };

        counts.increment(TaskFailureCategory::TickFailed);
        counts.increment(TaskFailureCategory::UnexpectedReturn);

        assert_eq!(counts.get(TaskFailureCategory::TickFailed), u64::MAX);
        assert_eq!(counts.get(TaskFailureCategory::UnexpectedReturn), 3);
        assert_eq!(counts.get(TaskFailureCategory::Panic), 3);
        assert_eq!(counts.get(TaskFailureCategory::JoinFailed), 4);
    }

    #[test]
    fn serviceable_states_produce_a_conserved_summary() {
        let mut catalog = TaskRuntimeCatalog::new(|_| true);
        let states = [
            TaskState::Disabled,
            TaskState::Running,
            TaskState::Running,
            TaskState::Degraded,
            TaskState::Degraded,
            TaskState::Failed,
            TaskState::Failed,
            TaskState::Stopping,
            TaskState::Stopping,
            TaskState::Stopped,
            TaskState::Stopped,
            TaskState::Running,
        ];
        for (task_id, state) in TaskId::ALL.into_iter().zip(states) {
            catalog.task_mut(task_id).set_state(state);
        }

        let summary = catalog.snapshot(10).summary.expect("no task is STARTING");
        assert_eq!(summary.total, TASK_COUNT);
        assert_eq!(summary.disabled, 1);
        assert_eq!(summary.running, 3);
        assert_eq!(summary.degraded, 2);
        assert_eq!(summary.failed, 2);
        assert_eq!(summary.stopping, 2);
        assert_eq!(summary.stopped, 2);
        assert_eq!(summary.classified(), TASK_COUNT);
    }

    #[test]
    fn registration_rejects_policy_drift_duplicates_missing_ids_and_post_seal_changes() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(1)));
        assert!(matches!(
            supervisor.register(
                TaskId::RequestEvidencePersistence,
                TaskPolicy::Degradable,
                true
            ),
            Err(TaskSupervisorError::PolicyMismatch {
                task_id: TaskId::RequestEvidencePersistence,
                expected: TaskPolicy::Critical,
                actual: TaskPolicy::Degradable,
            })
        ));
        supervisor
            .register(
                TaskId::RequestEvidencePersistence,
                TaskPolicy::Critical,
                true,
            )
            .expect("correct policy should register");
        assert!(matches!(
            supervisor.register(
                TaskId::RequestEvidencePersistence,
                TaskPolicy::Critical,
                true
            ),
            Err(TaskSupervisorError::DuplicateRegistration(
                TaskId::RequestEvidencePersistence
            ))
        ));
        assert_eq!(
            supervisor.seal(),
            Err(TaskSupervisorError::MissingRegistration(
                TaskId::RequestEvidencePostCommit
            ))
        );

        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(1)));
        register_all(&supervisor, |_| false);
        assert_eq!(supervisor.seal(), Ok(()));
        assert_eq!(supervisor.seal(), Ok(()));
        assert!(matches!(
            supervisor.register(TaskId::ManagerSessionCleanup, TaskPolicy::Degradable, false),
            Err(TaskSupervisorError::RegistrationSealed)
        ));
    }

    #[tokio::test]
    async fn startup_barrier_waits_for_run_body_but_not_the_first_tick() {
        let clock = Arc::new(TestClock::new(100));
        let supervisor = TaskSupervisor::with_clock(clock);
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::ManagerSessionCleanup
        });
        supervisor.seal().expect("catalog should seal");

        let barrier = supervisor.wait_for_startup();
        tokio::pin!(barrier);
        assert!(
            barrier.as_mut().now_or_never().is_none(),
            "STARTING must hold the barrier"
        );

        let (release_sender, release_receiver) = oneshot::channel();
        let handle = reporters[TaskId::ManagerSessionCleanup.index()].spawn(async move {
            let _ = release_receiver.await;
        });
        assert_eq!(barrier.await, Ok(()));
        let task = supervisor.snapshot().tasks[TaskId::ManagerSessionCleanup.index()];
        assert_eq!(task.state, TaskState::Running);
        assert_eq!(task.started_at, Some(100));
        assert_eq!(task.last_success_at, None);

        assert!(supervisor.request_stop());
        assert!(!supervisor.request_stop());
        release_sender
            .send(())
            .expect("controlled worker should still be waiting");
        handle.join().await;
        let task = supervisor.snapshot().tasks[TaskId::ManagerSessionCleanup.index()];
        assert_eq!(task.state, TaskState::Stopped);
        for category in TaskFailureCategory::ALL {
            assert_eq!(task.failure_counts.get(category), 0);
        }
    }

    #[test]
    fn stop_while_starting_rejects_late_entry_and_finishes_only_at_owner_join() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(101)));
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::ManagerSessionCleanup
        });
        let reporter = &reporters[TaskId::ManagerSessionCleanup.index()];
        let terminal_guard = reporter.terminal_guard();

        assert!(supervisor.request_stop());
        assert_eq!(
            supervisor.snapshot().tasks[TaskId::ManagerSessionCleanup.index()].state,
            TaskState::Stopping
        );
        assert!(!reporter.entered_run_body());
        assert_eq!(
            supervisor.snapshot().tasks[TaskId::ManagerSessionCleanup.index()].state,
            TaskState::Stopping
        );
        assert!(terminal_guard.report_stopped());

        let task = supervisor.snapshot().tasks[TaskId::ManagerSessionCleanup.index()];
        assert_eq!(task.state, TaskState::Stopped);
        assert_eq!(task.started_at, None);
        for category in TaskFailureCategory::ALL {
            assert_eq!(task.failure_counts.get(category), 0);
        }
    }

    #[test]
    fn concurrent_normal_return_and_stop_are_linearized_without_deadlock_or_reclassification() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(102)));
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::CreditRuntimeReconciliation
        });
        let reporter = &reporters[TaskId::CreditRuntimeReconciliation.index()];
        assert!(reporter.entered_run_body());
        let terminal_guard = reporter.terminal_guard();
        let start = Arc::new(Barrier::new(3));

        std::thread::scope(|scope| {
            scope.spawn({
                let supervisor = Arc::clone(&supervisor);
                let start = Arc::clone(&start);
                move || {
                    start.wait();
                    supervisor.request_stop();
                }
            });
            scope.spawn({
                let start = Arc::clone(&start);
                move || {
                    start.wait();
                    terminal_guard.report_terminal(TaskFailureCategory::UnexpectedReturn);
                }
            });
            start.wait();
        });

        assert!(
            !supervisor.request_stop(),
            "repeated stop must be idempotent"
        );
        let task = supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()];
        match task.state {
            TaskState::Stopped => {
                assert_eq!(task.failure_category, None);
                assert_eq!(
                    task.failure_counts
                        .get(TaskFailureCategory::UnexpectedReturn),
                    0
                );
            }
            TaskState::Degraded => {
                assert_eq!(
                    task.failure_category,
                    Some(TaskFailureCategory::UnexpectedReturn)
                );
                assert_eq!(
                    task.failure_counts
                        .get(TaskFailureCategory::UnexpectedReturn),
                    1
                );
            }
            state => panic!("race must resolve to STOPPED or DEGRADED, got {state:?}"),
        }
        assert!(
            !reporter.terminal_guard().report_stopped(),
            "the losing close path cannot overwrite the terminal result"
        );
    }

    #[test]
    fn shutdown_preserves_preexisting_degraded_and_failed_terminal_states() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(103)));
        let reporters = register_all(&supervisor, |task_id| {
            matches!(
                task_id,
                TaskId::RequestEvidencePersistence | TaskId::RequestArtifactWriter
            )
        });
        let evidence = &reporters[TaskId::RequestEvidencePersistence.index()];
        let artifact = &reporters[TaskId::RequestArtifactWriter.index()];
        assert!(evidence.entered_run_body());
        assert!(artifact.entered_run_body());
        assert!(
            evidence
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic)
        );
        assert!(
            artifact
                .terminal_guard()
                .report_terminal(TaskFailureCategory::UnexpectedReturn)
        );

        assert!(supervisor.request_stop());
        assert!(!evidence.terminal_guard().report_stopped());
        assert!(!artifact.terminal_guard().report_stopped());
        let snapshot = supervisor.snapshot();
        let evidence = snapshot.tasks[TaskId::RequestEvidencePersistence.index()];
        let artifact = snapshot.tasks[TaskId::RequestArtifactWriter.index()];
        assert_eq!(evidence.state, TaskState::Failed);
        assert_eq!(evidence.failure_category, Some(TaskFailureCategory::Panic));
        assert_eq!(artifact.state, TaskState::Degraded);
        assert_eq!(
            artifact.failure_category,
            Some(TaskFailureCategory::UnexpectedReturn)
        );
    }

    #[test]
    fn panic_after_stop_requested_remains_a_terminal_failure() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(104)));
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::RequestEvidencePersistence
        });
        let evidence = &reporters[TaskId::RequestEvidencePersistence.index()];
        assert!(evidence.entered_run_body());
        assert!(supervisor.request_stop());

        assert!(
            evidence
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic)
        );

        let task = supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()];
        assert_eq!(task.state, TaskState::Failed);
        assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
        assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
        assert_eq!(
            *supervisor.subscribe_critical_fault().borrow(),
            Some(CriticalTaskFault {
                task_id: TaskId::RequestEvidencePersistence,
                category: TaskFailureCategory::Panic,
            })
        );
    }

    #[test]
    fn tick_failure_recovery_retains_history_and_uses_the_injected_monotonic_clock() {
        let clock = Arc::new(TestClock::new(100));
        let supervisor = TaskSupervisor::with_clock(clock.clone());
        let reporters = register_all(&supervisor, |task_id| task_id == TaskId::FxRateRefresh);
        supervisor.seal().expect("catalog should seal");
        let reporter = &reporters[TaskId::FxRateRefresh.index()];

        assert!(reporter.entered_run_body());
        clock.set(200);
        assert!(reporter.tick_failed());
        assert!(reporter.tick_failed());
        clock.set(150);
        assert!(reporter.tick_succeeded());
        let first = supervisor.snapshot();
        clock.set(125);
        let second = supervisor.snapshot();
        let task = second.tasks[TaskId::FxRateRefresh.index()];

        assert_eq!(first.evaluated_at, 150);
        assert_eq!(second.evaluated_at, 150);
        assert_eq!(task.state, TaskState::Running);
        assert_eq!(task.started_at, Some(100));
        assert_eq!(task.last_success_at, Some(150));
        assert_eq!(task.last_failure_at, Some(200));
        assert_eq!(task.failure_category, Some(TaskFailureCategory::TickFailed));
        assert_eq!(task.failure_counts.get(TaskFailureCategory::TickFailed), 2);
    }

    #[tokio::test]
    async fn degradable_normal_return_is_observed_once_without_restart() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(10)));
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::CreditReplenishment
        });
        supervisor.seal().expect("catalog should seal");
        let executions = Arc::new(AtomicUsize::new(0));
        let handle = reporters[TaskId::CreditReplenishment.index()].spawn({
            let executions = Arc::clone(&executions);
            async move {
                executions.fetch_add(1, Ordering::AcqRel);
            }
        });

        handle.join().await;
        assert_eq!(supervisor.wait_for_startup().await, Ok(()));
        let task = supervisor.snapshot().tasks[TaskId::CreditReplenishment.index()];
        assert_eq!(task.state, TaskState::Degraded);
        assert_eq!(
            task.failure_category,
            Some(TaskFailureCategory::UnexpectedReturn)
        );
        assert_eq!(
            task.failure_counts
                .get(TaskFailureCategory::UnexpectedReturn),
            1
        );
        assert_eq!(executions.load(Ordering::Acquire), 1);
        assert!(supervisor.subscribe_critical_fault().borrow().is_none());
    }

    #[tokio::test]
    async fn critical_panic_publishes_once_and_is_not_recounted_as_join_failure() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(20)));
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::RequestEvidencePersistence
        });
        supervisor.seal().expect("catalog should seal");
        let reporter = &reporters[TaskId::RequestEvidencePersistence.index()];
        let fault_receiver = supervisor.subscribe_critical_fault();
        let handle = reporter.spawn(async move {
            panic!("panic payload must never enter task supervision state");
        });

        handle.join().await;
        let expected = CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        };
        assert_eq!(*fault_receiver.borrow(), Some(expected));
        assert_eq!(
            supervisor.wait_for_startup().await,
            Err(StartupBarrierError::CriticalTask(expected))
        );
        assert!(
            !reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::JoinFailed)
        );
        let task = supervisor.snapshot().tasks[0];
        assert_eq!(task.state, TaskState::Failed);
        assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
        assert_eq!(task.failure_counts.get(TaskFailureCategory::JoinFailed), 0);
    }

    #[tokio::test]
    async fn aborted_registry_owned_future_is_join_failed_and_never_restarted() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(30)));
        let reporters = register_all(&supervisor, |task_id| {
            task_id == TaskId::CreditRuntimeReconciliation
        });
        supervisor.seal().expect("catalog should seal");
        let handle =
            reporters[TaskId::CreditRuntimeReconciliation.index()].spawn(std::future::pending());

        supervisor
            .wait_for_startup()
            .await
            .expect("run body should satisfy the barrier");
        handle.abort();
        handle.join().await;
        let task = supervisor.snapshot().tasks[TaskId::CreditRuntimeReconciliation.index()];
        assert_eq!(task.state, TaskState::Degraded);
        assert_eq!(task.failure_category, Some(TaskFailureCategory::JoinFailed));
        assert_eq!(task.failure_counts.get(TaskFailureCategory::JoinFailed), 1);
    }

    #[test]
    fn component_terminal_guard_preserves_degradable_split_and_first_critical_fault() {
        let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(40)));
        let reporters = register_all(&supervisor, |task_id| {
            matches!(
                task_id,
                TaskId::RequestEvidencePersistence | TaskId::RequestArtifactWriter
            )
        });
        supervisor.seal().expect("catalog should seal");
        let evidence = &reporters[TaskId::RequestEvidencePersistence.index()];
        let artifact = &reporters[TaskId::RequestArtifactWriter.index()];
        assert!(evidence.entered_run_body());
        assert!(artifact.entered_run_body());
        let fault_receiver = supervisor.subscribe_critical_fault();

        assert!(
            artifact
                .terminal_guard()
                .report_terminal(TaskFailureCategory::UnexpectedReturn)
        );
        assert!(fault_receiver.borrow().is_none());
        assert!(
            evidence
                .terminal_guard()
                .report_terminal(TaskFailureCategory::JoinFailed)
        );
        assert!(
            !evidence
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic)
        );

        assert_eq!(
            *fault_receiver.borrow(),
            Some(CriticalTaskFault {
                task_id: TaskId::RequestEvidencePersistence,
                category: TaskFailureCategory::JoinFailed,
            })
        );
        let snapshot = supervisor.snapshot();
        assert_eq!(
            snapshot.tasks[TaskId::RequestArtifactWriter.index()].state,
            TaskState::Degraded
        );
        assert_eq!(
            snapshot.tasks[TaskId::RequestEvidencePersistence.index()].state,
            TaskState::Failed
        );
    }

    #[test]
    fn every_periodic_worker_tick_can_degrade_recover_and_preserve_fx_neutral_state() {
        let task_ids = [
            TaskId::CatalogMemoryCacheCleanup,
            TaskId::FxRateRefresh,
            TaskId::CreditReplenishment,
            TaskId::CreditRuntimeReconciliation,
            TaskId::ManagerSessionCleanup,
            TaskId::OpsEventEvaluation,
            TaskId::OpsNotificationDelivery,
        ];
        for task_id in task_ids {
            let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(50)));
            let reporter = supervisor
                .register(task_id, task_id.policy(), true)
                .expect("periodic task should register");
            assert!(reporter.entered_run_body());
            assert!(reporter.report_tick_outcome(TaskTickOutcome::Failed));
            let degraded = supervisor.snapshot().tasks[task_id.index()];
            assert_eq!(degraded.state, TaskState::Degraded, "{task_id:?}");
            assert_eq!(
                degraded.failure_counts.get(TaskFailureCategory::TickFailed),
                1,
                "{task_id:?}"
            );
            assert!(reporter.report_tick_outcome(TaskTickOutcome::Succeeded));
            let recovered = supervisor.snapshot().tasks[task_id.index()];
            assert_eq!(recovered.state, TaskState::Running, "{task_id:?}");
            assert_eq!(
                recovered.failure_category,
                Some(TaskFailureCategory::TickFailed),
                "{task_id:?}"
            );

            if task_id == TaskId::FxRateRefresh {
                let before = recovered;
                assert!(!reporter.report_tick_outcome(TaskTickOutcome::Neutral));
                assert_eq!(supervisor.snapshot().tasks[task_id.index()], before);
            }
        }
    }

    #[tokio::test]
    async fn every_registry_owned_periodic_id_classifies_early_return_panic_and_abort_once() {
        let task_ids = [
            TaskId::CatalogMemoryCacheCleanup,
            TaskId::FxRateRefresh,
            TaskId::CreditReplenishment,
            TaskId::CreditRuntimeReconciliation,
            TaskId::ManagerSessionCleanup,
            TaskId::OpsEventEvaluation,
            TaskId::OpsNotificationDelivery,
        ];
        for task_id in task_ids {
            for (category, spawn) in [
                (TaskFailureCategory::UnexpectedReturn, 0_u8),
                (TaskFailureCategory::Panic, 1_u8),
                (TaskFailureCategory::JoinFailed, 2_u8),
            ] {
                let supervisor = TaskSupervisor::with_clock(Arc::new(TestClock::new(60)));
                let reporter = supervisor
                    .register(task_id, task_id.policy(), true)
                    .expect("periodic task should register");
                let handle = match spawn {
                    0 => reporter.spawn(async {}),
                    1 => reporter.spawn(async { panic!("synthetic periodic task panic") }),
                    _ => reporter.spawn(std::future::pending()),
                };
                if spawn == 2 {
                    tokio::task::yield_now().await;
                    handle.abort();
                }
                handle.join().await;

                let task = supervisor.snapshot().tasks[task_id.index()];
                assert_eq!(task.state, TaskState::Degraded, "{task_id:?} {category:?}");
                assert_eq!(task.failure_category, Some(category), "{task_id:?}");
                assert_eq!(task.failure_counts.get(category), 1, "{task_id:?}");
                assert!(
                    !reporter.report_tick_outcome(TaskTickOutcome::Succeeded),
                    "terminal {task_id:?} must not restart"
                );
            }
        }
    }
}
