use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio_util::sync::CancellationToken;

pub(super) struct WorkerRegistry {
    cancellation: CancellationToken,
    handles: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    started: AtomicBool,
}

impl WorkerRegistry {
    pub(super) fn new() -> Self {
        Self {
            cancellation: CancellationToken::new(),
            handles: Mutex::new(Vec::new()),
            started: AtomicBool::new(false),
        }
    }

    pub(super) fn start_once(&self) -> bool {
        self.started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    pub(super) fn push(&self, handle: tokio::task::JoinHandle<()>) {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .push(handle);
    }

    pub(super) async fn stop_and_join(&self, overdue_after: Duration) {
        self.cancellation.cancel();
        let handles = std::mem::take(
            &mut *self
                .handles
                .lock()
                .expect("persistence worker handle mutex should not be poisoned"),
        );
        if handles.is_empty() {
            return;
        }
        let task_count = handles.len();
        let join = async move {
            for handle in handles {
                if let Err(error) = handle.await {
                    crate::error_event!(
                        "persistence.worker_join_failed",
                        error = error.to_string(),
                    );
                }
            }
        };
        tokio::pin!(join);
        let overdue = tokio::time::sleep(overdue_after);
        tokio::pin!(overdue);
        tokio::select! {
            () = &mut join => {}
            () = &mut overdue => {
                crate::warn_event!(
                    "persistence.worker_drain_overdue",
                    worker_count = task_count,
                    operation_deadline_ms = overdue_after.as_millis(),
                );
                join.await;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn handle_count(&self) -> usize {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .len()
    }
}
