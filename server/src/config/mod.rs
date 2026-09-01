use rand::{Rng, distr::Alphanumeric, rng};
use serde::{Deserialize, Serialize};
use std::{fmt, sync::LazyLock};

mod artifact;
mod cache;
mod cost;
mod evidence;
mod http;
mod metrics;
mod prometheus;
mod runtime;
mod security;

pub mod env;
pub mod loader;
pub mod paths;
pub mod persistence;

pub use artifact::*;
pub use cache::*;
pub use cost::*;
pub use evidence::*;
pub use http::*;
pub use metrics::*;
pub use prometheus::*;
pub use runtime::*;
pub use security::*;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FinalConfig {
    pub host: String,
    pub port: u16,
    pub base_path: String,
    pub jwt_secret: String,
    pub db_url: String,
    pub proxy: Option<ProxyConfigUrl>,
    pub log_level: String,
    pub timezone: Option<String>,
    pub max_body_size: usize,
    #[serde(default)]
    pub metrics: MetricsConfig,
    #[serde(default)]
    pub prometheus: PrometheusConfig,
    #[serde(default)]
    pub cost_analysis: CostAnalysisConfig,
    #[serde(default)]
    pub evidence_writer: EvidenceWriterConfig,
    #[serde(default)]
    pub request_artifact: RequestArtifactConfig,
    pub db_pool_size: u32,
    #[serde(default)]
    pub database_io: DatabaseIoConfig,
    pub redis: Option<RedisConfig>,
    #[serde(default)]
    pub deployment: DeploymentConfig,
    #[serde(default)]
    pub manager_auth: ManagerAuthConfig,
    #[serde(default)]
    pub client_identity: ClientIdentityConfig,
    #[serde(default)]
    pub id: IdConfig,
    #[serde(default)]
    pub outbound_http: OutboundHttpConfig,
    #[serde(default)]
    pub proxy_request: ProxyRequestConfig,
    #[serde(default)]
    pub cache: CacheConfig,
    #[serde(default)]
    pub runtime_state: RuntimeStateConfig,
    #[serde(default)]
    pub secret_encryption: SecretEncryptionConfig,
}

impl FinalConfig {
    pub fn validate_database(&self) -> Result<(), String> {
        if !(1..=128).contains(&self.db_pool_size) {
            return Err("db_pool_size must be in 1..=128".to_string());
        }
        self.database_io.validate()
    }

    pub fn validate_manager_auth(&self) -> Result<(), String> {
        if self.jwt_secret.len() < 32 {
            return Err("jwt_secret must contain at least 32 bytes".to_string());
        }
        self.manager_auth.validate()
    }

    pub fn validate_runtime_state(&self) -> Result<(), String> {
        let mut errors = Vec::new();

        if self.runtime_state.backend == RuntimeStateBackendType::Redis
            && self.redis.is_none()
            && !self.runtime_state.fallback_to_memory
        {
            errors.push("runtime_state.backend=redis requires redis configuration".to_string());
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    pub fn validate_request_artifact(&self) -> Result<(), String> {
        self.request_artifact.validate(
            self.max_body_size,
            self.proxy_request
                .non_stream_response
                .decoded_body_limit_bytes,
        )
    }

    pub fn validate_cost_analysis(&self) -> Result<(), String> {
        self.cost_analysis.validate()?;
        crate::service::cost_analysis::CostAnalysisTimezone::from_server_config(
            self.timezone.as_deref(),
        )
        .map(|_| ())
        .map_err(|_| "timezone must be a valid IANA timezone name".to_string())
    }
}
fn generate_random_string(len: usize) -> String {
    rng()
        .sample_iter(&Alphanumeric)
        .take(len)
        .map(char::from)
        .collect()
}

#[derive(Debug)]
pub enum ConfigInitError {
    Bootstrap(persistence::ConfigBootstrapError),
    Load(loader::ConfigLoadError),
}

impl fmt::Display for ConfigInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bootstrap(err) => write!(f, "failed to bootstrap configuration paths: {err}"),
            Self::Load(err) => write!(f, "failed to load configuration: {err}"),
        }
    }
}

impl std::error::Error for ConfigInitError {}

pub fn load_bootstrapped_config() -> Result<FinalConfig, ConfigInitError> {
    persistence::bootstrap_config_paths(&CONFIG_PATHS).map_err(ConfigInitError::Bootstrap)?;
    loader::load_effective_config(&CONFIG_PATHS, loader::ConfigLoadOptions::default())
        .map_err(ConfigInitError::Load)
}

pub static CONFIG_PATHS: LazyLock<paths::ConfigPaths> =
    LazyLock::new(paths::ConfigPaths::for_current_build);

pub static CONFIG: LazyLock<FinalConfig> = LazyLock::new(|| {
    load_bootstrapped_config()
        .unwrap_or_else(|err| panic!("Failed to initialize configuration: {err}"))
});

pub(crate) fn programmatic_default_config() -> FinalConfig {
    FinalConfig {
        host: "0.0.0.0".to_string(),
        port: 8000,
        base_path: "/ai".to_string(),
        jwt_secret: generate_random_string(48),
        db_url: "/data/cyder/db/cyder.sqlite".to_string(),
        proxy: None,
        log_level: "info".to_string(),
        timezone: None,
        max_body_size: 100 * 1024 * 1024, // 100MB
        metrics: MetricsConfig::default(),
        prometheus: PrometheusConfig::default(),
        cost_analysis: CostAnalysisConfig::default(),
        evidence_writer: EvidenceWriterConfig::default(),
        request_artifact: RequestArtifactConfig::default(),
        db_pool_size: 5,
        database_io: DatabaseIoConfig::default(),
        redis: None,
        deployment: DeploymentConfig::default(),
        manager_auth: ManagerAuthConfig::default(),
        client_identity: ClientIdentityConfig::default(),
        id: IdConfig::default(),
        outbound_http: OutboundHttpConfig::default(),
        proxy_request: ProxyRequestConfig::default(),
        cache: CacheConfig::default(),
        runtime_state: RuntimeStateConfig::default(),
        secret_encryption: SecretEncryptionConfig::default(),
    }
}

pub(crate) fn programmatic_default_config_for_paths(paths: &paths::ConfigPaths) -> FinalConfig {
    let mut config = programmatic_default_config();
    if paths.persistence.data_dir.is_some() {
        config.db_url = paths.persistence.sqlite_db_path.display().to_string();
    }
    config
}

pub(crate) fn finalize_loaded_config(
    mut final_config: FinalConfig,
    paths: &paths::ConfigPaths,
) -> Result<FinalConfig, String> {
    let data_dir = paths
        .persistence
        .data_dir
        .as_deref()
        .ok_or_else(|| "resolved data directory is unavailable".to_string())?;
    final_config.request_artifact.resolve_local_root(data_dir)?;
    final_config.validate_request_artifact()?;
    Ok(final_config)
}

#[cfg(test)]
mod metrics_config_tests {
    use super::MetricsConfig;

    #[test]
    fn request_record_query_fallback_field_has_no_legacy_alias() {
        let current: MetricsConfig =
            serde_yaml::from_str("request_record_query_fallback_enabled: false\n")
                .expect("current metrics fallback field should deserialize");
        assert!(!current.request_record_query_fallback_enabled);

        let legacy: MetricsConfig =
            serde_yaml::from_str("request_log_query_fallback_enabled: false\n")
                .expect("unknown development fields should be ignored");
        assert!(legacy.request_record_query_fallback_enabled);

        let generated = serde_yaml::to_string(&MetricsConfig::default())
            .expect("default metrics config should serialize");
        assert!(generated.contains("request_record_query_fallback_enabled:"));
        assert!(!generated.contains("request_log_query_fallback_enabled:"));
    }
}
