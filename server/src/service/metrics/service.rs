use std::sync::Arc;

use crate::config::MetricsConfig;
use cyder_database::runtime::DatabaseRuntime;

#[derive(Debug, Clone)]
pub struct MetricsService {
    pub(super) database: Arc<DatabaseRuntime>,
    pub(super) config: MetricsConfig,
}

impl MetricsService {
    pub fn new(database: Arc<DatabaseRuntime>, config: MetricsConfig) -> Self {
        Self { database, config }
    }

    pub fn config(&self) -> &MetricsConfig {
        &self.config
    }

    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
    }
}
