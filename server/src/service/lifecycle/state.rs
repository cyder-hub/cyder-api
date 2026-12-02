use std::time::Duration;

use tokio::time::Instant;

use crate::config::ShutdownConfig;

use super::{
    ShutdownCause,
    deadline::ShutdownDeadlines,
    request_registry::{
        DispatchPermissionError, ProxyRequestRegistrationError, ProxyRequestRegistrySnapshot,
        RequestCancellation, RequestDispatchPermission, RequestRegistryState,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ShutdownPhase {
    Running,
    Draining,
    RequestGrace,
    ForceCancel,
    PersistenceDrain,
    WorkerDependencyStop,
    Exit,
}

impl ShutdownPhase {
    #[cfg(test)]
    pub(crate) const ORDERED: [Self; 7] = [
        Self::Running,
        Self::Draining,
        Self::RequestGrace,
        Self::ForceCancel,
        Self::PersistenceDrain,
        Self::WorkerDependencyStop,
        Self::Exit,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "RUNNING",
            Self::Draining => "DRAINING",
            Self::RequestGrace => "REQUEST_GRACE",
            Self::ForceCancel => "FORCE_CANCEL",
            Self::PersistenceDrain => "PERSISTENCE_DRAIN",
            Self::WorkerDependencyStop => "WORKER_DEPENDENCY_STOP",
            Self::Exit => "EXIT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShutdownEscalationReason {
    CriticalTaskFault,
    RepeatedExternalSignal,
    RequestGraceExpired,
    ForceCancelGraceExpired,
    GlobalDeadlineExpired,
}

impl ShutdownEscalationReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::CriticalTaskFault => "critical_task_fault",
            Self::RepeatedExternalSignal => "repeated_external_signal",
            Self::RequestGraceExpired => "request_grace_expired",
            Self::ForceCancelGraceExpired => "force_cancel_grace_expired",
            Self::GlobalDeadlineExpired => "global_deadline_expired",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LifecycleSnapshot {
    pub(crate) phase: ShutdownPhase,
    pub(crate) cause: Option<ShutdownCause>,
    pub(crate) process_exit_code: Option<u8>,
    pub(crate) external_signal_count: u32,
    pub(crate) repeat_signal_escalation_recorded: bool,
    pub(crate) proxy_requests: ProxyRequestRegistrySnapshot,
    pub(crate) shutdown_started_at: Option<Instant>,
    pub(crate) global_deadline: Option<Instant>,
    pub(crate) request_grace_deadline: Option<Instant>,
    pub(crate) force_cancel_deadline: Option<Instant>,
}

impl LifecycleSnapshot {
    pub(crate) fn remaining_budget(self, now: Instant) -> Option<Duration> {
        self.global_deadline
            .map(|deadline| deadline.checked_duration_since(now).unwrap_or_default())
    }

    #[allow(dead_code)]
    pub(crate) fn clamp_deadline(self, component_deadline: Instant) -> Instant {
        self.global_deadline
            .map_or(component_deadline, |global| component_deadline.min(global))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LifecycleTransition {
    pub(super) previous_phase: ShutdownPhase,
    pub(super) snapshot: LifecycleSnapshot,
    pub(super) started: bool,
    pub(super) escalation: Option<ShutdownEscalationReason>,
    pub(super) deadline_exhausted: bool,
}

impl LifecycleTransition {
    fn unchanged(snapshot: LifecycleSnapshot) -> Self {
        Self {
            previous_phase: snapshot.phase,
            snapshot,
            started: false,
            escalation: None,
            deadline_exhausted: false,
        }
    }

    pub(super) fn phase_changed(self) -> bool {
        self.previous_phase != self.snapshot.phase
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidShutdownPhaseTransition {
    pub(crate) current: ShutdownPhase,
    pub(crate) requested: ShutdownPhase,
}

pub(super) struct LifecycleState {
    config: ShutdownConfig,
    phase: ShutdownPhase,
    cause: Option<ShutdownCause>,
    process_exit_code: Option<u8>,
    external_signal_count: u32,
    repeat_signal_escalation_recorded: bool,
    deadline_exhaustion_recorded: bool,
    deadlines: Option<ShutdownDeadlines>,
    requests: RequestRegistryState,
}

impl LifecycleState {
    pub(super) fn new(config: ShutdownConfig) -> Self {
        Self {
            config,
            phase: ShutdownPhase::Running,
            cause: None,
            process_exit_code: None,
            external_signal_count: 0,
            repeat_signal_escalation_recorded: false,
            deadline_exhaustion_recorded: false,
            deadlines: None,
            requests: RequestRegistryState::new(),
        }
    }

    pub(super) fn snapshot(&self) -> LifecycleSnapshot {
        let deadlines = self.deadlines;
        LifecycleSnapshot {
            phase: self.phase,
            cause: self.cause,
            process_exit_code: self.process_exit_code,
            external_signal_count: self.external_signal_count,
            repeat_signal_escalation_recorded: self.repeat_signal_escalation_recorded,
            proxy_requests: self.requests.snapshot(),
            shutdown_started_at: deadlines.map(ShutdownDeadlines::started_at),
            global_deadline: deadlines.map(ShutdownDeadlines::global),
            request_grace_deadline: deadlines.and_then(ShutdownDeadlines::request_grace),
            force_cancel_deadline: deadlines.and_then(ShutdownDeadlines::force_cancel),
        }
    }

    pub(super) fn accept_cause(
        &mut self,
        cause: ShutdownCause,
        now: Instant,
    ) -> LifecycleTransition {
        match cause {
            ShutdownCause::ExternalSignal => self.accept_external_signal(now),
            ShutdownCause::CriticalTask(_) => self.accept_critical_fault(cause, now),
        }
    }

    pub(super) fn register_proxy_request(
        &mut self,
    ) -> Result<(u64, RequestCancellation), ProxyRequestRegistrationError> {
        if self.phase != ShutdownPhase::Running {
            return Err(ProxyRequestRegistrationError::ShuttingDown(self.phase));
        }
        Ok(self.requests.register())
    }

    pub(super) fn complete_proxy_request(&mut self, registration_id: u64) -> bool {
        self.requests.complete(registration_id)
    }

    pub(super) fn acquire_dispatch_permission(
        &mut self,
        registration_id: u64,
    ) -> Result<RequestDispatchPermission, DispatchPermissionError> {
        self.requests.grant_dispatch(registration_id, self.phase)
    }

    fn accept_external_signal(&mut self, now: Instant) -> LifecycleTransition {
        self.external_signal_count = self.external_signal_count.saturating_add(1);
        if self.cause.is_none() {
            let previous_phase = self.phase;
            self.start(ShutdownCause::ExternalSignal, now);
            self.set_phase(ShutdownPhase::Draining, now);
            return LifecycleTransition {
                previous_phase,
                snapshot: self.snapshot(),
                started: true,
                escalation: None,
                deadline_exhausted: false,
            };
        }

        let previous_phase = self.phase;
        let escalation = if self.repeat_signal_escalation_recorded {
            None
        } else {
            self.repeat_signal_escalation_recorded = true;
            Some(ShutdownEscalationReason::RepeatedExternalSignal)
        };
        if matches!(
            self.phase,
            ShutdownPhase::Draining | ShutdownPhase::RequestGrace
        ) {
            self.set_phase(ShutdownPhase::ForceCancel, now);
        }
        LifecycleTransition {
            previous_phase,
            snapshot: self.snapshot(),
            started: false,
            escalation,
            deadline_exhausted: false,
        }
    }

    fn accept_critical_fault(&mut self, cause: ShutdownCause, now: Instant) -> LifecycleTransition {
        if self.cause.is_none() {
            let previous_phase = self.phase;
            self.start(cause, now);
            self.set_phase(ShutdownPhase::ForceCancel, now);
            return LifecycleTransition {
                previous_phase,
                snapshot: self.snapshot(),
                started: true,
                escalation: None,
                deadline_exhausted: false,
            };
        }

        let previous_phase = self.phase;
        let escalation = if matches!(
            self.phase,
            ShutdownPhase::Draining | ShutdownPhase::RequestGrace
        ) {
            self.set_phase(ShutdownPhase::ForceCancel, now);
            Some(ShutdownEscalationReason::CriticalTaskFault)
        } else {
            None
        };
        LifecycleTransition {
            previous_phase,
            snapshot: self.snapshot(),
            started: false,
            escalation,
            deadline_exhausted: false,
        }
    }

    pub(super) fn advance(
        &mut self,
        requested: ShutdownPhase,
        now: Instant,
    ) -> Result<LifecycleTransition, InvalidShutdownPhaseTransition> {
        if self.cause.is_none() {
            return Err(InvalidShutdownPhaseTransition {
                current: self.phase,
                requested,
            });
        }
        if self
            .deadlines
            .is_some_and(|deadlines| deadlines.global_expired(now))
        {
            return Ok(self.expire_global_deadline());
        }
        if !can_advance(self.phase, requested) {
            return Err(InvalidShutdownPhaseTransition {
                current: self.phase,
                requested,
            });
        }

        let previous_phase = self.phase;
        self.set_phase(requested, now);
        Ok(LifecycleTransition {
            previous_phase,
            snapshot: self.snapshot(),
            started: false,
            escalation: None,
            deadline_exhausted: false,
        })
    }

    pub(super) fn advance_for_elapsed_deadline(&mut self, now: Instant) -> LifecycleTransition {
        let Some(deadlines) = self.deadlines else {
            return LifecycleTransition::unchanged(self.snapshot());
        };
        if deadlines.global_expired(now) {
            return self.expire_global_deadline();
        }

        let previous_phase = self.phase;
        let escalation = match self.phase {
            ShutdownPhase::RequestGrace if deadlines.request_grace_expired(now) => {
                self.set_phase(ShutdownPhase::ForceCancel, now);
                Some(ShutdownEscalationReason::RequestGraceExpired)
            }
            ShutdownPhase::ForceCancel if deadlines.force_cancel_expired(now) => {
                self.set_phase(ShutdownPhase::PersistenceDrain, now);
                Some(ShutdownEscalationReason::ForceCancelGraceExpired)
            }
            _ => None,
        };
        LifecycleTransition {
            previous_phase,
            snapshot: self.snapshot(),
            started: false,
            escalation,
            deadline_exhausted: false,
        }
    }

    pub(super) fn remaining_budget(&self, now: Instant) -> Option<Duration> {
        self.deadlines.map(|deadlines| deadlines.remaining(now))
    }

    pub(super) fn clamp_deadline(&self, component_deadline: Instant) -> Instant {
        self.deadlines.map_or(component_deadline, |deadlines| {
            deadlines.clamp(component_deadline)
        })
    }

    fn start(&mut self, cause: ShutdownCause, now: Instant) {
        self.cause = Some(cause);
        self.process_exit_code = Some(cause.process_exit_code());
        self.deadlines = Some(ShutdownDeadlines::start(&self.config, now));
    }

    fn set_phase(&mut self, phase: ShutdownPhase, now: Instant) {
        self.phase = phase;
        if let Some(deadlines) = &mut self.deadlines {
            match phase {
                ShutdownPhase::RequestGrace => {
                    deadlines.start_request_grace(&self.config, now);
                }
                ShutdownPhase::ForceCancel => {
                    deadlines.start_force_cancel(&self.config, now);
                }
                _ => {}
            }
        }
        if phase == ShutdownPhase::ForceCancel {
            self.requests.force_cancel();
        }
    }

    fn expire_global_deadline(&mut self) -> LifecycleTransition {
        let previous_phase = self.phase;
        self.phase = ShutdownPhase::Exit;
        self.requests.force_cancel();
        let deadline_exhausted = !self.deadline_exhaustion_recorded;
        self.deadline_exhaustion_recorded = true;
        LifecycleTransition {
            previous_phase,
            snapshot: self.snapshot(),
            started: false,
            escalation: deadline_exhausted
                .then_some(ShutdownEscalationReason::GlobalDeadlineExpired),
            deadline_exhausted,
        }
    }
}

fn can_advance(current: ShutdownPhase, requested: ShutdownPhase) -> bool {
    matches!(
        (current, requested),
        (ShutdownPhase::Draining, ShutdownPhase::RequestGrace)
            | (ShutdownPhase::Draining, ShutdownPhase::ForceCancel)
            | (ShutdownPhase::RequestGrace, ShutdownPhase::ForceCancel)
            | (ShutdownPhase::RequestGrace, ShutdownPhase::PersistenceDrain)
            | (ShutdownPhase::ForceCancel, ShutdownPhase::PersistenceDrain)
            | (
                ShutdownPhase::PersistenceDrain,
                ShutdownPhase::WorkerDependencyStop
            )
            | (ShutdownPhase::WorkerDependencyStop, ShutdownPhase::Exit)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::lifecycle::{CriticalTaskFault, TaskFailureCategory, TaskId};

    fn config() -> ShutdownConfig {
        ShutdownConfig {
            request_grace_seconds: 5,
            force_cancel_grace_seconds: 3,
            total_timeout_seconds: 30,
        }
    }

    fn critical_cause() -> ShutdownCause {
        ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        })
    }

    #[test]
    fn phase_names_and_order_are_stable() {
        assert_eq!(
            ShutdownPhase::ORDERED.map(ShutdownPhase::as_str),
            [
                "RUNNING",
                "DRAINING",
                "REQUEST_GRACE",
                "FORCE_CANCEL",
                "PERSISTENCE_DRAIN",
                "WORKER_DEPENDENCY_STOP",
                "EXIT",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn external_first_then_critical_escalates_without_reclassifying_or_resetting_deadlines() {
        let origin = Instant::now();
        let mut state = LifecycleState::new(config());
        let first = state.accept_cause(ShutdownCause::ExternalSignal, origin);
        assert!(first.started);
        assert_eq!(first.snapshot.phase, ShutdownPhase::Draining);
        assert_eq!(first.snapshot.process_exit_code, Some(0));
        assert_eq!(
            first.snapshot.global_deadline,
            Some(origin + Duration::from_secs(30))
        );

        state
            .advance(ShutdownPhase::RequestGrace, origin + Duration::from_secs(1))
            .unwrap();
        let escalated = state.accept_cause(critical_cause(), origin + Duration::from_secs(2));
        assert_eq!(
            escalated.snapshot.cause,
            Some(ShutdownCause::ExternalSignal)
        );
        assert_eq!(escalated.snapshot.process_exit_code, Some(0));
        assert_eq!(escalated.snapshot.phase, ShutdownPhase::ForceCancel);
        assert_eq!(
            escalated.escalation,
            Some(ShutdownEscalationReason::CriticalTaskFault)
        );
        assert_eq!(
            escalated.snapshot.global_deadline,
            Some(origin + Duration::from_secs(30))
        );
        assert_eq!(
            escalated.snapshot.request_grace_deadline,
            Some(origin + Duration::from_secs(6))
        );
        assert_eq!(
            escalated.snapshot.force_cancel_deadline,
            Some(origin + Duration::from_secs(5))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn critical_first_skips_request_grace_and_external_signal_does_not_reclassify() {
        let origin = Instant::now();
        let mut state = LifecycleState::new(config());
        let first = state.accept_cause(critical_cause(), origin);
        assert_eq!(first.snapshot.phase, ShutdownPhase::ForceCancel);
        assert_eq!(first.snapshot.cause, Some(critical_cause()));
        assert_eq!(first.snapshot.process_exit_code, Some(1));
        assert_eq!(first.snapshot.request_grace_deadline, None);

        let signal = state.accept_cause(
            ShutdownCause::ExternalSignal,
            origin + Duration::from_secs(1),
        );
        assert_eq!(signal.snapshot.cause, Some(critical_cause()));
        assert_eq!(signal.snapshot.process_exit_code, Some(1));
        assert_eq!(signal.snapshot.external_signal_count, 1);
        assert_eq!(
            signal.escalation,
            Some(ShutdownEscalationReason::RepeatedExternalSignal)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn double_and_triple_external_signal_escalate_and_audit_only_once() {
        let origin = Instant::now();
        let mut state = LifecycleState::new(config());
        state.accept_cause(ShutdownCause::ExternalSignal, origin);
        state
            .advance(ShutdownPhase::RequestGrace, origin + Duration::from_secs(1))
            .unwrap();

        let second = state.accept_cause(
            ShutdownCause::ExternalSignal,
            origin + Duration::from_secs(2),
        );
        assert_eq!(second.snapshot.phase, ShutdownPhase::ForceCancel);
        assert_eq!(second.snapshot.external_signal_count, 2);
        assert_eq!(
            second.escalation,
            Some(ShutdownEscalationReason::RepeatedExternalSignal)
        );

        let third = state.accept_cause(
            ShutdownCause::ExternalSignal,
            origin + Duration::from_secs(3),
        );
        assert_eq!(third.snapshot.phase, ShutdownPhase::ForceCancel);
        assert_eq!(third.snapshot.external_signal_count, 3);
        assert_eq!(third.escalation, None);
    }

    #[tokio::test(start_paused = true)]
    async fn elapsed_phase_deadlines_advance_without_extending_global_budget() {
        let origin = Instant::now();
        let mut state = LifecycleState::new(config());
        state.accept_cause(ShutdownCause::ExternalSignal, origin);
        state
            .advance(ShutdownPhase::RequestGrace, origin + Duration::from_secs(1))
            .unwrap();

        let force = state.advance_for_elapsed_deadline(origin + Duration::from_secs(6));
        assert_eq!(force.snapshot.phase, ShutdownPhase::ForceCancel);
        assert_eq!(
            force.escalation,
            Some(ShutdownEscalationReason::RequestGraceExpired)
        );
        assert_eq!(
            force.snapshot.force_cancel_deadline,
            Some(origin + Duration::from_secs(9))
        );

        let persistence = state.advance_for_elapsed_deadline(origin + Duration::from_secs(9));
        assert_eq!(persistence.snapshot.phase, ShutdownPhase::PersistenceDrain);
        assert_eq!(
            persistence.escalation,
            Some(ShutdownEscalationReason::ForceCancelGraceExpired)
        );
        assert_eq!(
            state.remaining_budget(origin + Duration::from_secs(9)),
            Some(Duration::from_secs(21))
        );

        let exit = state.advance_for_elapsed_deadline(origin + Duration::from_secs(30));
        assert_eq!(exit.snapshot.phase, ShutdownPhase::Exit);
        assert!(exit.deadline_exhausted);
        let repeated = state.advance_for_elapsed_deadline(origin + Duration::from_secs(31));
        assert!(!repeated.deadline_exhausted);
        assert_eq!(repeated.escalation, None);
    }

    #[test]
    fn invalid_phase_regression_and_pre_shutdown_advance_fail_closed() {
        let origin = Instant::now();
        let mut state = LifecycleState::new(config());
        assert_eq!(
            state
                .advance(ShutdownPhase::RequestGrace, origin)
                .unwrap_err(),
            InvalidShutdownPhaseTransition {
                current: ShutdownPhase::Running,
                requested: ShutdownPhase::RequestGrace,
            }
        );
        state.accept_cause(ShutdownCause::ExternalSignal, origin);
        state.advance(ShutdownPhase::RequestGrace, origin).unwrap();
        assert_eq!(
            state.advance(ShutdownPhase::Draining, origin).unwrap_err(),
            InvalidShutdownPhaseTransition {
                current: ShutdownPhase::RequestGrace,
                requested: ShutdownPhase::Draining,
            }
        );
    }

    #[test]
    fn component_deadline_clamp_and_snapshot_remaining_use_the_frozen_global_deadline() {
        let origin = Instant::now();
        let mut state = LifecycleState::new(config());
        state.accept_cause(ShutdownCause::ExternalSignal, origin);
        assert_eq!(
            state.clamp_deadline(origin + Duration::from_secs(40)),
            origin + Duration::from_secs(30)
        );
        assert_eq!(
            state.clamp_deadline(origin + Duration::from_secs(20)),
            origin + Duration::from_secs(20)
        );
        assert_eq!(
            state
                .snapshot()
                .remaining_budget(origin + Duration::from_secs(12)),
            Some(Duration::from_secs(18))
        );
        assert_eq!(
            state
                .snapshot()
                .clamp_deadline(origin + Duration::from_secs(40)),
            origin + Duration::from_secs(30)
        );
    }
}
