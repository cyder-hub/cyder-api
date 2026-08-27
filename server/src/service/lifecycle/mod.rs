mod registry;
mod shutdown;
mod workers;

use std::sync::Arc;

use registry::WorkerRegistry;

use super::app_state::AppState;

#[derive(Debug, Clone, Copy)]
pub(crate) struct WorkerPolicy {
    pub(crate) fx_rate: bool,
    pub(crate) credit_replenishment: bool,
    pub(crate) credit_runtime: bool,
}

#[cfg(test)]
impl Default for WorkerPolicy {
    fn default() -> Self {
        Self {
            fx_rate: false,
            credit_replenishment: false,
            credit_runtime: false,
        }
    }
}

pub(crate) struct AppLifecycle {
    registry: WorkerRegistry,
    policy: WorkerPolicy,
}

impl AppLifecycle {
    pub(crate) fn new(policy: WorkerPolicy) -> Self {
        Self {
            registry: WorkerRegistry::new(),
            policy,
        }
    }

    pub(crate) fn start(self: &Arc<Self>, app_state: &Arc<AppState>) {
        workers::start(self, app_state);
    }

    pub(crate) async fn shutdown(&self, app_state: &AppState) {
        shutdown::run(app_state, &self.registry).await;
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

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;

    use tokio::sync::Semaphore;

    use super::{WorkerRegistry, shutdown::ShutdownPhase};

    #[test]
    fn shutdown_phase_order_is_stable() {
        assert_eq!(
            ShutdownPhase::ORDERED.map(ShutdownPhase::as_str),
            [
                "periodic_workers",
                "cost_analysis_rebuild",
                "request_cleanup",
                "request_artifact_reconciler",
                "request_artifact_drain",
                "request_evidence_finalization",
                "request_record_drain",
                "database_runtime",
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

        registry.stop_and_join(Duration::from_secs(1)).await;

        assert_eq!(ticks.load(Ordering::Acquire), 1);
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
}
