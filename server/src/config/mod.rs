use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr, sync::LazyLock};

mod artifact;
mod cache;
mod evidence;
mod http;
mod metrics;
mod performance_log;
mod prometheus;
mod query_read;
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
pub mod report;

pub use artifact::*;
pub use cache::*;
pub use evidence::*;
pub use http::*;
pub use metrics::*;
pub use performance_log::*;
pub use prometheus::*;
pub use query_read::*;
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
    #[serde(skip)]
    pub(crate) config_directory: std::path::PathBuf,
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
    pub performance_log: PerformanceLogConfig,
    #[serde(default)]
    pub query_read: QueryReadConfig,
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

    pub fn validate_timezone(&self) -> Result<(), String> {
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
    if value.trim().is_empty() {
        return Err("db_url must be a PostgreSQL URL or a non-empty SQLite path".to_string());
    }
    if value.starts_with("postgres://") || value.starts_with("postgresql://") {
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
static STARTUP_CONFIG: LazyLock<Result<FinalConfig, loader::ConfigLoadError>> =
    LazyLock::new(|| {
        let paths = paths::ConfigPaths::current().map_err(loader::ConfigLoadError::Locate)?;
        loader::load_effective_config(&paths, loader::ConfigLoadOptions::default())
    });

pub fn startup_config() -> Result<&'static FinalConfig, &'static loader::ConfigLoadError> {
    STARTUP_CONFIG.as_ref()
}

#[cfg(not(test))]
pub static CONFIG: LazyLock<FinalConfig> = LazyLock::new(|| {
    startup_config()
        .expect("runtime requires valid configuration")
        .clone()
});

#[cfg(test)]
pub static CONFIG: LazyLock<FinalConfig> = LazyLock::new(test_support::valid_runtime_config);

impl FinalConfig {
    pub fn sqlite_path(&self) -> Option<&std::path::Path> {
        (!self.db_url.starts_with("postgres://")
            && !self.db_url.starts_with("postgresql://")
            && self.db_url != ":memory:")
            .then(|| std::path::Path::new(&self.db_url))
    }
}

pub(crate) fn finalize_loaded_config(
    mut config: FinalConfig,
    paths: &paths::ConfigPaths,
) -> Result<FinalConfig, String> {
    config.config_directory = paths.resolve(std::path::Path::new("."));
    if validate_database_location(&config.db_url).is_ok()
        && let Some(sqlite) = config.sqlite_path()
    {
        config.db_url = paths
            .resolve(sqlite)
            .to_str()
            .ok_or("db_url must resolve to a UTF-8 SQLite path")?
            .to_owned();
    }
    config.request_artifact.resolve_local_root(paths)?;
    let directory = &mut config.performance_log.directory;
    if directory.as_os_str().is_empty() {
        return Err("performance_log.directory must be a nonempty path".into());
    }
    *directory = paths.resolve(directory);
    config.validate_request_artifact()?;
    Ok(config)
}
