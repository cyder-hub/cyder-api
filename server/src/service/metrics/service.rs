use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(test)]
use std::sync::Mutex;

use crate::config::MetricsConfig;
use cyder_database::runtime::DatabaseRuntime;

#[derive(Debug)]
pub struct MetricsService {
    pub(super) database: Arc<DatabaseRuntime>,
    pub(super) config: MetricsConfig,
    pub(super) operation_gate: tokio::sync::Mutex<()>,
    pub(super) repair_in_progress: AtomicBool,
    #[cfg(test)]
    pub(super) repair_test_barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
}

impl MetricsService {
    pub fn new(database: Arc<DatabaseRuntime>, config: MetricsConfig) -> Self {
        Self {
            database,
            config,
            operation_gate: tokio::sync::Mutex::new(()),
            repair_in_progress: AtomicBool::new(false),
            #[cfg(test)]
            repair_test_barrier: Mutex::new(None),
        }
    }

    pub fn config(&self) -> &MetricsConfig {
        &self.config
    }

    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
    }

    pub(super) fn repair_in_progress(&self) -> bool {
        self.repair_in_progress.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn pause_next_repair_after_start(&self, barrier: Arc<tokio::sync::Barrier>) {
        *self
            .repair_test_barrier
            .lock()
            .expect("metrics repair test barrier mutex should not be poisoned") = Some(barrier);
    }
}
