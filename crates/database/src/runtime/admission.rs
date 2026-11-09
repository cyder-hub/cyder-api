use std::{
    fmt,
    sync::{Arc, atomic::Ordering},
};

use tokio::sync::OwnedSemaphorePermit;

use crate::error::PersistenceError;

use super::{DatabaseRuntime, DatabaseRuntimeInner, RUNTIME_OPEN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseWorkload {
    Foreground,
    Background,
}

impl fmt::Display for DatabaseWorkload {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Foreground => "foreground",
            Self::Background => "background",
        })
    }
}

struct WaiterGuard {
    inner: Arc<DatabaseRuntimeInner>,
    workload: DatabaseWorkload,
    _permit: OwnedSemaphorePermit,
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        self.inner.waiting.fetch_sub(1, Ordering::AcqRel);
        if self.workload == DatabaseWorkload::Foreground {
            self.inner.waiting_foreground.fetch_sub(1, Ordering::AcqRel);
        }
        self.inner.admission_notify.notify_waiters();
    }
}

pub(super) struct AdmissionPermit {
    inner: Arc<DatabaseRuntimeInner>,
    _capacity: Option<OwnedSemaphorePermit>,
    _background: Option<OwnedSemaphorePermit>,
    _write: Option<OwnedSemaphorePermit>,
}

impl Drop for AdmissionPermit {
    fn drop(&mut self) {
        drop(self._write.take());
        drop(self._capacity.take());
        drop(self._background.take());
        self.inner.admission_notify.notify_waiters();
    }
}

pub(super) struct ActiveOperationGuard {
    inner: Arc<DatabaseRuntimeInner>,
    _admission: AdmissionPermit,
}

impl ActiveOperationGuard {
    pub(super) fn try_new(
        inner: Arc<DatabaseRuntimeInner>,
        admission: AdmissionPermit,
    ) -> Result<Self, AdmissionPermit> {
        let lifecycle = inner
            .operation_lifecycle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if inner.state.load(Ordering::Acquire) != RUNTIME_OPEN {
            return Err(admission);
        }
        inner.active.fetch_add(1, Ordering::AcqRel);
        drop(lifecycle);
        Ok(Self {
            inner,
            _admission: admission,
        })
    }
}

impl Drop for ActiveOperationGuard {
    fn drop(&mut self) {
        self.inner.active.fetch_sub(1, Ordering::AcqRel);
        self.inner.state_notify.notify_waiters();
        self.inner.admission_notify.notify_waiters();
    }
}

impl DatabaseRuntime {
    /// Maximum number of database background operations admitted at once.
    ///
    /// This is a stable scheduling fact for bounded background dispatchers; it
    /// deliberately does not expose the pool or its live permits.
    pub fn background_capacity(&self) -> usize {
        self.inner.background_limit
    }

    pub(super) async fn admit(
        &self,
        workload: DatabaseWorkload,
        write: bool,
    ) -> Result<AdmissionPermit, PersistenceError> {
        let read_scope = super::query_read::QueryReadScope::current(self, workload);
        if let Some(scope) = &read_scope {
            scope.check(self)?;
        }
        if self.inner.state.load(Ordering::Acquire) != RUNTIME_OPEN {
            return Err(PersistenceError::ShuttingDown);
        }
        if let Some(permit) = self.try_start(workload, write) {
            return Ok(permit);
        }

        let waiter_permit = Arc::clone(&self.inner.waiters)
            .try_acquire_owned()
            .map_err(|_| {
                self.inner
                    .telemetry
                    .record_queue_rejected(self.backend(), workload);
                PersistenceError::QueueFull { workload }
            })?;
        self.inner.waiting.fetch_add(1, Ordering::AcqRel);
        if workload == DatabaseWorkload::Foreground {
            self.inner.waiting_foreground.fetch_add(1, Ordering::AcqRel);
        }
        let waiter = WaiterGuard {
            inner: Arc::clone(&self.inner),
            workload,
            _permit: waiter_permit,
        };

        let wait = async {
            loop {
                let notified = self.inner.admission_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.inner.state.load(Ordering::Acquire) != RUNTIME_OPEN {
                    return Err(PersistenceError::ShuttingDown);
                }
                if let Some(permit) = self.try_start(workload, write) {
                    return Ok(permit);
                }
                notified.await;
            }
        };
        let result = if let Some(scope) = read_scope {
            tokio::select! {
                biased;
                ()=scope.cancelled()=>Ok(Err(PersistenceError::OperationDeadlineExceeded{backend:self.backend(),workload})),
                result=tokio::time::timeout_at(scope.deadline(),wait)=>result,
            }
        } else {
            tokio::time::timeout(self.inner.queue_wait_timeout, wait).await
        };
        drop(waiter);
        match result {
            Ok(result) => result,
            Err(_) => {
                self.inner
                    .telemetry
                    .record_acquire_timeout(self.backend(), workload);
                Err(PersistenceError::AcquireTimeout { workload })
            }
        }
    }

    fn try_start(&self, workload: DatabaseWorkload, write: bool) -> Option<AdmissionPermit> {
        if self.inner.state.load(Ordering::Acquire) != RUNTIME_OPEN {
            return None;
        }
        let background = if workload == DatabaseWorkload::Background {
            if self.inner.waiting_foreground.load(Ordering::Acquire) > 0 {
                return None;
            }
            let permit = Arc::clone(&self.inner.background_capacity)
                .try_acquire_owned()
                .ok()?;
            if self.inner.waiting_foreground.load(Ordering::Acquire) > 0 {
                drop(permit);
                return None;
            }
            Some(permit)
        } else {
            None
        };
        let write = if write && self.backend() == super::DatabaseBackendKind::Sqlite {
            Some(
                Arc::clone(&self.inner.sqlite_write)
                    .try_acquire_owned()
                    .ok()?,
            )
        } else {
            None
        };
        let capacity = match Arc::clone(&self.inner.capacity).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                drop(background);
                return None;
            }
        };
        if workload == DatabaseWorkload::Background
            && self.inner.waiting_foreground.load(Ordering::Acquire) > 0
        {
            drop(capacity);
            drop(background);
            drop(write);
            self.inner.admission_notify.notify_waiters();
            return None;
        }
        Some(AdmissionPermit {
            inner: Arc::clone(&self.inner),
            _capacity: Some(capacity),
            _background: background,
            _write: write,
        })
    }
}
