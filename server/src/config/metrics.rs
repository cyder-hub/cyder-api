use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetricsConfig {
    #[serde(default = "default_provider_window")]
    pub provider_runtime_default_window_seconds: u64,
}
impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            provider_runtime_default_window_seconds: default_provider_window(),
        }
    }
}
impl MetricsConfig {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.provider_runtime_default_window_seconds == 0 {
            return Err("metrics.provider_runtime_default_window_seconds must be positive".into());
        }
        Ok(())
    }
}
fn default_provider_window() -> u64 {
    3600
}
