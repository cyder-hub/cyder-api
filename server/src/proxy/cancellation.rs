#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(test)]
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::proxy::runtime::transport::{
    lifecycle::{
        ProxyTerminationCause, ProxyTerminationCoordinator, cancellation_termination_cause,
    },
    timing::TransportTimingState,
};
use crate::service::lifecycle::{
    DispatchPermissionError, ProxyRequestGuard, RequestCancellation, RequestCancellationCause,
    RequestDispatchPermission,
};

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
    request_context::RequestId,
};

#[derive(Clone, Debug)]
pub(crate) struct ProxyCancellationContext {
    request_cancellation: RequestCancellation,
    request_guard: Option<ProxyRequestGuard>,
    reason: Arc<Mutex<Option<String>>>,
    stage: Arc<Mutex<ExecutionStage>>,
    coordinator: ProxyTerminationCoordinator,
    timing: TransportTimingState,
    total_deadline: Arc<Mutex<Option<Instant>>>,
    #[cfg(test)]
    dispatch_permission_test_hook: Option<DispatchPermissionTestHook>,
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct DispatchPermissionTestHook {
    reached: Arc<AtomicBool>,
    reached_notify: Arc<Notify>,
    released: Arc<AtomicBool>,
    released_notify: Arc<Notify>,
}

#[cfg(test)]
impl DispatchPermissionTestHook {
    pub(crate) async fn wait_until_reached(&self) {
        while !self.reached.load(Ordering::Acquire) {
            self.reached_notify.notified().await;
        }
    }

    pub(crate) fn release(&self) {
        self.released.store(true, Ordering::Release);
        self.released_notify.notify_one();
    }

    async fn pause(&self) {
        self.reached.store(true, Ordering::Release);
        self.reached_notify.notify_one();
        while !self.released.load(Ordering::Acquire) {
            self.released_notify.notified().await;
        }
    }
}

impl ProxyCancellationContext {
    pub(crate) fn new() -> Self {
        Self::from_request_cancellation(RequestCancellation::new())
    }

    pub(crate) fn from_request_cancellation(request_cancellation: RequestCancellation) -> Self {
        let coordinator =
            ProxyTerminationCoordinator::with_request_cancellation(request_cancellation.clone());
        Self {
            request_cancellation,
            request_guard: None,
            reason: Arc::new(Mutex::new(None)),
            stage: Arc::new(Mutex::new(ExecutionStage::Receive)),
            coordinator,
            timing: TransportTimingState::default(),
            total_deadline: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            dispatch_permission_test_hook: None,
        }
    }

    pub(crate) fn from_request_guard(request_guard: ProxyRequestGuard) -> Self {
        Self::from_request_cancellation(request_guard.cancellation())
            .with_request_guard(request_guard)
    }

    pub(crate) fn with_request_guard(mut self, request_guard: ProxyRequestGuard) -> Self {
        self.request_guard = Some(request_guard);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_dispatch_permission_test_hook(
        mut self,
        hook: DispatchPermissionTestHook,
    ) -> Self {
        self.dispatch_permission_test_hook = Some(hook);
        self
    }

    #[cfg(test)]
    pub(crate) async fn pause_before_dispatch_permission_for_test(&self) {
        if let Some(hook) = &self.dispatch_permission_test_hook {
            hook.pause().await;
        }
    }

    pub(crate) fn acquire_dispatch_permission(
        &self,
    ) -> Result<RequestDispatchPermission, DispatchPermissionError> {
        self.request_guard
            .as_ref()
            .ok_or(DispatchPermissionError::LifecycleUnavailable)?
            .acquire_dispatch_permission()
    }

    pub(super) fn cancel_now(&self, reason: impl Into<String>) {
        let reason = reason.into();
        let mut guard = self
            .reason
            .lock()
            .expect("cancellation reason lock poisoned");
        if guard.is_none() {
            *guard = Some(reason.clone());
        }
        drop(guard);
        self.coordinator
            .try_terminate(ProxyTerminationCause::ClientCancelled);
    }

    pub(crate) fn coordinator(&self) -> ProxyTerminationCoordinator {
        self.coordinator.clone()
    }

    pub(crate) fn set_stage(&self, stage: ExecutionStage) {
        *self.stage.lock().expect("execution stage lock poisoned") = stage;
    }

    pub(crate) fn current_stage(&self) -> ExecutionStage {
        *self.stage.lock().expect("execution stage lock poisoned")
    }

    pub(crate) fn timing(&self) -> TransportTimingState {
        self.timing.clone()
    }

    pub(crate) fn set_timing_origin(&self, origin: std::time::Instant) -> bool {
        self.timing.set_request_origin(origin)
    }

    pub(crate) fn set_total_deadline(&self, deadline: Instant) -> bool {
        let mut guard = self
            .total_deadline
            .lock()
            .expect("total deadline lock poisoned");
        if guard.is_some() {
            return false;
        }
        *guard = Some(deadline);
        true
    }

    pub(crate) fn total_deadline(&self) -> Option<Instant> {
        *self
            .total_deadline
            .lock()
            .expect("total deadline lock poisoned")
    }

    pub(crate) fn try_terminate_error(&self, error: &ProxyError) -> bool {
        self.coordinator.try_terminate_error(error)
    }

    pub(super) async fn cancellation_error(
        &self,
        stage: ExecutionStage,
        response_visibility: ResponseVisibility,
    ) -> ProxyError {
        self.cancellation_error_now(stage, response_visibility)
    }

    pub(super) fn cancellation_error_now(
        &self,
        stage: ExecutionStage,
        response_visibility: ResponseVisibility,
    ) -> ProxyError {
        match self.cancellation_cause() {
            Some(RequestCancellationCause::GatewayShutdown) => {
                self.coordinator
                    .try_terminate(ProxyTerminationCause::GatewayShutdown);
                ProxyError::gateway_shutdown(stage, response_visibility)
            }
            Some(RequestCancellationCause::ClientDisconnected) | None => {
                self.coordinator
                    .try_terminate(ProxyTerminationCause::ClientCancelled);
                let reason = self
                    .reason
                    .lock()
                    .expect("cancellation reason lock poisoned")
                    .clone()
                    .unwrap_or_else(|| {
                        "Client disconnected before proxy request completed.".to_string()
                    });
                ProxyError::gateway(
                    ProxyErrorCode::ClientCancelledError,
                    stage,
                    response_visibility,
                    None,
                    reason,
                )
            }
        }
    }

    pub(super) async fn cancelled(&self) -> RequestCancellationCause {
        let cause = if let Some(request_guard) = &self.request_guard {
            let lifecycle_cancellation = request_guard.cancellation();
            tokio::select! {
                biased;
                cause = self.request_cancellation.cancelled() => cause,
                cause = lifecycle_cancellation.cancelled() => cause,
            }
        } else {
            self.request_cancellation.cancelled().await
        };
        self.coordinator
            .try_terminate(cancellation_termination_cause(cause));
        cause
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.cancellation_cause().is_some()
    }

    pub(crate) fn cancellation_cause(&self) -> Option<RequestCancellationCause> {
        self.request_cancellation.cause().or_else(|| {
            self.request_guard
                .as_ref()
                .and_then(|request_guard| request_guard.cancellation().cause())
        })
    }
}

pub(super) struct CancellationDropGuard {
    cancellation: ProxyCancellationContext,
    request_id: RequestId,
    log_id: i64,
    response_visibility: ResponseVisibilityTracker,
    stage: ExecutionStage,
    reason: String,
    armed: bool,
}

impl CancellationDropGuard {
    pub(super) fn new(
        cancellation: ProxyCancellationContext,
        request_id: RequestId,
        log_id: i64,
        response_visibility: ResponseVisibilityTracker,
        stage: ExecutionStage,
        reason: impl Into<String>,
    ) -> Self {
        cancellation.set_stage(stage);
        Self {
            cancellation,
            request_id,
            log_id,
            response_visibility,
            stage,
            reason: reason.into(),
            armed: true,
        }
    }

    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }

    pub(super) fn set_stage(&mut self, stage: ExecutionStage) {
        self.stage = stage;
        self.cancellation.set_stage(stage);
    }

    fn phase(&self) -> &'static str {
        match self.stage {
            ExecutionStage::Connect => "upstream_request",
            ExecutionStage::UpstreamResponse => "upstream_response",
            stage => stage.as_str(),
        }
    }

    #[cfg(test)]
    fn error_fact(&self) -> ProxyError {
        match self.cancellation.cancellation_cause() {
            Some(RequestCancellationCause::GatewayShutdown) => {
                ProxyError::gateway_shutdown(self.stage, self.response_visibility.current())
            }
            Some(RequestCancellationCause::ClientDisconnected) | None => ProxyError::gateway(
                ProxyErrorCode::ClientCancelledError,
                self.stage,
                self.response_visibility.current(),
                None,
                self.reason.clone(),
            ),
        }
    }
}

impl Drop for CancellationDropGuard {
    fn drop(&mut self) {
        if self.armed {
            self.cancellation.cancel_now(self.reason.clone());
            if self.cancellation.cancellation_cause().is_none() {
                return;
            }
            let error = self
                .cancellation
                .cancellation_error_now(self.stage, self.response_visibility.current());
            if error.code() == ProxyErrorCode::GatewayShutdownError {
                crate::debug_event!(
                    "proxy.gateway_shutdown_observed",
                    phase = self.phase(),
                    error_code = error.code().as_str(),
                    stage = error.stage().as_str(),
                    response_visibility = error.response_visibility().as_str(),
                );
            } else {
                crate::debug_event!(
                    "proxy.client_disconnect_detected",
                    request_id = &self.request_id,
                    log_id = self.log_id,
                    phase = self.phase(),
                    error_code = error.code().as_str(),
                    stage = error.stage().as_str(),
                    response_visibility = error.response_visibility().as_str(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CancellationDropGuard, ProxyCancellationContext};
    use crate::proxy::{
        ExecutionStage, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
        TimeoutPhase, runtime::transport::lifecycle::ProxyTerminationCause,
    };
    use crate::{
        config::ShutdownConfig,
        service::lifecycle::{
            AppLifecycle, CriticalTaskFault, RequestCancellation, RequestCancellationCause,
            ShutdownCause, TaskFailureCategory, TaskId, WorkerPolicy,
        },
    };

    #[tokio::test]
    async fn cancellation_context_returns_client_cancelled_error() {
        let cancellation = ProxyCancellationContext::new();
        cancellation.cancel_now("client closed socket");

        let error = cancellation
            .cancellation_error(ExecutionStage::Connect, ResponseVisibility::NotVisible)
            .await;
        assert_eq!(error.code(), ProxyErrorCode::ClientCancelledError);
        assert_eq!(error.status_code().as_u16(), 499);
        assert_eq!(error.stage(), ExecutionStage::Connect);
        assert_eq!(error.operator_message(), "client closed socket");
    }

    #[tokio::test]
    async fn injected_client_context_also_observes_its_lifecycle_guard() {
        let lifecycle = std::sync::Arc::new(AppLifecycle::new(
            WorkerPolicy::default(),
            ShutdownConfig::default(),
        ));
        let guard = lifecycle
            .register_proxy_request()
            .expect("running lifecycle should register a request");
        let cancellation = ProxyCancellationContext::new().with_request_guard(guard);

        lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        }));

        assert_eq!(
            cancellation.cancelled().await,
            RequestCancellationCause::GatewayShutdown
        );
        assert_eq!(
            cancellation
                .cancellation_error_now(
                    ExecutionStage::UpstreamResponse,
                    ResponseVisibility::NotVisible,
                )
                .code(),
            ProxyErrorCode::GatewayShutdownError
        );
        assert_eq!(
            cancellation.coordinator().terminal(),
            Some(ProxyTerminationCause::GatewayShutdown)
        );
    }

    #[test]
    fn typed_terminal_matrix_is_first_writer_wins() {
        let client_request = RequestCancellation::new();
        let client = ProxyCancellationContext::from_request_cancellation(client_request.clone());
        client.cancel_now("client won the terminal race");
        assert!(!client_request.cancel_gateway());
        assert_eq!(
            client.cancellation_cause(),
            Some(RequestCancellationCause::ClientDisconnected)
        );
        assert_eq!(
            client.coordinator().terminal(),
            Some(ProxyTerminationCause::ClientCancelled)
        );

        let gateway_request = RequestCancellation::new();
        let gateway = ProxyCancellationContext::from_request_cancellation(gateway_request.clone());
        assert!(gateway_request.cancel_gateway());
        gateway.cancel_now("late downstream drop must not become client cancellation");
        let gateway_error =
            gateway.cancellation_error_now(ExecutionStage::Connect, ResponseVisibility::NotVisible);
        assert_eq!(gateway_error.code(), ProxyErrorCode::GatewayShutdownError);
        assert_eq!(gateway_error.status_code().as_u16(), 503);
        assert_eq!(
            gateway_error.operator_message(),
            "The gateway is shutting down."
        );
        assert_eq!(
            gateway.cancellation_cause(),
            Some(RequestCancellationCause::GatewayShutdown)
        );
        assert_eq!(
            gateway.coordinator().terminal(),
            Some(ProxyTerminationCause::GatewayShutdown)
        );

        let timeout_request = RequestCancellation::new();
        let timeout = ProxyCancellationContext::from_request_cancellation(timeout_request.clone());
        assert!(
            timeout
                .coordinator()
                .try_terminate(ProxyTerminationCause::Timeout {
                    phase: TimeoutPhase::Total,
                })
        );
        assert!(!timeout_request.cancel_gateway());
        assert_eq!(
            timeout.coordinator().terminal(),
            Some(ProxyTerminationCause::Timeout {
                phase: TimeoutPhase::Total,
            })
        );

        let success_request = RequestCancellation::new();
        let success = ProxyCancellationContext::from_request_cancellation(success_request.clone());
        assert!(
            success
                .coordinator()
                .try_terminate(ProxyTerminationCause::Success)
        );
        assert!(!success_request.cancel_gateway());
        assert_eq!(
            success.coordinator().terminal(),
            Some(ProxyTerminationCause::Success)
        );
    }

    #[tokio::test]
    async fn cancellation_drop_guard_cancels_when_armed() {
        let cancellation = ProxyCancellationContext::new();
        let guard = CancellationDropGuard::new(
            cancellation.clone(),
            crate::proxy::request_context::RequestId::new(),
            42,
            ResponseVisibilityTracker::new(),
            ExecutionStage::Connect,
            "request future dropped",
        );
        let fact = guard.error_fact();
        assert_eq!(fact.code(), ProxyErrorCode::ClientCancelledError);
        assert_eq!(fact.stage(), ExecutionStage::Connect);
        assert_eq!(fact.response_visibility(), ResponseVisibility::NotVisible);
        drop(guard);

        cancellation.cancelled().await;
        let error = cancellation
            .cancellation_error(ExecutionStage::Connect, ResponseVisibility::NotVisible)
            .await;
        assert_eq!(error.code(), ProxyErrorCode::ClientCancelledError);
        assert_eq!(error.operator_message(), "request future dropped");
    }

    #[test]
    fn cancellation_drop_guard_preserves_gateway_shutdown_cause() {
        let request_cancellation = RequestCancellation::new();
        let cancellation =
            ProxyCancellationContext::from_request_cancellation(request_cancellation.clone());
        assert!(request_cancellation.cancel_gateway());
        let guard = CancellationDropGuard::new(
            cancellation.clone(),
            crate::proxy::request_context::RequestId::new(),
            44,
            ResponseVisibilityTracker::new(),
            ExecutionStage::UpstreamResponse,
            "late downstream drop",
        );
        assert_eq!(
            guard.error_fact().code(),
            ProxyErrorCode::GatewayShutdownError
        );
        drop(guard);

        assert_eq!(
            cancellation.cancellation_cause(),
            Some(RequestCancellationCause::GatewayShutdown)
        );
        assert_eq!(
            cancellation.coordinator().terminal(),
            Some(ProxyTerminationCause::GatewayShutdown)
        );
    }

    #[test]
    fn cancellation_drop_guard_tracks_the_current_upstream_phase() {
        let cancellation = ProxyCancellationContext::new();
        let mut guard = CancellationDropGuard::new(
            cancellation,
            crate::proxy::request_context::RequestId::new(),
            43,
            ResponseVisibilityTracker::new(),
            ExecutionStage::Connect,
            "request future dropped",
        );

        assert_eq!(guard.error_fact().stage(), ExecutionStage::Connect);
        assert_eq!(guard.phase(), "upstream_request");
        guard.set_stage(ExecutionStage::UpstreamResponse);
        assert_eq!(guard.error_fact().stage(), ExecutionStage::UpstreamResponse);
        assert_eq!(guard.phase(), "upstream_response");
        guard.disarm();
    }
}
