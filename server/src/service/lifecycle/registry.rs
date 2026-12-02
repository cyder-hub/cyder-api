use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
#[cfg(test)]
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::supervision::SupervisedTaskHandle;

enum WorkerHandle {
    #[cfg(test)]
    Legacy(tokio::task::JoinHandle<()>),
    Supervised(SupervisedTaskHandle),
}

pub(super) struct WorkerRegistry {
    cancellation: CancellationToken,
    handles: Mutex<Vec<WorkerHandle>>,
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

    #[cfg(test)]
    pub(super) fn push(&self, handle: tokio::task::JoinHandle<()>) {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .push(WorkerHandle::Legacy(handle));
    }

    pub(super) fn push_supervised(&self, handle: SupervisedTaskHandle) {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .push(WorkerHandle::Supervised(handle));
    }

    pub(super) fn request_stop(&self) {
        self.cancellation.cancel();
    }

    #[cfg(test)]
    pub(super) async fn stop_and_join(&self, overdue_after: Duration) -> WorkerDrainReport {
        self.stop_and_join_until(tokio::time::Instant::now() + overdue_after)
            .await
    }

    pub(super) async fn stop_and_join_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> WorkerDrainReport {
        self.request_stop();
        let handles = std::mem::take(
            &mut *self
                .handles
                .lock()
                .expect("persistence worker handle mutex should not be poisoned"),
        );
        if handles.is_empty() {
            return WorkerDrainReport {
                completed: true,
                ..WorkerDrainReport::default()
            };
        }
        let task_count = handles.len();
        let mut report = WorkerDrainReport::default();
        let mut retained = Vec::new();
        let mut handles = handles.into_iter();
        while let Some(mut handle) = handles.next() {
            let mut join = Box::pin(join_worker(&mut handle));
            if tokio::time::timeout_at(deadline, &mut join).await.is_ok() {
                report.completed_count = report.completed_count.saturating_add(1);
                continue;
            }
            drop(join);
            abort_worker(&handle);
            report.aborted = report.aborted.saturating_add(1);
            report.unfinished = report.unfinished.saturating_add(1);
            retained.push(handle);
            for remaining in handles {
                abort_worker(&remaining);
                report.aborted = report.aborted.saturating_add(1);
                report.unfinished = report.unfinished.saturating_add(1);
                retained.push(remaining);
            }
            report.timed_out = true;
            crate::warn_event!(
                "persistence.worker_drain_overdue",
                worker_count = task_count,
                unfinished = report.unfinished,
            );
            break;
        }
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .extend(retained);
        report.completed = !report.timed_out && report.completed_count == task_count;
        report
    }

    #[cfg(test)]
    pub(super) fn handle_count(&self) -> usize {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .len()
    }
}

async fn join_worker(handle: &mut WorkerHandle) {
    match handle {
        #[cfg(test)]
        WorkerHandle::Legacy(handle) => {
            if let Err(_error) = (&mut *handle).await {
                crate::error_event!("persistence.worker_join_failed",);
            }
        }
        WorkerHandle::Supervised(handle) => handle.join_mut().await,
    }
}

fn abort_worker(handle: &WorkerHandle) {
    match handle {
        #[cfg(test)]
        WorkerHandle::Legacy(handle) => handle.abort(),
        WorkerHandle::Supervised(handle) => handle.abort(),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct WorkerDrainReport {
    pub(super) completed: bool,
    pub(super) timed_out: bool,
    pub(super) completed_count: usize,
    pub(super) aborted: usize,
    pub(super) unfinished: usize,
}
