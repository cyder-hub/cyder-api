use serde::{Deserialize, Deserializer, Serialize};
use std::time::Duration;

use crate::utils::ID_MAX_WORKER_ID;

// --- START DEPLOYMENT CONFIG ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentMode {
    SingleInstance,
}

impl Default for DeploymentMode {
    fn default() -> Self {
        Self::SingleInstance
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeploymentConfig {
    #[serde(default)]
    pub mode: DeploymentMode,
}

// --- START ID CONFIG ---

fn default_id_worker_id() -> u64 {
    1
}

#[derive(Debug, Clone, Serialize)]
pub struct IdConfig {
    pub worker_id: u64,
}

impl Default for IdConfig {
    fn default() -> Self {
        Self {
            worker_id: default_id_worker_id(),
        }
    }
}

impl<'de> Deserialize<'de> for IdConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawIdConfig {
            #[serde(default = "default_id_worker_id")]
            worker_id: u64,
        }

        let raw = RawIdConfig::deserialize(deserializer)?;
        if raw.worker_id > ID_MAX_WORKER_ID {
            return Err(serde::de::Error::custom(format!(
                "id.worker_id must be in 0..={ID_MAX_WORKER_ID}"
            )));
        }

        Ok(Self {
            worker_id: raw.worker_id,
        })
    }
}

// --- START REDIS CONFIG ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedisConfig {
    #[serde(default = "default_redis_url")]
    pub url: String,
    #[serde(default = "default_pool_size")]
    pub pool_size: usize,
    #[serde(default = "default_key_prefix")]
    pub key_prefix: String,
}

impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            url: default_redis_url(),
            pool_size: default_pool_size(),
            key_prefix: default_key_prefix(),
        }
    }
}

// --- START RUNTIME STATE CONFIG ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeStateBackendType {
    Memory,
    Redis,
}

impl Default for RuntimeStateBackendType {
    fn default() -> Self {
        Self::Memory
    }
}

impl RuntimeStateBackendType {
    pub fn as_str(&self) -> &'static str {
        match self {
            RuntimeStateBackendType::Memory => "memory",
            RuntimeStateBackendType::Redis => "redis",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStateRedisConfig {
    #[serde(default = "default_runtime_state_redis_key_prefix")]
    pub key_prefix: String,
    #[serde(default = "default_api_key_concurrency_lease_ttl_seconds")]
    pub api_key_concurrency_lease_ttl_seconds: u64,
    #[serde(default = "default_runtime_state_ttl_seconds")]
    pub state_ttl_seconds: u64,
}

impl Default for RuntimeStateRedisConfig {
    fn default() -> Self {
        Self {
            key_prefix: default_runtime_state_redis_key_prefix(),
            api_key_concurrency_lease_ttl_seconds: default_api_key_concurrency_lease_ttl_seconds(),
            state_ttl_seconds: default_runtime_state_ttl_seconds(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStateConfig {
    #[serde(default)]
    pub backend: RuntimeStateBackendType,
    #[serde(default)]
    pub redis: RuntimeStateRedisConfig,
    #[serde(default)]
    pub fallback_to_memory: bool,
}

impl Default for RuntimeStateConfig {
    fn default() -> Self {
        Self {
            backend: RuntimeStateBackendType::default(),
            redis: RuntimeStateRedisConfig::default(),
            fallback_to_memory: false,
        }
    }
}

impl RuntimeStateConfig {
    pub fn api_key_concurrency_lease_ttl(&self) -> Duration {
        Duration::from_secs(self.redis.api_key_concurrency_lease_ttl_seconds)
    }

    pub fn state_ttl(&self) -> Duration {
        Duration::from_secs(self.redis.state_ttl_seconds)
    }
}

fn default_pool_size() -> usize {
    10
}

fn default_key_prefix() -> String {
    "cyder:".to_string()
}

fn default_runtime_state_redis_key_prefix() -> String {
    "runtime:".to_string()
}

fn default_api_key_concurrency_lease_ttl_seconds() -> u64 {
    900
}

fn default_runtime_state_ttl_seconds() -> u64 {
    30 * 24 * 60 * 60
}

fn default_redis_url() -> String {
    "redis://127.0.0.1:6379/".to_string()
}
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
