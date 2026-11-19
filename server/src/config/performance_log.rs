use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Startup-only collection settings. The local directory resolves against the selected YAML.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PerformanceLogConfig {
    #[serde(skip_serializing)] // Exported performance settings omit filesystem locations.
    pub directory: std::path::PathBuf,
    pub enabled: bool,
    pub slow_request_ms: u64,
    pub slow_database_ms: u64,
    pub rotate_size_mib: u64,
    pub retention_days: u64,
    pub max_total_size_mib: u64,
    pub queue_capacity: usize,
    pub flush_interval_ms: u64,
}

impl Default for PerformanceLogConfig {
    fn default() -> Self {
        Self {
            directory: "./data/logs/performance".into(),
            enabled: true,
            slow_request_ms: 1000,
            slow_database_ms: 200,
            rotate_size_mib: 64,
            retention_days: 30,
            max_total_size_mib: 1024,
            queue_capacity: 4096,
            flush_interval_ms: 1000,
        }
    }
}

impl PerformanceLogConfig {
    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("slow_request_ms", self.slow_request_ms),
            ("slow_database_ms", self.slow_database_ms),
            ("flush_interval_ms", self.flush_interval_ms),
        ] {
            if value == 0
                || Instant::now()
                    .checked_add(Duration::from_millis(value))
                    .is_none()
            {
                return Err(format!(
                    "performance_log.{field} must be positive and fit a monotonic deadline"
                ));
            }
        }
        if self.flush_interval_ms > 60_000 {
            return Err("performance_log.flush_interval_ms must be in 1..=60000".into());
        }
        if !(1..=65_536).contains(&self.queue_capacity) {
            return Err("performance_log.queue_capacity must be in 1..=65536".into());
        }
        for (field, value) in [
            ("rotate_size_mib", self.rotate_size_mib),
            ("max_total_size_mib", self.max_total_size_mib),
        ] {
            if value == 0 || value.checked_mul(1024 * 1024).is_none() {
                return Err(format!(
                    "performance_log.{field} must be positive and fit a byte count"
                ));
            }
        }
        if self.rotate_size_mib > self.max_total_size_mib {
            return Err("performance_log.rotate_size_mib must not exceed performance_log.max_total_size_mib".into());
        }
        if self.retention_days == 0
            || self
                .retention_days
                .checked_mul(86_400_000)
                .is_none_or(|ms| ms > i64::MAX as u64)
        {
            return Err(
                "performance_log.retention_days must be positive and fit UTC milliseconds".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn rotate_bytes(&self) -> u64 {
        self.rotate_size_mib * 1024 * 1024
    }

    pub(crate) fn max_total_bytes(&self) -> u64 {
        self.max_total_size_mib * 1024 * 1024
    }

    pub(crate) fn retention_ms(&self) -> i64 {
        (self.retention_days * 86_400_000) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_explicit_values_are_startup_only() {
        let default = PerformanceLogConfig::default();
        assert!(default.enabled);
        assert!(default.validate().is_ok());
        let explicit: PerformanceLogConfig =
            serde_yaml::from_str("enabled: false\nslow_request_ms: 7000\n").unwrap();
        assert!(!explicit.enabled);
        assert_eq!(explicit.slow_request_ms, 7000);
        assert_eq!(explicit.queue_capacity, 4096);
    }

    #[test]
    fn zero_overflow_and_inconsistent_resource_bounds_fail() {
        for config in [
            PerformanceLogConfig {
                slow_request_ms: 0,
                ..Default::default()
            },
            PerformanceLogConfig {
                slow_database_ms: 0,
                ..Default::default()
            },
            PerformanceLogConfig {
                flush_interval_ms: 60_001,
                ..Default::default()
            },
            PerformanceLogConfig {
                queue_capacity: 0,
                ..Default::default()
            },
            PerformanceLogConfig {
                queue_capacity: 65_537,
                ..Default::default()
            },
            PerformanceLogConfig {
                rotate_size_mib: 0,
                ..Default::default()
            },
            PerformanceLogConfig {
                max_total_size_mib: u64::MAX,
                ..Default::default()
            },
            PerformanceLogConfig {
                retention_days: u64::MAX,
                ..Default::default()
            },
            PerformanceLogConfig {
                max_total_size_mib: 32,
                ..Default::default()
            },
        ] {
            assert!(config.validate().is_err(), "{config:?}");
        }
    }
}
