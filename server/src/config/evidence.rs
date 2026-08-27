use serde::{Deserialize, Serialize};
use std::time::Duration;

const fn default_evidence_writer_queue_capacity() -> usize {
    256
}

const fn default_evidence_writer_max_admission_waiters() -> usize {
    64
}

const fn default_evidence_writer_admission_wait_timeout_ms() -> u64 {
    25
}

const fn default_evidence_writer_max_buffered_bytes() -> usize {
    256 * 1024 * 1024
}

const fn default_evidence_writer_max_persist_attempts() -> u32 {
    3
}

const fn default_evidence_writer_retry_initial_backoff_ms() -> u64 {
    100
}

const fn default_evidence_writer_retry_max_backoff_ms() -> u64 {
    1_000
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceWriterConfig {
    #[serde(default = "default_evidence_writer_queue_capacity")]
    pub queue_capacity: usize,
    #[serde(default = "default_evidence_writer_max_admission_waiters")]
    pub max_admission_waiters: usize,
    #[serde(default = "default_evidence_writer_admission_wait_timeout_ms")]
    pub admission_wait_timeout_ms: u64,
    #[serde(default = "default_evidence_writer_max_buffered_bytes")]
    pub max_buffered_bytes: usize,
    #[serde(default = "default_evidence_writer_max_persist_attempts")]
    pub max_persist_attempts: u32,
    #[serde(default = "default_evidence_writer_retry_initial_backoff_ms")]
    pub retry_initial_backoff_ms: u64,
    #[serde(default = "default_evidence_writer_retry_max_backoff_ms")]
    pub retry_max_backoff_ms: u64,
}

impl Default for EvidenceWriterConfig {
    fn default() -> Self {
        Self {
            queue_capacity: default_evidence_writer_queue_capacity(),
            max_admission_waiters: default_evidence_writer_max_admission_waiters(),
            admission_wait_timeout_ms: default_evidence_writer_admission_wait_timeout_ms(),
            max_buffered_bytes: default_evidence_writer_max_buffered_bytes(),
            max_persist_attempts: default_evidence_writer_max_persist_attempts(),
            retry_initial_backoff_ms: default_evidence_writer_retry_initial_backoff_ms(),
            retry_max_backoff_ms: default_evidence_writer_retry_max_backoff_ms(),
        }
    }
}

impl EvidenceWriterConfig {
    pub const MAX_QUEUE_CAPACITY: usize = 65_536;
    pub const MAX_ADMISSION_WAITERS: usize = 65_536;
    pub const MAX_ADMISSION_WAIT_TIMEOUT_MS: u64 = 60_000;
    pub const MAX_PERSIST_ATTEMPTS: u32 = 16;
    pub const MAX_RETRY_BACKOFF_MS: u64 = 3_600_000;

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=Self::MAX_QUEUE_CAPACITY).contains(&self.queue_capacity) {
            return Err(format!(
                "evidence_writer.queue_capacity must be in 1..={}",
                Self::MAX_QUEUE_CAPACITY
            ));
        }
        if !(1..=Self::MAX_ADMISSION_WAITERS).contains(&self.max_admission_waiters) {
            return Err(format!(
                "evidence_writer.max_admission_waiters must be in 1..={}",
                Self::MAX_ADMISSION_WAITERS
            ));
        }
        if !(1..=Self::MAX_ADMISSION_WAIT_TIMEOUT_MS).contains(&self.admission_wait_timeout_ms) {
            return Err(format!(
                "evidence_writer.admission_wait_timeout_ms must be in 1..={}",
                Self::MAX_ADMISSION_WAIT_TIMEOUT_MS
            ));
        }
        if self.max_buffered_bytes == 0 {
            return Err("evidence_writer.max_buffered_bytes must be positive".to_string());
        }
        if !(1..=Self::MAX_PERSIST_ATTEMPTS).contains(&self.max_persist_attempts) {
            return Err(format!(
                "evidence_writer.max_persist_attempts must be in 1..={}",
                Self::MAX_PERSIST_ATTEMPTS
            ));
        }
        for (field, value) in [
            ("retry_initial_backoff_ms", self.retry_initial_backoff_ms),
            ("retry_max_backoff_ms", self.retry_max_backoff_ms),
        ] {
            if !(1..=Self::MAX_RETRY_BACKOFF_MS).contains(&value) {
                return Err(format!(
                    "evidence_writer.{field} must be in 1..={}",
                    Self::MAX_RETRY_BACKOFF_MS
                ));
            }
        }
        if self.retry_max_backoff_ms < self.retry_initial_backoff_ms {
            return Err(
                "evidence_writer.retry_max_backoff_ms must be >= evidence_writer.retry_initial_backoff_ms"
                    .to_string(),
            );
        }
        Ok(())
    }

    pub fn admission_wait_timeout(&self) -> Duration {
        Duration::from_millis(self.admission_wait_timeout_ms)
    }

    pub fn retry_initial_backoff(&self) -> Duration {
        Duration::from_millis(self.retry_initial_backoff_ms)
    }

    pub fn retry_max_backoff(&self) -> Duration {
        Duration::from_millis(self.retry_max_backoff_ms)
    }
}
