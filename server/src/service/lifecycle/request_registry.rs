use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio::sync::watch;

use super::{AppLifecycle, ShutdownPhase};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestCancellationCause {
    ClientDisconnected,
    GatewayShutdown,
}

#[derive(Clone, Debug)]
pub(crate) struct RequestCancellation {
    inner: Arc<RequestCancellationCell>,
}

impl RequestCancellation {
    pub(crate) fn new() -> Self {
        let (sender, _) = watch::channel(None);
        Self {
            inner: Arc::new(RequestCancellationCell {
                terminal: Mutex::new(None),
                sender,
            }),
        }
    }

    pub(crate) fn cause(&self) -> Option<RequestCancellationCause> {
        match *self
            .inner
            .terminal
            .lock()
            .expect("request termination mutex should not be poisoned")
        {
            Some(RequestTerminalClaim::Cancellation(cause)) => Some(cause),
            Some(RequestTerminalClaim::Proxy) | None => None,
        }
    }

    pub(crate) fn cancel_client(&self) -> bool {
        self.set_first(RequestCancellationCause::ClientDisconnected)
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Option<RequestCancellationCause>> {
        self.inner.sender.subscribe()
    }

    pub(crate) async fn cancelled(&self) -> RequestCancellationCause {
        let mut receiver = self.subscribe();
        loop {
            if let Some(cause) = *receiver.borrow_and_update() {
                return cause;
            }
            receiver
                .changed()
                .await
                .expect("request cancellation sender must outlive its context");
        }
    }

    pub(crate) fn cancel_gateway(&self) -> bool {
        self.set_first(RequestCancellationCause::GatewayShutdown)
    }

    pub(crate) fn claim_proxy_terminal(&self) -> bool {
        let mut selected = self
            .inner
            .terminal
            .lock()
            .expect("request termination mutex should not be poisoned");
        match *selected {
            None => {
                *selected = Some(RequestTerminalClaim::Proxy);
                true
            }
            Some(RequestTerminalClaim::Proxy) => true,
            Some(RequestTerminalClaim::Cancellation(_)) => false,
        }
    }

    fn set_first(&self, cause: RequestCancellationCause) -> bool {
        let first = {
            let mut selected = self
                .inner
                .terminal
                .lock()
                .expect("request termination mutex should not be poisoned");
            if selected.is_some() {
                false
            } else {
                *selected = Some(RequestTerminalClaim::Cancellation(cause));
                true
            }
        };
        if first {
            self.inner.sender.send_replace(Some(cause));
        }
        first
    }
}

#[derive(Debug)]
struct RequestCancellationCell {
    terminal: Mutex<Option<RequestTerminalClaim>>,
    sender: watch::Sender<Option<RequestCancellationCause>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestTerminalClaim {
    Cancellation(RequestCancellationCause),
    Proxy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProxyRequestRegistrationError {
    ShuttingDown(ShutdownPhase),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DispatchPermissionError {
    ShuttingDown(ShutdownPhase),
    AlreadyDispatched,
    RegistrationComplete,
    LifecycleUnavailable,
}

#[must_use = "dispatch permission is the one-shot proof that billable dispatch won shutdown"]
pub(crate) struct RequestDispatchPermission {
    _private: (),
}

#[derive(Clone)]
pub(crate) struct ProxyRequestGuard {
    lease: Arc<RequestRegistrationLease>,
    cancellation: RequestCancellation,
}

impl std::fmt::Debug for ProxyRequestGuard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyRequestGuard")
            .finish_non_exhaustive()
    }
}

impl ProxyRequestGuard {
    pub(super) fn new(
        lifecycle: Weak<AppLifecycle>,
        registration_id: u64,
        cancellation: RequestCancellation,
    ) -> Self {
        Self {
            lease: Arc::new(RequestRegistrationLease {
                lifecycle,
                registration_id,
                completed: AtomicBool::new(false),
            }),
            cancellation,
        }
    }

    pub(crate) fn cancellation(&self) -> RequestCancellation {
        self.cancellation.clone()
    }

    pub(crate) fn acquire_dispatch_permission(
        &self,
    ) -> Result<RequestDispatchPermission, DispatchPermissionError> {
        let lifecycle = self
            .lease
            .lifecycle
            .upgrade()
            .ok_or(DispatchPermissionError::LifecycleUnavailable)?;
        lifecycle.acquire_dispatch_permission(self.lease.registration_id)
    }

    pub(crate) fn complete(&self) {
        self.lease.complete();
    }
}

struct RequestRegistrationLease {
    lifecycle: Weak<AppLifecycle>,
    registration_id: u64,
    completed: AtomicBool,
}

impl RequestRegistrationLease {
    fn complete(&self) {
        if self.completed.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(lifecycle) = self.lifecycle.upgrade() {
            lifecycle.complete_proxy_request(self.registration_id);
        }
    }
}

impl Drop for RequestRegistrationLease {
    fn drop(&mut self) {
        self.complete();
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ProxyRequestRegistrySnapshot {
    pub(crate) active: usize,
    pub(crate) pre_dispatch: usize,
    pub(crate) dispatched: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestDispatchState {
    PreDispatch,
    Dispatched,
}

struct RequestEntry {
    cancellation: RequestCancellation,
    dispatch: RequestDispatchState,
}

pub(super) struct RequestRegistryState {
    next_registration_id: u64,
    entries: HashMap<u64, RequestEntry>,
}

impl RequestRegistryState {
    pub(super) fn new() -> Self {
        Self {
            next_registration_id: 1,
            entries: HashMap::new(),
        }
    }

    pub(super) fn register(&mut self) -> (u64, RequestCancellation) {
        let registration_id = self.next_vacant_id();
        let cancellation = RequestCancellation::new();
        let replaced = self.entries.insert(
            registration_id,
            RequestEntry {
                cancellation: cancellation.clone(),
                dispatch: RequestDispatchState::PreDispatch,
            },
        );
        debug_assert!(replaced.is_none());
        (registration_id, cancellation)
    }

    pub(super) fn complete(&mut self, registration_id: u64) -> bool {
        self.entries.remove(&registration_id).is_some() && self.entries.is_empty()
    }

    pub(super) fn grant_dispatch(
        &mut self,
        registration_id: u64,
        phase: ShutdownPhase,
    ) -> Result<RequestDispatchPermission, DispatchPermissionError> {
        if phase != ShutdownPhase::Running {
            return Err(DispatchPermissionError::ShuttingDown(phase));
        }
        let entry = self
            .entries
            .get_mut(&registration_id)
            .ok_or(DispatchPermissionError::RegistrationComplete)?;
        if entry.dispatch == RequestDispatchState::Dispatched {
            return Err(DispatchPermissionError::AlreadyDispatched);
        }
        entry.dispatch = RequestDispatchState::Dispatched;
        Ok(RequestDispatchPermission { _private: () })
    }

    pub(super) fn force_cancel(&self) {
        for entry in self.entries.values() {
            entry.cancellation.cancel_gateway();
        }
    }

    pub(super) fn snapshot(&self) -> ProxyRequestRegistrySnapshot {
        let mut snapshot = ProxyRequestRegistrySnapshot {
            active: self.entries.len(),
            ..ProxyRequestRegistrySnapshot::default()
        };
        for entry in self.entries.values() {
            match entry.dispatch {
                RequestDispatchState::PreDispatch => snapshot.pre_dispatch += 1,
                RequestDispatchState::Dispatched => snapshot.dispatched += 1,
            }
        }
        debug_assert_eq!(snapshot.active, snapshot.pre_dispatch + snapshot.dispatched);
        snapshot
    }

    fn next_vacant_id(&mut self) -> u64 {
        let start = self.next_registration_id;
        loop {
            let candidate = self.next_registration_id;
            self.next_registration_id = self.next_registration_id.wrapping_add(1).max(1);
            if !self.entries.contains_key(&candidate) {
                return candidate;
            }
            assert_ne!(
                self.next_registration_id, start,
                "proxy request registration ID space exhausted"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::Arc,
        time::Duration,
    };

    use super::*;
    use crate::{
        config::ShutdownConfig,
        service::lifecycle::{
            CriticalTaskFault, ShutdownCause, TaskFailureCategory, TaskId, WorkerPolicy,
        },
    };

    fn lifecycle() -> Arc<AppLifecycle> {
        Arc::new(AppLifecycle::new(
            WorkerPolicy::default(),
            ShutdownConfig {
                request_grace_seconds: 5,
                force_cancel_grace_seconds: 3,
                total_timeout_seconds: 30,
            },
        ))
    }

    fn critical_cause() -> ShutdownCause {
        ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        })
    }

    #[test]
    fn running_registration_and_one_shot_dispatch_keep_exact_counts() {
        let lifecycle = lifecycle();
        let first = lifecycle.register_proxy_request().unwrap();
        let second = lifecycle.register_proxy_request().unwrap();
        assert_eq!(
            lifecycle.lifecycle_snapshot().proxy_requests,
            ProxyRequestRegistrySnapshot {
                active: 2,
                pre_dispatch: 2,
                dispatched: 0,
            }
        );

        let _permission = first.acquire_dispatch_permission().unwrap();
        assert_eq!(
            lifecycle.lifecycle_snapshot().proxy_requests,
            ProxyRequestRegistrySnapshot {
                active: 2,
                pre_dispatch: 1,
                dispatched: 1,
            }
        );
        assert!(matches!(
            first.acquire_dispatch_permission(),
            Err(DispatchPermissionError::AlreadyDispatched)
        ));

        first.complete();
        first.complete();
        assert_eq!(
            lifecycle.lifecycle_snapshot().proxy_requests,
            ProxyRequestRegistrySnapshot {
                active: 1,
                pre_dispatch: 1,
                dispatched: 0,
            }
        );
        drop(second);
        assert_eq!(
            lifecycle.lifecycle_snapshot().proxy_requests,
            ProxyRequestRegistrySnapshot::default()
        );
    }

    #[test]
    fn shutdown_and_dispatch_barrier_has_exactly_two_linearized_outcomes() {
        let shutdown_first = lifecycle();
        let request = shutdown_first.register_proxy_request().unwrap();
        shutdown_first.begin_shutdown(ShutdownCause::ExternalSignal);
        assert!(matches!(
            request.acquire_dispatch_permission(),
            Err(DispatchPermissionError::ShuttingDown(
                ShutdownPhase::Draining
            ))
        ));
        assert_eq!(
            shutdown_first
                .lifecycle_snapshot()
                .proxy_requests
                .pre_dispatch,
            1
        );

        let dispatch_first = lifecycle();
        let request = dispatch_first.register_proxy_request().unwrap();
        let _permission = request.acquire_dispatch_permission().unwrap();
        dispatch_first.begin_shutdown(critical_cause());
        assert_eq!(
            dispatch_first.lifecycle_snapshot().proxy_requests,
            ProxyRequestRegistrySnapshot {
                active: 1,
                pre_dispatch: 0,
                dispatched: 1,
            }
        );
        assert_eq!(
            request.cancellation().cause(),
            Some(RequestCancellationCause::GatewayShutdown)
        );
    }

    #[test]
    fn draining_and_force_cancel_reject_new_registrations() {
        let draining = lifecycle();
        draining.begin_shutdown(ShutdownCause::ExternalSignal);
        assert!(matches!(
            draining.register_proxy_request(),
            Err(ProxyRequestRegistrationError::ShuttingDown(
                ShutdownPhase::Draining
            ))
        ));

        let forced = lifecycle();
        forced.begin_shutdown(critical_cause());
        assert!(matches!(
            forced.register_proxy_request(),
            Err(ProxyRequestRegistrationError::ShuttingDown(
                ShutdownPhase::ForceCancel
            ))
        ));
    }

    #[tokio::test]
    async fn force_broadcast_is_typed_first_writer_wins_and_wakes_waiters() {
        let lifecycle = lifecycle();
        let client_first = lifecycle.register_proxy_request().unwrap();
        let gateway_first = lifecycle.register_proxy_request().unwrap();
        let client_cancellation = client_first.cancellation();
        let gateway_cancellation = gateway_first.cancellation();
        assert!(client_cancellation.cancel_client());

        let gateway_waiter = tokio::spawn({
            let cancellation = gateway_cancellation.clone();
            async move { cancellation.cancelled().await }
        });
        lifecycle.begin_shutdown(critical_cause());

        assert_eq!(
            client_cancellation.cause(),
            Some(RequestCancellationCause::ClientDisconnected)
        );
        assert!(!client_cancellation.cancel_gateway());
        assert_eq!(
            gateway_waiter.await.unwrap(),
            RequestCancellationCause::GatewayShutdown
        );
        assert!(!gateway_cancellation.cancel_client());
    }

    #[tokio::test]
    async fn explicit_drop_clone_and_panic_completion_are_idempotent_and_notify_idle() {
        let lifecycle = lifecycle();
        let explicit = lifecycle.register_proxy_request().unwrap();
        explicit.complete();
        explicit.complete();
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);

        let normal_drop = lifecycle.register_proxy_request().unwrap();
        drop(normal_drop);
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);

        let handler_guard = lifecycle.register_proxy_request().unwrap();
        let body_guard = handler_guard.clone();
        drop(handler_guard);
        assert_eq!(
            lifecycle.lifecycle_snapshot().proxy_requests.active,
            1,
            "the body-owned clone keeps the request active"
        );
        let idle_waiter = tokio::spawn({
            let lifecycle = Arc::clone(&lifecycle);
            async move { lifecycle.wait_for_proxy_requests_idle().await }
        });
        tokio::task::yield_now().await;
        drop(body_guard);
        tokio::time::timeout(Duration::from_secs(1), idle_waiter)
            .await
            .expect("idle waiter should be notified")
            .unwrap();

        let panic_guard = lifecycle.register_proxy_request().unwrap();
        let unwind = catch_unwind(AssertUnwindSafe(move || {
            let _guard = panic_guard;
            panic!("intentional request unwind");
        }));
        assert!(unwind.is_err());
        assert_eq!(
            lifecycle.lifecycle_snapshot().proxy_requests,
            ProxyRequestRegistrySnapshot::default()
        );
    }
}
