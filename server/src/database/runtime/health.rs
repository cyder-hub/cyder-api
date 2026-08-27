use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use crate::database::error::PersistenceError;

use super::{
    DatabaseRuntime, RUNTIME_OPEN, admission::DatabaseWorkload, backend::DatabaseBackendKind,
};

const STATUS_EVENT_INTERVAL_MS: i64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseRuntimeSnapshot {
    pub backend: DatabaseBackendKind,
    pub active: usize,
    pub waiting: usize,
    pub waiting_foreground: usize,
    pub queue_rejected: u64,
    pub acquire_timeout: u64,
    pub operation_deadline_exceeded: u64,
    pub execution_error: u64,
    pub last_success_at_ms: Option<i64>,
    pub last_error_at_ms: Option<i64>,
    pub last_recovery_at_ms: Option<i64>,
    pub shutting_down: bool,
}

pub(super) struct RuntimeTelemetry {
    queue_rejected: AtomicU64,
    acquire_timeout: AtomicU64,
    operation_deadline_exceeded: AtomicU64,
    execution_error: AtomicU64,
    last_success_at_ms: AtomicI64,
    last_error_at_ms: AtomicI64,
    last_recovery_at_ms: AtomicI64,
    degraded: AtomicBool,
    pub(super) last_status_event_at_ms: AtomicI64,
}

impl Default for RuntimeTelemetry {
    fn default() -> Self {
        Self {
            queue_rejected: AtomicU64::new(0),
            acquire_timeout: AtomicU64::new(0),
            operation_deadline_exceeded: AtomicU64::new(0),
            execution_error: AtomicU64::new(0),
            last_success_at_ms: AtomicI64::new(-1),
            last_error_at_ms: AtomicI64::new(-1),
            last_recovery_at_ms: AtomicI64::new(-1),
            degraded: AtomicBool::new(false),
            last_status_event_at_ms: AtomicI64::new(-1),
        }
    }
}

impl RuntimeTelemetry {
    pub(super) fn record_queue_rejected(
        &self,
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
    ) {
        self.queue_rejected.fetch_add(1, Ordering::Relaxed);
        self.record_error(backend, workload, "queue_full");
    }

    pub(super) fn record_acquire_timeout(
        &self,
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
    ) {
        self.acquire_timeout.fetch_add(1, Ordering::Relaxed);
        self.record_error(backend, workload, "acquire_timeout");
    }

    pub(super) fn record_deadline(&self, backend: DatabaseBackendKind, workload: DatabaseWorkload) {
        self.operation_deadline_exceeded
            .fetch_add(1, Ordering::Relaxed);
        self.record_error(backend, workload, "operation_deadline_exceeded");
    }

    pub(super) fn record_execution_error(
        &self,
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
    ) {
        self.execution_error.fetch_add(1, Ordering::Relaxed);
        self.record_error(backend, workload, "execution_error");
    }

    fn record_error(
        &self,
        backend: DatabaseBackendKind,
        workload: DatabaseWorkload,
        outcome: &'static str,
    ) {
        let now = now_ms();
        self.last_error_at_ms.store(now, Ordering::Relaxed);
        self.degraded.store(true, Ordering::Release);
        let previous = self.last_status_event_at_ms.load(Ordering::Relaxed);
        if (previous < 0 || now.saturating_sub(previous) >= STATUS_EVENT_INTERVAL_MS)
            && self
                .last_status_event_at_ms
                .compare_exchange(previous, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            crate::warn_event!(
                "database.runtime_degraded",
                backend = backend.to_string(),
                workload = workload.to_string(),
                outcome = outcome,
            );
        }
    }

    pub(super) fn record_success(&self, backend: DatabaseBackendKind, workload: DatabaseWorkload) {
        let now = now_ms();
        self.last_success_at_ms.store(now, Ordering::Relaxed);
        if self.degraded.swap(false, Ordering::AcqRel) {
            self.last_recovery_at_ms.store(now, Ordering::Relaxed);
            crate::info_event!(
                "database.runtime_recovered",
                backend = backend.to_string(),
                workload = workload.to_string(),
                outcome = "success",
            );
        }
    }
}

impl DatabaseRuntime {
    pub fn snapshot(&self) -> DatabaseRuntimeSnapshot {
        DatabaseRuntimeSnapshot {
            backend: self.backend(),
            active: self.inner.active.load(Ordering::Acquire),
            waiting: self.inner.waiting.load(Ordering::Acquire),
            waiting_foreground: self.inner.waiting_foreground.load(Ordering::Acquire),
            queue_rejected: self.inner.telemetry.queue_rejected.load(Ordering::Relaxed),
            acquire_timeout: self.inner.telemetry.acquire_timeout.load(Ordering::Relaxed),
            operation_deadline_exceeded: self
                .inner
                .telemetry
                .operation_deadline_exceeded
                .load(Ordering::Relaxed),
            execution_error: self.inner.telemetry.execution_error.load(Ordering::Relaxed),
            last_success_at_ms: optional_timestamp(&self.inner.telemetry.last_success_at_ms),
            last_error_at_ms: optional_timestamp(&self.inner.telemetry.last_error_at_ms),
            last_recovery_at_ms: optional_timestamp(&self.inner.telemetry.last_recovery_at_ms),
            shutting_down: self.inner.state.load(Ordering::Acquire) != RUNTIME_OPEN,
        }
    }

    pub async fn readiness_probe(&self) -> Result<(), PersistenceError> {
        if self.inner.state.load(Ordering::Acquire) != RUNTIME_OPEN {
            return Err(PersistenceError::ShuttingDown);
        }
        let capacity = Arc::clone(&self.inner.capacity)
            .try_acquire_owned()
            .map_err(|_| PersistenceError::ReadinessUnavailable {
                backend: self.backend(),
            })?;
        let backend = self.backend();
        let acquire = self.inner.pool.get_owned();
        let result = tokio::time::timeout(self.inner.queue_wait_timeout, acquire).await;
        drop(capacity);
        match result {
            Ok(Ok(_connection)) => {
                self.inner
                    .telemetry
                    .record_success(backend, DatabaseWorkload::Foreground);
                Ok(())
            }
            Ok(Err(error)) => {
                self.inner
                    .telemetry
                    .record_execution_error(backend, DatabaseWorkload::Foreground);
                Err(error)
            }
            Err(_) => {
                self.inner
                    .telemetry
                    .record_acquire_timeout(backend, DatabaseWorkload::Foreground);
                Err(PersistenceError::AcquireTimeout {
                    workload: DatabaseWorkload::Foreground,
                })
            }
        }
    }
}

fn optional_timestamp(value: &AtomicI64) -> Option<i64> {
    match value.load(Ordering::Relaxed) {
        value if value >= 0 => Some(value),
        _ => None,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(i64::MAX)
}
