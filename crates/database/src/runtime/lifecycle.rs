use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::DatabaseIoConfig;
use cyder_domain::id::IdGenerator;
use cyder_tools::log::warn;
use tokio::sync::{Notify, Semaphore};

use crate::{DbType, error::DatabaseRuntimeInitError, parse_db_type};

use super::{
    DatabaseRuntime, DatabaseRuntimeInner, RUNTIME_CLOSED, RUNTIME_CLOSING, RUNTIME_OPEN,
    backend::{RuntimePool, build_postgres_pool, build_sqlite_pool},
    health::RuntimeTelemetry,
};

impl DatabaseRuntime {
    pub async fn connect(
        db_url: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
        id_generator: Arc<IdGenerator>,
    ) -> Result<Self, DatabaseRuntimeInitError> {
        if !(1..=128).contains(&pool_size) || config.validate().is_err() {
            return Err(DatabaseRuntimeInitError::InvalidConfig);
        }
        let queue_wait_timeout = Duration::from_secs(config.queue_wait_timeout_seconds);
        let operation_deadline = Duration::from_secs(config.operation_deadline_seconds);
        let (pool, projection_pool) = match parse_db_type(db_url) {
            DbType::Postgres => (
                RuntimePool::Postgres(
                    build_postgres_pool(db_url, pool_size, queue_wait_timeout, operation_deadline)
                        .await?,
                ),
                None,
            ),
            DbType::Sqlite => {
                let pool = RuntimePool::Sqlite(
                    build_sqlite_pool(
                        db_url,
                        pool_size,
                        queue_wait_timeout,
                        config.sqlite_busy_timeout(),
                        false,
                    )
                    .await?,
                );
                let in_memory = db_url == ":memory:"
                    || db_url.starts_with("file::memory:")
                    || db_url.contains("mode=memory");
                let projection_pool = if in_memory {
                    // Separate in-memory connections do not share the same database.
                    None
                } else {
                    Some(RuntimePool::Sqlite(
                        build_sqlite_pool(
                            db_url,
                            pool_size.saturating_sub(1).max(1),
                            queue_wait_timeout,
                            config.sqlite_busy_timeout(),
                            true,
                        )
                        .await?,
                    ))
                };
                (pool, projection_pool)
            }
        };
        let background_limit = if pool_size > 1 { pool_size - 1 } else { 1 };
        Ok(Self {
            inner: Arc::new(DatabaseRuntimeInner {
                #[cfg(any(test, feature = "test-support"))]
                test_measurement: Mutex::new(None),
                #[cfg(any(test, feature = "test-support"))]
                historical_statistics_fixture: std::sync::atomic::AtomicI64::new(0),
                #[cfg(any(test, feature = "test-support"))]
                historical_summary_available: std::sync::atomic::AtomicBool::new(true),
                id_generator,
                pool,
                projection_pool,
                capacity: Arc::new(Semaphore::new(pool_size as usize)),
                waiters: Arc::new(Semaphore::new(config.max_waiters as usize)),
                background_capacity: Arc::new(Semaphore::new(background_limit as usize)),
                background_limit: background_limit as usize,
                queue_wait_timeout,
                operation_deadline,
                state: AtomicU8::new(RUNTIME_OPEN),
                active: AtomicUsize::new(0),
                operation_lifecycle: Mutex::new(()),
                waiting: AtomicUsize::new(0),
                waiting_foreground: AtomicUsize::new(0),
                state_notify: Notify::new(),
                admission_notify: Notify::new(),
                telemetry: RuntimeTelemetry::default(),
            }),
        })
    }

    pub fn close_admission(&self) {
        {
            let _lifecycle = self
                .inner
                .operation_lifecycle
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = self.inner.state.compare_exchange(
                RUNTIME_OPEN,
                RUNTIME_CLOSING,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        self.inner.admission_notify.notify_waiters();
    }

    pub async fn close_and_drain(&self) -> DatabaseDrainReport {
        self.close_and_drain_until(tokio::time::Instant::now() + self.inner.operation_deadline)
            .await
    }

    pub async fn close_and_drain_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> DatabaseDrainReport {
        self.close_admission();
        let drain = async {
            loop {
                let notified = self.inner.state_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.inner.active.load(Ordering::Acquire) == 0 {
                    break;
                }
                notified.await;
            }
        };
        tokio::pin!(drain);
        let timed_out = tokio::time::timeout_at(deadline, &mut drain).await.is_err();
        let unfinished = self.inner.active.load(Ordering::Acquire);
        if timed_out {
            warn!(
                "database.shutdown_drain_overdue backend={} active_operations={} operation_deadline_ms={}",
                self.backend(),
                unfinished,
                self.inner.operation_deadline.as_millis(),
            );
        }
        self.inner.state.store(RUNTIME_CLOSED, Ordering::Release);
        self.inner.admission_notify.notify_waiters();
        DatabaseDrainReport {
            completed: !timed_out && unfinished == 0,
            completed_count: usize::from(!timed_out && unfinished == 0),
            timed_out,
            aborted: 0,
            unfinished,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DatabaseDrainReport {
    pub completed: bool,
    pub completed_count: usize,
    pub timed_out: bool,
    pub aborted: usize,
    pub unfinished: usize,
}
