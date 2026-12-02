//! AppState-owned encrypted User policies. No Redis data or additional worker.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::sensitive_content::{PolicyError, ProcessingError, limits::*};
use thiserror::Error;
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::service::secret_encryption::SecretEncryptionService;

mod cache;
mod policy;
mod preview;
#[cfg(test)]
mod tests;

pub(crate) use cache::PolicySnapshot;
pub(crate) use preview::SensitivePreview;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum SensitiveContentError {
    #[error(transparent)]
    Invalid(#[from] PolicyError),
    #[error(transparent)]
    Processing(#[from] ProcessingError),
    #[error("sensitive policy revision conflict")]
    RevisionConflict,
    #[error("sensitive policy is unavailable")]
    Unavailable,
    #[error("sensitive content processing is busy")]
    Busy,
    #[error("sensitive content processing was cancelled")]
    Cancelled,
    #[error("sensitive content processing failed")]
    ProcessingFailed,
}

pub(crate) struct SensitiveContentService {
    database: Arc<DatabaseRuntime>,
    secrets: Arc<SecretEncryptionService>,
    cache: Arc<cache::SnapshotCache>,
    cpu: Arc<Semaphore>,
    operations: Arc<Operations>,
    #[cfg(test)]
    fail_after_commit: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    fail_before_commit: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    after_commit_pause: std::sync::Mutex<Option<Arc<TestPause>>>,
}
struct Operations {
    active: AtomicUsize,
    idle: Notify,
    cancelled: CancellationToken,
}
struct OperationGuard(Arc<Operations>);
impl Drop for OperationGuard {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
        self.0.idle.notify_waiters();
    }
}
struct CancelOnDrop(CancellationToken);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
impl SensitiveContentService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        secrets: Arc<SecretEncryptionService>,
    ) -> Self {
        Self::with_limits(database, secrets, MAX_CACHED_USERS, MAX_SNAPSHOT_BYTES)
    }
    fn with_limits(
        database: Arc<DatabaseRuntime>,
        secrets: Arc<SecretEncryptionService>,
        max_users: usize,
        max_bytes: usize,
    ) -> Self {
        Self {
            database,
            secrets,
            cache: Arc::new(cache::SnapshotCache::new(max_users, max_bytes)),
            cpu: Arc::new(Semaphore::new(MAX_CPU_JOBS)),
            operations: Arc::new(Operations {
                active: AtomicUsize::new(0),
                idle: Notify::new(),
                cancelled: CancellationToken::new(),
            }),
            #[cfg(test)]
            fail_after_commit: false.into(),
            #[cfg(test)]
            fail_before_commit: false.into(),
            #[cfg(test)]
            after_commit_pause: std::sync::Mutex::new(None),
        }
    }
    fn ensure_open(&self) -> Result<(), SensitiveContentError> {
        if self.operations.cancelled.is_cancelled() {
            Err(SensitiveContentError::Unavailable)
        } else {
            Ok(())
        }
    }
    fn operation(&self) -> Result<OperationGuard, SensitiveContentError> {
        self.ensure_open()?;
        self.operations.active.fetch_add(1, Ordering::AcqRel);
        let guard = OperationGuard(Arc::clone(&self.operations));
        self.ensure_open()?;
        Ok(guard)
    }
    /// Immediate admission before spawn_blocking; abandoned callers signal their
    /// job and the owned guard keeps the job included in shutdown drain.
    pub(crate) async fn run_cpu<T: Send + 'static>(
        &self,
        job: impl FnOnce(CancellationToken) -> Result<T, SensitiveContentError> + Send + 'static,
    ) -> Result<T, SensitiveContentError> {
        let operation = self.operation()?;
        let permit = Arc::clone(&self.cpu)
            .try_acquire_owned()
            .map_err(|_| SensitiveContentError::Busy)?;
        let token = self.operations.cancelled.child_token();
        let _cancel = CancelOnDrop(token.clone());
        tokio::task::spawn_blocking(move || {
            let (_operation, _permit) = (operation, permit);
            if token.is_cancelled() {
                return Err(SensitiveContentError::Cancelled);
            }
            let result = job(token.clone());
            if token.is_cancelled() {
                return Err(SensitiveContentError::Cancelled);
            }
            result
        })
        .await
        .map_err(|_| SensitiveContentError::ProcessingFailed)?
    }
    pub(crate) async fn close_and_drain_until(&self, deadline: tokio::time::Instant) -> bool {
        self.operations.cancelled.cancel();
        self.cpu.close();
        loop {
            let notified = self.operations.idle.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.operations.active.load(Ordering::Acquire) == 0 {
                self.cache.clear();
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                self.cache.clear();
                return false;
            }
        }
    }
    pub(crate) fn cache_usage(&self) -> (usize, usize) {
        (self.cache.users(), self.cache.used_bytes())
    }
}
impl std::fmt::Debug for SensitiveContentService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SensitiveContentService")
            .field("cache_usage", &self.cache_usage())
            .finish_non_exhaustive()
    }
}
#[cfg(test)]
struct TestPause {
    entered: Notify,
    release: Notify,
}
