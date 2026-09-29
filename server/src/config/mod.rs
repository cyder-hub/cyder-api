use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr, sync::LazyLock};

mod artifact;
mod cache;
mod cost;
mod evidence;
mod http;
mod metrics;
mod prometheus;
mod runtime;
mod security;
mod shutdown;
pub mod spec;
mod wallet;

#[cfg(test)]
pub(crate) mod test_support;

pub mod env;
pub mod loader;
pub mod paths;
pub mod persistence;
pub mod report;

pub use artifact::*;
pub use cache::*;
pub use cost::*;
pub use evidence::*;
pub use http::*;
pub use metrics::*;
pub use prometheus::*;
pub use report::*;
pub use runtime::*;
pub use security::*;
pub use shutdown::*;
pub use wallet::*;

#[derive(Clone, Deserialize)]
pub struct FinalConfig {
    pub host: String,
    pub port: u16,
    pub jwt_secret: JwtSecret,
    pub db_url: String,
    pub proxy: Option<ProxyConfigUrl>,
    pub log_level: String,
    pub timezone: Option<String>,
    #[serde(default)]
    pub wallet: WalletConfig,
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
    pub shutdown: ShutdownConfig,
    #[serde(default)]
    pub proxy_request: ProxyRequestConfig,
    #[serde(default)]
    pub cache: CacheConfig,
    #[serde(default)]
    pub runtime_state: RuntimeStateConfig,
    #[serde(default)]
    pub secret_encryption: SecretEncryptionConfig,
}

impl fmt::Debug for FinalConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("FinalConfig")
            .field(&report::redacted_effective_config(self))
            .finish()
    }
}

impl Serialize for FinalConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        report::redacted_effective_config(self).serialize(serializer)
    }
}

impl FinalConfig {
    pub fn validate_database(&self) -> Result<(), String> {
        if !(1..=128).contains(&self.db_pool_size) {
            return Err("db_pool_size must be in 1..=128".to_string());
        }
        self.database_io.validate()?;
        validate_database_location(&self.db_url)
    }

    pub fn validate_manager_auth(&self) -> Result<(), String> {
        self.jwt_secret.validate()?;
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
            self.proxy_request
                .image_generation
                .sse_framing
                .buffer_limit_bytes,
        )
    }

    pub fn validate_cost_analysis(&self) -> Result<(), String> {
        self.cost_analysis.validate()?;
        if let Some(timezone) = self.timezone.as_deref()
            && (timezone.is_empty()
                || timezone.trim() != timezone
                || (timezone != "UTC" && !timezone.contains('/'))
                || chrono_tz::Tz::from_str(timezone).is_err())
        {
            return Err("timezone must be a valid IANA timezone name".to_string());
        }
        Ok(())
    }
}

fn validate_database_location(value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("db_url must be a PostgreSQL URL or a non-empty SQLite path".to_string());
    }
    if value.starts_with("postgres") {
        let url = url::Url::parse(value)
            .map_err(|_| "db_url must be a valid PostgreSQL URL".to_string())?;
        if !matches!(url.scheme(), "postgres" | "postgresql") || url.host_str().is_none() {
            return Err("db_url must be a valid PostgreSQL URL with a host".to_string());
        }
        return Ok(());
    }
    if value.contains("://") {
        return Err("db_url supports only PostgreSQL URLs or SQLite filesystem paths".to_string());
    }
    Ok(())
}
#[derive(Debug)]
pub enum ConfigInitError {
    Load(loader::ConfigLoadError),
    Prepare(persistence::RuntimePathPreparationError),
}

impl fmt::Display for ConfigInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(err) => write!(f, "failed to load configuration: {err}"),
            Self::Prepare(err) => write!(f, "failed to prepare runtime paths: {err}"),
        }
    }
}

impl std::error::Error for ConfigInitError {}

pub fn load_and_prepare_config() -> Result<FinalConfig, ConfigInitError> {
    let config = loader::load_effective_config(&CONFIG_PATHS, loader::ConfigLoadOptions::default())
        .map_err(ConfigInitError::Load)?;
    persistence::prepare_runtime_paths(&CONFIG_PATHS).map_err(ConfigInitError::Prepare)?;
    Ok(config)
}

pub static CONFIG_PATHS: LazyLock<paths::ConfigPaths> =
    LazyLock::new(paths::ConfigPaths::for_current_build);

#[cfg(not(test))]
pub static CONFIG: LazyLock<FinalConfig> = LazyLock::new(|| {
    load_and_prepare_config()
        .unwrap_or_else(|err| panic!("Failed to initialize configuration: {err}"))
});

#[cfg(test)]
pub static CONFIG: LazyLock<FinalConfig> = LazyLock::new(test_support::valid_runtime_config);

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
    use super::{METRICS_ROLLUP_BUCKET_SECONDS, MetricsConfig};

    #[test]
    fn metrics_rollup_bucket_is_fixed_to_one_minute() {
        let config = MetricsConfig::default();
        assert_eq!(config.rollup_bucket_seconds, METRICS_ROLLUP_BUCKET_SECONDS);
        assert!(config.validate().is_ok());

        let invalid = MetricsConfig {
            rollup_bucket_seconds: 300,
            ..MetricsConfig::default()
        };
        assert_eq!(
            invalid.validate(),
            Err("metrics.rollup_bucket_seconds must be 60".to_string())
        );
    }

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
