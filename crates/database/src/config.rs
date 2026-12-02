use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DatabaseIoConfig {
    #[serde(default = "default_database_max_waiters")]
    pub max_waiters: u32,
    #[serde(default = "default_database_queue_wait_timeout_seconds")]
    pub queue_wait_timeout_seconds: u64,
    #[serde(default = "default_database_operation_deadline_seconds")]
    pub operation_deadline_seconds: u64,
    #[serde(default = "default_sqlite_busy_timeout_seconds")]
    pub sqlite_busy_timeout_seconds: u64,
}

impl Default for DatabaseIoConfig {
    fn default() -> Self {
        Self {
            max_waiters: default_database_max_waiters(),
            queue_wait_timeout_seconds: default_database_queue_wait_timeout_seconds(),
            operation_deadline_seconds: default_database_operation_deadline_seconds(),
            sqlite_busy_timeout_seconds: default_sqlite_busy_timeout_seconds(),
        }
    }
}

impl DatabaseIoConfig {
    pub const MAX_WAITERS: u32 = 4_096;
    pub const MIN_QUEUE_WAIT_TIMEOUT_SECONDS: u64 = 1;
    pub const MAX_QUEUE_WAIT_TIMEOUT_SECONDS: u64 = 60;
    pub const MIN_OPERATION_DEADLINE_SECONDS: u64 = 1;
    pub const MAX_OPERATION_DEADLINE_SECONDS: u64 = 300;
    pub const MIN_SQLITE_BUSY_TIMEOUT_SECONDS: u64 = 1;
    pub const MAX_SQLITE_BUSY_TIMEOUT_SECONDS: u64 = 60;

    pub fn validate(&self) -> Result<(), String> {
        if self.max_waiters > Self::MAX_WAITERS {
            return Err(format!(
                "database_io.max_waiters must be in 0..={}",
                Self::MAX_WAITERS
            ));
        }
        if !(Self::MIN_QUEUE_WAIT_TIMEOUT_SECONDS..=Self::MAX_QUEUE_WAIT_TIMEOUT_SECONDS)
            .contains(&self.queue_wait_timeout_seconds)
        {
            return Err(format!(
                "database_io.queue_wait_timeout_seconds must be in {}..={}",
                Self::MIN_QUEUE_WAIT_TIMEOUT_SECONDS,
                Self::MAX_QUEUE_WAIT_TIMEOUT_SECONDS
            ));
        }
        if !(Self::MIN_OPERATION_DEADLINE_SECONDS..=Self::MAX_OPERATION_DEADLINE_SECONDS)
            .contains(&self.operation_deadline_seconds)
        {
            return Err(format!(
                "database_io.operation_deadline_seconds must be in {}..={}",
                Self::MIN_OPERATION_DEADLINE_SECONDS,
                Self::MAX_OPERATION_DEADLINE_SECONDS
            ));
        }
        if !(Self::MIN_SQLITE_BUSY_TIMEOUT_SECONDS..=Self::MAX_SQLITE_BUSY_TIMEOUT_SECONDS)
            .contains(&self.sqlite_busy_timeout_seconds)
        {
            return Err(format!(
                "database_io.sqlite_busy_timeout_seconds must be in {}..={}",
                Self::MIN_SQLITE_BUSY_TIMEOUT_SECONDS,
                Self::MAX_SQLITE_BUSY_TIMEOUT_SECONDS
            ));
        }
        if self.sqlite_busy_timeout_seconds > self.operation_deadline_seconds {
            return Err(
                "database_io.sqlite_busy_timeout_seconds must be <= database_io.operation_deadline_seconds"
                    .to_string(),
            );
        }
        Ok(())
    }

    pub fn sqlite_busy_timeout(&self) -> Duration {
        Duration::from_secs(self.sqlite_busy_timeout_seconds)
    }
}

const fn default_database_max_waiters() -> u32 {
    64
}

const fn default_database_queue_wait_timeout_seconds() -> u64 {
    1
}

const fn default_database_operation_deadline_seconds() -> u64 {
    30
}

const fn default_sqlite_busy_timeout_seconds() -> u64 {
    5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_duration_match_the_application_contract() {
        let config = DatabaseIoConfig::default();
        assert_eq!(config.max_waiters, 64);
        assert_eq!(config.queue_wait_timeout_seconds, 1);
        assert_eq!(config.operation_deadline_seconds, 30);
        assert_eq!(config.sqlite_busy_timeout_seconds, 5);
        assert_eq!(config.sqlite_busy_timeout(), Duration::from_secs(5));
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn inclusive_boundaries_are_valid() {
        for config in [
            DatabaseIoConfig {
                max_waiters: 0,
                queue_wait_timeout_seconds: DatabaseIoConfig::MIN_QUEUE_WAIT_TIMEOUT_SECONDS,
                operation_deadline_seconds: DatabaseIoConfig::MIN_OPERATION_DEADLINE_SECONDS,
                sqlite_busy_timeout_seconds: DatabaseIoConfig::MIN_SQLITE_BUSY_TIMEOUT_SECONDS,
            },
            DatabaseIoConfig {
                max_waiters: DatabaseIoConfig::MAX_WAITERS,
                queue_wait_timeout_seconds: DatabaseIoConfig::MAX_QUEUE_WAIT_TIMEOUT_SECONDS,
                operation_deadline_seconds: DatabaseIoConfig::MAX_OPERATION_DEADLINE_SECONDS,
                sqlite_busy_timeout_seconds: DatabaseIoConfig::MAX_SQLITE_BUSY_TIMEOUT_SECONDS,
            },
        ] {
            assert_eq!(config.validate(), Ok(()));
        }
    }

    #[test]
    fn invalid_boundaries_preserve_operator_error_text() {
        let cases = [
            (
                DatabaseIoConfig {
                    max_waiters: DatabaseIoConfig::MAX_WAITERS + 1,
                    ..Default::default()
                },
                "database_io.max_waiters must be in 0..=4096",
            ),
            (
                DatabaseIoConfig {
                    queue_wait_timeout_seconds: DatabaseIoConfig::MIN_QUEUE_WAIT_TIMEOUT_SECONDS
                        - 1,
                    ..Default::default()
                },
                "database_io.queue_wait_timeout_seconds must be in 1..=60",
            ),
            (
                DatabaseIoConfig {
                    operation_deadline_seconds: DatabaseIoConfig::MAX_OPERATION_DEADLINE_SECONDS
                        + 1,
                    ..Default::default()
                },
                "database_io.operation_deadline_seconds must be in 1..=300",
            ),
            (
                DatabaseIoConfig {
                    sqlite_busy_timeout_seconds: DatabaseIoConfig::MAX_SQLITE_BUSY_TIMEOUT_SECONDS
                        + 1,
                    ..Default::default()
                },
                "database_io.sqlite_busy_timeout_seconds must be in 1..=60",
            ),
            (
                DatabaseIoConfig {
                    operation_deadline_seconds: 4,
                    sqlite_busy_timeout_seconds: 5,
                    ..Default::default()
                },
                "database_io.sqlite_busy_timeout_seconds must be <= database_io.operation_deadline_seconds",
            ),
        ];

        for (config, expected) in cases {
            assert_eq!(config.validate(), Err(expected.to_string()));
        }
    }
}
