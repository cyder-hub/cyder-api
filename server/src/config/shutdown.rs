use std::time::Duration;

use serde::{Deserialize, Serialize};

const fn default_request_grace_seconds() -> u64 {
    60
}

const fn default_force_cancel_grace_seconds() -> u64 {
    15
}

const fn default_total_timeout_seconds() -> u64 {
    300
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShutdownConfig {
    #[serde(default = "default_request_grace_seconds")]
    pub request_grace_seconds: u64,
    #[serde(default = "default_force_cancel_grace_seconds")]
    pub force_cancel_grace_seconds: u64,
    #[serde(default = "default_total_timeout_seconds")]
    pub total_timeout_seconds: u64,
}

impl Default for ShutdownConfig {
    fn default() -> Self {
        Self {
            request_grace_seconds: default_request_grace_seconds(),
            force_cancel_grace_seconds: default_force_cancel_grace_seconds(),
            total_timeout_seconds: default_total_timeout_seconds(),
        }
    }
}

impl ShutdownConfig {
    pub const MIN_REQUEST_GRACE_SECONDS: u64 = 0;
    pub const MAX_REQUEST_GRACE_SECONDS: u64 = 3_600;
    pub const MIN_FORCE_CANCEL_GRACE_SECONDS: u64 = 1;
    pub const MAX_FORCE_CANCEL_GRACE_SECONDS: u64 = 300;
    pub const MIN_TOTAL_TIMEOUT_SECONDS: u64 = 30;
    pub const MAX_TOTAL_TIMEOUT_SECONDS: u64 = 3_600;

    pub fn validate(&self) -> Result<(), String> {
        if !(Self::MIN_REQUEST_GRACE_SECONDS..=Self::MAX_REQUEST_GRACE_SECONDS)
            .contains(&self.request_grace_seconds)
        {
            return Err(format!(
                "shutdown.request_grace_seconds must be in {}..={}",
                Self::MIN_REQUEST_GRACE_SECONDS,
                Self::MAX_REQUEST_GRACE_SECONDS
            ));
        }
        if !(Self::MIN_FORCE_CANCEL_GRACE_SECONDS..=Self::MAX_FORCE_CANCEL_GRACE_SECONDS)
            .contains(&self.force_cancel_grace_seconds)
        {
            return Err(format!(
                "shutdown.force_cancel_grace_seconds must be in {}..={}",
                Self::MIN_FORCE_CANCEL_GRACE_SECONDS,
                Self::MAX_FORCE_CANCEL_GRACE_SECONDS
            ));
        }
        if !(Self::MIN_TOTAL_TIMEOUT_SECONDS..=Self::MAX_TOTAL_TIMEOUT_SECONDS)
            .contains(&self.total_timeout_seconds)
        {
            return Err(format!(
                "shutdown.total_timeout_seconds must be in {}..={}",
                Self::MIN_TOTAL_TIMEOUT_SECONDS,
                Self::MAX_TOTAL_TIMEOUT_SECONDS
            ));
        }

        let grace_seconds = self
            .request_grace_seconds
            .checked_add(self.force_cancel_grace_seconds)
            .ok_or_else(|| {
                "shutdown request and force-cancel grace sum exceeds the supported range"
                    .to_string()
            })?;
        if self.total_timeout_seconds <= grace_seconds {
            return Err(
                "shutdown.total_timeout_seconds must be greater than the sum of request_grace_seconds and force_cancel_grace_seconds"
                    .to_string(),
            );
        }
        Ok(())
    }

    pub const fn request_grace(&self) -> Duration {
        Duration::from_secs(self.request_grace_seconds)
    }

    pub const fn force_cancel_grace(&self) -> Duration {
        Duration::from_secs(self.force_cancel_grace_seconds)
    }

    pub const fn total_timeout(&self) -> Duration {
        Duration::from_secs(self.total_timeout_seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_getters_preserve_the_typed_second_values() {
        let config = ShutdownConfig {
            request_grace_seconds: 17,
            force_cancel_grace_seconds: 3,
            total_timeout_seconds: 31,
        };

        assert_eq!(config.request_grace(), Duration::from_secs(17));
        assert_eq!(config.force_cancel_grace(), Duration::from_secs(3));
        assert_eq!(config.total_timeout(), Duration::from_secs(31));
    }

    #[test]
    fn validation_checks_single_fields_before_the_cross_field_sum() {
        let config = ShutdownConfig {
            request_grace_seconds: u64::MAX,
            force_cancel_grace_seconds: u64::MAX,
            total_timeout_seconds: u64::MAX,
        };

        assert_eq!(
            config.validate().unwrap_err(),
            "shutdown.request_grace_seconds must be in 0..=3600"
        );
    }
}
