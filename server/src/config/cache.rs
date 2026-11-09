use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CacheBackendType {
    Memory,
    Redis,
}

impl Default for CacheBackendType {
    fn default() -> Self {
        CacheBackendType::Memory
    }
}

impl CacheBackendType {
    pub fn as_str(&self) -> &'static str {
        match self {
            CacheBackendType::Memory => "memory",
            CacheBackendType::Redis => "redis",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheRedisConfig {
    #[serde(default = "default_cache_redis_key_prefix")]
    pub key_prefix: String,
}

impl Default for CacheRedisConfig {
    fn default() -> Self {
        Self {
            key_prefix: default_cache_redis_key_prefix(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheCatalogConfig {
    #[serde(default)]
    pub backend: CacheBackendType,
    #[serde(default = "default_ttl_seconds")]
    pub ttl: u64,
    #[serde(default = "default_negative_ttl_seconds")]
    pub negative_ttl: u64,
    #[serde(default)]
    pub redis: CacheRedisConfig,
}

impl Default for CacheCatalogConfig {
    fn default() -> Self {
        Self {
            backend: CacheBackendType::default(),
            ttl: default_ttl_seconds(),
            negative_ttl: default_negative_ttl_seconds(),
            redis: CacheRedisConfig::default(),
        }
    }
}

impl CacheCatalogConfig {
    pub fn ttl(&self) -> Duration {
        Duration::from_secs(self.ttl)
    }

    pub fn negative_ttl(&self) -> Duration {
        Duration::from_secs(self.negative_ttl)
    }
}

/// Catalog cache configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheConfig {
    #[serde(default)]
    pub catalog: CacheCatalogConfig,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            catalog: CacheCatalogConfig::default(),
        }
    }
}

impl CacheConfig {
    pub fn catalog_backend(&self) -> CacheBackendType {
        self.catalog.backend.clone()
    }

    pub fn catalog_ttl(&self) -> Duration {
        self.catalog.ttl()
    }

    pub fn catalog_negative_ttl(&self) -> Duration {
        self.catalog.negative_ttl()
    }

    pub fn catalog_redis_key_prefix(&self) -> &str {
        &self.catalog.redis.key_prefix
    }
}

fn default_ttl_seconds() -> u64 {
    3600
}

fn default_negative_ttl_seconds() -> u64 {
    60
}

fn default_cache_redis_key_prefix() -> String {
    "cache:".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_cache_fields_have_no_deserialization_or_serialization_effect() {
        let value: CacheConfig = serde_yaml::from_str(
            "backend: redis\nttl: 1\nnegative_ttl: 1\nredis:\n  key_prefix: ignored\n",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(value).unwrap(),
            serde_json::to_value(CacheConfig::default()).unwrap()
        );
        let value: CacheConfig = serde_yaml::from_str(
            "backend: [invalid, old]\nttl: ignored\ncatalog:\n  ttl: 17\n  negative_ttl: 5\n",
        )
        .unwrap();
        assert_eq!(value.catalog.backend, CacheBackendType::Memory);
        assert_eq!(value.catalog.ttl, 17);
        assert_eq!(value.catalog.negative_ttl, 5);
        assert_eq!(
            serde_json::to_value(value)
                .unwrap()
                .as_object()
                .unwrap()
                .len(),
            1
        );
    }
}
