//! Admission and ownership for operations management during process shutdown.
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use tokio::{sync::Notify, time::Instant};
#[derive(Default)]
struct Commands {
    stopped: bool,
    active: usize,
}
#[derive(Default)]
pub(crate) struct OperationsControl {
    metrics: OnceLock<Arc<crate::service::metrics::process::ProcessMetrics>>,
    stop: Arc<AtomicBool>,
    commands: Mutex<Commands>,
    idle: Notify,
}
impl OperationsControl {
    pub(crate) fn bind_metrics(
        &self,
        metrics: Arc<crate::service::metrics::process::ProcessMetrics>,
    ) {
        let _ = self.metrics.set(metrics);
    }
    pub(crate) fn metrics(&self) -> Option<&Arc<crate::service::metrics::process::ProcessMetrics>> {
        self.metrics.get()
    }
    pub(crate) fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }
    pub(crate) fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    pub(crate) fn request_stop(&self) {
        let mut state = self
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.stopped = true;
        self.stop.store(true, Ordering::Release);
    }
    pub(crate) fn admit_command(self: &Arc<Self>) -> Option<OperationsCommandGuard> {
        let mut state = self
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if state.stopped {
            return None;
        }
        state.active = state.active.checked_add(1)?;
        Some(OperationsCommandGuard(Arc::clone(self)))
    }
    pub(crate) async fn drain_commands_until(&self, deadline: Instant) -> bool {
        loop {
            let idle = self.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            if self
                .commands
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .active
                == 0
            {
                return true;
            }
            if tokio::time::timeout_at(deadline, idle).await.is_err() {
                return false;
            }
        }
    }
}
pub(crate) struct OperationsCommandGuard(Arc<OperationsControl>);
impl Drop for OperationsCommandGuard {
    fn drop(&mut self) {
        let mut state = self
            .0
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.active = state.active.saturating_sub(1);
        if state.active == 0 {
            self.0.idle.notify_waiters();
        }
    }
}
