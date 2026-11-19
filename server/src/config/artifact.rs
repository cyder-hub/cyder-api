use cyder_object_store::{
    OptionsError, RedactedSecret, S3StoreOptions, S3StoreOptionsInput, S3Timeouts,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeStruct};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

const fn default_request_artifact_queue_capacity() -> usize {
    256
}

const fn default_request_artifact_worker_concurrency() -> usize {
    2
}

const fn default_request_artifact_max_buffered_plaintext_bytes() -> usize {
    512 * 1024 * 1024
}

const fn default_request_artifact_completion_timeout_seconds() -> u64 {
    120
}

const fn default_request_artifact_shutdown_drain_timeout_seconds() -> u64 {
    120
}

const fn default_request_artifact_orphan_grace_seconds() -> u64 {
    3_600
}

const fn default_request_artifact_reconcile_interval_seconds() -> u64 {
    300
}

const fn default_request_artifact_reconcile_batch_size() -> usize {
    128
}

const fn default_request_artifact_min_free_bytes() -> u64 {
    1024 * 1024 * 1024
}

const fn default_request_artifact_min_free_percent() -> u8 {
    5
}

#[derive(Clone, PartialEq, Eq)]
pub struct RequestArtifactSecret(Arc<Zeroizing<String>>);

impl RequestArtifactSecret {
    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for RequestArtifactSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RequestArtifactSecret(<redacted>)")
    }
}

impl Serialize for RequestArtifactSecret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str("<redacted>")
    }
}

impl<'de> Deserialize<'de> for RequestArtifactSecret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(|value| Self(Arc::new(Zeroizing::new(value))))
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct RequestArtifactLocalBackendConfig {
    #[serde(default)]
    pub root: Option<PathBuf>,
    #[serde(default = "default_request_artifact_min_free_bytes")]
    pub min_free_bytes: u64,
    #[serde(default = "default_request_artifact_min_free_percent")]
    pub min_free_percent: u8,
}

const DEFAULT_LOCAL_ROOT: &str = "./data/artifacts";

impl Default for RequestArtifactLocalBackendConfig {
    fn default() -> Self {
        Self {
            root: Some(DEFAULT_LOCAL_ROOT.into()),
            min_free_bytes: default_request_artifact_min_free_bytes(),
            min_free_percent: default_request_artifact_min_free_percent(),
        }
    }
}

impl fmt::Debug for RequestArtifactLocalBackendConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestArtifactLocalBackendConfig")
            .field("root", &self.root.as_ref().map(|_| "<configured>"))
            .field("min_free_bytes", &self.min_free_bytes)
            .field("min_free_percent", &self.min_free_percent)
            .finish()
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct RequestArtifactS3BackendConfig {
    pub endpoint_url: RequestArtifactSecret,
    pub region: RequestArtifactSecret,
    pub bucket: RequestArtifactSecret,
    #[serde(default)]
    pub key_prefix: Option<RequestArtifactSecret>,
    pub access_key_id: RequestArtifactSecret,
    pub secret_access_key: RequestArtifactSecret,
    #[serde(default = "default_request_artifact_s3_connect_timeout_seconds")]
    pub connect_timeout_seconds: u64,
    #[serde(default = "default_request_artifact_s3_attempt_timeout_seconds")]
    pub operation_attempt_timeout_seconds: u64,
    #[serde(default = "default_request_artifact_s3_operation_timeout_seconds")]
    pub operation_timeout_seconds: u64,
    #[serde(default = "default_request_artifact_s3_stream_idle_timeout_seconds")]
    pub stream_idle_timeout_seconds: u64,
}

impl fmt::Debug for RequestArtifactS3BackendConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestArtifactS3BackendConfig")
            .field("endpoint_url", &"<redacted>")
            .field("region", &"<redacted>")
            .field("bucket", &"<redacted>")
            .field("key_prefix", &"<redacted>")
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field("connect_timeout_seconds", &self.connect_timeout_seconds)
            .field(
                "operation_attempt_timeout_seconds",
                &self.operation_attempt_timeout_seconds,
            )
            .field("operation_timeout_seconds", &self.operation_timeout_seconds)
            .field(
                "stream_idle_timeout_seconds",
                &self.stream_idle_timeout_seconds,
            )
            .finish()
    }
}

impl RequestArtifactS3BackendConfig {
    pub(crate) const fn default_timeouts() -> (u64, u64, u64, u64) {
        (
            default_request_artifact_s3_connect_timeout_seconds(),
            default_request_artifact_s3_attempt_timeout_seconds(),
            default_request_artifact_s3_operation_timeout_seconds(),
            default_request_artifact_s3_stream_idle_timeout_seconds(),
        )
    }

    pub(crate) fn object_store_options(&self) -> Result<S3StoreOptions, OptionsError> {
        S3StoreOptions::try_new(S3StoreOptionsInput {
            endpoint_url: self.endpoint_url.expose().to_string(),
            region: self.region.expose().to_string(),
            bucket: self.bucket.expose().to_string(),
            key_prefix: self
                .key_prefix
                .as_ref()
                .map_or_else(String::new, |value| value.expose().to_string()),
            access_key_id: RedactedSecret::new(self.access_key_id.expose()),
            secret_access_key: RedactedSecret::new(self.secret_access_key.expose()),
            timeouts: S3Timeouts {
                connect: Duration::from_secs(self.connect_timeout_seconds),
                operation_attempt: Duration::from_secs(self.operation_attempt_timeout_seconds),
                operation: Duration::from_secs(self.operation_timeout_seconds),
                stream_idle: Duration::from_secs(self.stream_idle_timeout_seconds),
            },
        })
    }
}

const fn default_request_artifact_s3_connect_timeout_seconds() -> u64 {
    5
}

const fn default_request_artifact_s3_attempt_timeout_seconds() -> u64 {
    30
}

const fn default_request_artifact_s3_operation_timeout_seconds() -> u64 {
    120
}

const fn default_request_artifact_s3_stream_idle_timeout_seconds() -> u64 {
    30
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum RequestArtifactBackendConfig {
    Local(RequestArtifactLocalBackendConfig),
    S3(RequestArtifactS3BackendConfig),
}

impl Default for RequestArtifactBackendConfig {
    fn default() -> Self {
        Self::Local(RequestArtifactLocalBackendConfig::default())
    }
}

impl fmt::Debug for RequestArtifactBackendConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(config) => formatter.debug_tuple("Local").field(config).finish(),
            Self::S3(config) => formatter.debug_tuple("S3").field(config).finish(),
        }
    }
}

impl Serialize for RequestArtifactBackendConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Local(config) => {
                let mut state = serializer.serialize_struct("RequestArtifactBackendConfig", 4)?;
                state.serialize_field("type", "LOCAL")?;
                state.serialize_field("root", &config.root)?;
                state.serialize_field("min_free_bytes", &config.min_free_bytes)?;
                state.serialize_field("min_free_percent", &config.min_free_percent)?;
                state.end()
            }
            Self::S3(config) => {
                let mut state = serializer.serialize_struct("RequestArtifactBackendConfig", 11)?;
                state.serialize_field("type", "S3")?;
                for field in [
                    "endpoint_url",
                    "region",
                    "bucket",
                    "key_prefix",
                    "access_key_id",
                    "secret_access_key",
                ] {
                    state.serialize_field(field, "<redacted>")?;
                }
                state
                    .serialize_field("connect_timeout_seconds", &config.connect_timeout_seconds)?;
                state.serialize_field(
                    "operation_attempt_timeout_seconds",
                    &config.operation_attempt_timeout_seconds,
                )?;
                state.serialize_field(
                    "operation_timeout_seconds",
                    &config.operation_timeout_seconds,
                )?;
                state.serialize_field(
                    "stream_idle_timeout_seconds",
                    &config.stream_idle_timeout_seconds,
                )?;
                state.end()
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequestArtifactConfig {
    #[serde(default)]
    pub backend: RequestArtifactBackendConfig,
    #[serde(default = "default_request_artifact_queue_capacity")]
    pub queue_capacity: usize,
    #[serde(default = "default_request_artifact_worker_concurrency")]
    pub worker_concurrency: usize,
    #[serde(default = "default_request_artifact_max_buffered_plaintext_bytes")]
    pub max_buffered_plaintext_bytes: usize,
    #[serde(default = "default_request_artifact_completion_timeout_seconds")]
    pub completion_timeout_seconds: u64,
    #[serde(default = "default_request_artifact_shutdown_drain_timeout_seconds")]
    pub shutdown_drain_timeout_seconds: u64,
    #[serde(default = "default_request_artifact_orphan_grace_seconds")]
    pub orphan_grace_seconds: u64,
    #[serde(default = "default_request_artifact_reconcile_interval_seconds")]
    pub reconcile_interval_seconds: u64,
    #[serde(default = "default_request_artifact_reconcile_batch_size")]
    pub reconcile_batch_size: usize,
}

impl Default for RequestArtifactConfig {
    fn default() -> Self {
        Self {
            backend: RequestArtifactBackendConfig::default(),
            queue_capacity: default_request_artifact_queue_capacity(),
            worker_concurrency: default_request_artifact_worker_concurrency(),
            max_buffered_plaintext_bytes: default_request_artifact_max_buffered_plaintext_bytes(),
            completion_timeout_seconds: default_request_artifact_completion_timeout_seconds(),
            shutdown_drain_timeout_seconds: default_request_artifact_shutdown_drain_timeout_seconds(
            ),
            orphan_grace_seconds: default_request_artifact_orphan_grace_seconds(),
            reconcile_interval_seconds: default_request_artifact_reconcile_interval_seconds(),
            reconcile_batch_size: default_request_artifact_reconcile_batch_size(),
        }
    }
}

impl fmt::Debug for RequestArtifactConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestArtifactConfig")
            .field("backend", &self.backend)
            .field("queue_capacity", &self.queue_capacity)
            .field("worker_concurrency", &self.worker_concurrency)
            .field(
                "max_buffered_plaintext_bytes",
                &self.max_buffered_plaintext_bytes,
            )
            .field(
                "completion_timeout_seconds",
                &self.completion_timeout_seconds,
            )
            .field(
                "shutdown_drain_timeout_seconds",
                &self.shutdown_drain_timeout_seconds,
            )
            .field("orphan_grace_seconds", &self.orphan_grace_seconds)
            .field(
                "reconcile_interval_seconds",
                &self.reconcile_interval_seconds,
            )
            .field("reconcile_batch_size", &self.reconcile_batch_size)
            .finish()
    }
}

impl RequestArtifactConfig {
    pub const MIN_BODY_SIZE_BYTES: usize = 1024 * 1024;
    pub const MAX_BODY_SIZE_BYTES: usize = 512 * 1024 * 1024;
    pub const MAX_QUEUE_CAPACITY: usize = 65_536;
    pub const MAX_WORKER_CONCURRENCY: usize = 32;
    pub const MAX_TIMEOUT_SECONDS: u64 = 3_600;
    pub const MIN_ORPHAN_GRACE_SECONDS: u64 = 60;
    pub const MAX_ORPHAN_GRACE_SECONDS: u64 = 604_800;
    pub const MIN_RECONCILE_INTERVAL_SECONDS: u64 = 60;
    pub const MAX_RECONCILE_INTERVAL_SECONDS: u64 = 3_600;
    pub const MAX_RECONCILE_BATCH_SIZE: usize = 4_096;
    pub const MAX_MIN_FREE_PERCENT: u8 = 50;

    pub fn validate(
        &self,
        max_body_size: usize,
        non_stream_decoded_body_limit_bytes: usize,
        image_sse_buffer_limit_bytes: usize,
    ) -> Result<(), String> {
        match &self.backend {
            RequestArtifactBackendConfig::Local(local) => {
                if let Some(root) = local.root.as_deref()
                    && !root.is_absolute()
                {
                    return Err(
                        "request_artifact.backend.root must be an absolute path".to_string()
                    );
                }
                if local.min_free_bytes == 0 {
                    return Err(
                        "request_artifact.backend.min_free_bytes must be positive".to_string()
                    );
                }
                if !(1..=Self::MAX_MIN_FREE_PERCENT).contains(&local.min_free_percent) {
                    return Err(format!(
                        "request_artifact.backend.min_free_percent must be in 1..={}",
                        Self::MAX_MIN_FREE_PERCENT
                    ));
                }
            }
            RequestArtifactBackendConfig::S3(s3) => {
                s3.object_store_options()
                    .map_err(|error| format!("request_artifact.backend is invalid: {error}"))?;
                if s3.operation_timeout_seconds > self.completion_timeout_seconds {
                    return Err(
                        "request_artifact.backend.operation_timeout_seconds must be <= request_artifact.completion_timeout_seconds"
                            .to_string(),
                    );
                }
            }
        }
        if !(Self::MIN_BODY_SIZE_BYTES..=Self::MAX_BODY_SIZE_BYTES).contains(&max_body_size) {
            return Err(format!(
                "max_body_size must be in {}..={}",
                Self::MIN_BODY_SIZE_BYTES,
                Self::MAX_BODY_SIZE_BYTES
            ));
        }
        if !(1..=Self::MAX_QUEUE_CAPACITY).contains(&self.queue_capacity) {
            return Err(format!(
                "request_artifact.queue_capacity must be in 1..={}",
                Self::MAX_QUEUE_CAPACITY
            ));
        }
        if !(1..=Self::MAX_WORKER_CONCURRENCY).contains(&self.worker_concurrency) {
            return Err(format!(
                "request_artifact.worker_concurrency must be in 1..={}",
                Self::MAX_WORKER_CONCURRENCY
            ));
        }
        let maximum_finite_capture_bytes = max_body_size
            .max(non_stream_decoded_body_limit_bytes)
            .max(image_sse_buffer_limit_bytes);
        if self.max_buffered_plaintext_bytes < maximum_finite_capture_bytes {
            return Err(
                "request_artifact.max_buffered_plaintext_bytes must be >= max(max_body_size, proxy_request.non_stream_response.decoded_body_limit_bytes, proxy_request.image_generation.sse_framing.buffer_limit_bytes)".to_string(),
            );
        }
        if matches!(&self.backend, RequestArtifactBackendConfig::S3(_)) {
            let compressed_headroom =
                crate::service::artifact::gzip_worst_case_reservation(maximum_finite_capture_bytes)
                    .and_then(|bytes| usize::try_from(bytes).ok())
                    .ok_or_else(|| {
                        "request_artifact S3 capture memory requirement overflows usize".to_string()
                    })?;
            let required_budget = maximum_finite_capture_bytes
                .checked_add(compressed_headroom)
                .ok_or_else(|| {
                    "request_artifact S3 capture memory requirement overflows usize".to_string()
                })?;
            if self.max_buffered_plaintext_bytes < required_budget {
                return Err(format!(
                    "request_artifact.max_buffered_plaintext_bytes must be >= {required_budget} for S3 to hold the largest finite plaintext capture and its gzip output"
                ));
            }
        }
        for (field, value) in [
            (
                "completion_timeout_seconds",
                self.completion_timeout_seconds,
            ),
            (
                "shutdown_drain_timeout_seconds",
                self.shutdown_drain_timeout_seconds,
            ),
        ] {
            if !(1..=Self::MAX_TIMEOUT_SECONDS).contains(&value) {
                return Err(format!(
                    "request_artifact.{field} must be in 1..={}",
                    Self::MAX_TIMEOUT_SECONDS
                ));
            }
        }
        if !(Self::MIN_ORPHAN_GRACE_SECONDS..=Self::MAX_ORPHAN_GRACE_SECONDS)
            .contains(&self.orphan_grace_seconds)
        {
            return Err(format!(
                "request_artifact.orphan_grace_seconds must be in {}..={}",
                Self::MIN_ORPHAN_GRACE_SECONDS,
                Self::MAX_ORPHAN_GRACE_SECONDS
            ));
        }
        if !(Self::MIN_RECONCILE_INTERVAL_SECONDS..=Self::MAX_RECONCILE_INTERVAL_SECONDS)
            .contains(&self.reconcile_interval_seconds)
        {
            return Err(format!(
                "request_artifact.reconcile_interval_seconds must be in {}..={}",
                Self::MIN_RECONCILE_INTERVAL_SECONDS,
                Self::MAX_RECONCILE_INTERVAL_SECONDS
            ));
        }
        if !(1..=Self::MAX_RECONCILE_BATCH_SIZE).contains(&self.reconcile_batch_size) {
            return Err(format!(
                "request_artifact.reconcile_batch_size must be in 1..={}",
                Self::MAX_RECONCILE_BATCH_SIZE
            ));
        }
        Ok(())
    }

    pub(crate) fn resolve_local_root(
        &mut self,
        paths: &super::paths::ConfigPaths,
    ) -> Result<(), String> {
        if let RequestArtifactBackendConfig::Local(local) = &mut self.backend {
            let root = local
                .root
                .as_deref()
                .unwrap_or(Path::new(DEFAULT_LOCAL_ROOT));
            if root.as_os_str().is_empty() {
                return Err("request_artifact.backend.root must be a nonempty path".into());
            }
            local.root = Some(paths.resolve(root));
        }
        Ok(())
    }

    pub(crate) fn local_backend(&self) -> Option<&RequestArtifactLocalBackendConfig> {
        match &self.backend {
            RequestArtifactBackendConfig::Local(config) => Some(config),
            RequestArtifactBackendConfig::S3(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn local_backend_mut(&mut self) -> Option<&mut RequestArtifactLocalBackendConfig> {
        match &mut self.backend {
            RequestArtifactBackendConfig::Local(config) => Some(config),
            RequestArtifactBackendConfig::S3(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn s3_backend(&self) -> Option<&RequestArtifactS3BackendConfig> {
        match &self.backend {
            RequestArtifactBackendConfig::Local(_) => None,
            RequestArtifactBackendConfig::S3(config) => Some(config),
        }
    }

    pub fn completion_timeout(&self) -> Duration {
        Duration::from_secs(self.completion_timeout_seconds)
    }

    pub fn shutdown_drain_timeout(&self) -> Duration {
        Duration::from_secs(self.shutdown_drain_timeout_seconds)
    }

    pub fn orphan_grace(&self) -> Duration {
        Duration::from_secs(self.orphan_grace_seconds)
    }

    pub fn reconcile_interval(&self) -> Duration {
        Duration::from_secs(self.reconcile_interval_seconds)
    }
}
