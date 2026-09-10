use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::config::MetricsConfig;
use cyder_database::runtime::DatabaseRuntime;

#[derive(Debug)]
pub struct MetricsService {
    pub(super) database: Arc<DatabaseRuntime>,
    pub(super) config: MetricsConfig,
    pub(super) operation_gate: tokio::sync::Mutex<()>,
    pub(super) repair_in_progress: AtomicBool,
}

impl MetricsService {
    pub fn new(database: Arc<DatabaseRuntime>, config: MetricsConfig) -> Self {
        Self {
            database,
            config,
            operation_gate: tokio::sync::Mutex::new(()),
            repair_in_progress: AtomicBool::new(false),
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
}
