use std::fmt::Write as _;

use serde::Serialize;
use serde_yaml::{Mapping, Value};

use super::{
    CacheCatalogConfig, ClientIdentityConfig, CostAnalysisConfig, DatabaseIoConfig,
    DeploymentConfig, DownstreamSecretMode, EvidenceWriterConfig, IdConfig, MetricsConfig,
    OutboundHttpConfig, PrometheusConfig, ProxyRequestConfig, RedisConfig, RequestArtifactConfig,
    RequestArtifactLocalBackendConfig, RequestArtifactS3BackendConfig, RuntimeStateConfig,
    ShutdownConfig, WalletConfig, paths::ConfigPaths,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldSensitivity {
    Public,
    Secret,
    SensitiveLocator,
    CredentialUrl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldRequirement {
    Optional,
    Required,
    RequiredForArtifactS3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldActivity {
    Always,
    RedisConfigured,
    ArtifactLocal,
    ArtifactS3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultOrigin {
    None,
    Code,
    Derived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceVisibility {
    Visible,
    CommentedVariant,
    HiddenAlias,
}

pub struct ConfigDefaultContext<'a> {
    pub paths: &'a ConfigPaths,
}

pub type DefaultProvider = fn(&ConfigDefaultContext<'_>) -> Value;

pub struct FieldSpec {
    pub path: &'static str,
    pub canonical_path: &'static str,
    pub default_origin: DefaultOrigin,
    pub default_provider: Option<DefaultProvider>,
    pub sensitivity: FieldSensitivity,
    pub requirement: FieldRequirement,
    pub activity: FieldActivity,
    pub environment: Option<&'static str>,
    pub description: &'static str,
    pub reference_visibility: ReferenceVisibility,
}

impl FieldSpec {
    pub fn is_alias(&self) -> bool {
        self.path != self.canonical_path
    }

    pub fn active_by_default(&self) -> bool {
        matches!(
            self.activity,
            FieldActivity::Always | FieldActivity::ArtifactLocal
        )
    }

    pub fn active_for(&self, artifact_s3: bool, redis_configured: bool) -> bool {
        match self.activity {
            FieldActivity::Always => true,
            FieldActivity::RedisConfigured => redis_configured,
            FieldActivity::ArtifactLocal => !artifact_s3,
            FieldActivity::ArtifactS3 => artifact_s3,
        }
    }
}

pub struct ConfigSpec;

impl ConfigSpec {
    pub fn fields() -> &'static [FieldSpec] {
        FIELDS
    }

    pub fn canonical_fields() -> impl Iterator<Item = &'static FieldSpec> {
        FIELDS.iter().filter(|field| !field.is_alias())
    }

    pub fn field(path: &str) -> Option<&'static FieldSpec> {
        FIELDS.iter().find(|field| field.path == path)
    }

    pub fn default_document(paths: &ConfigPaths) -> Value {
        let context = ConfigDefaultContext { paths };
        let mut root = Value::Mapping(Mapping::new());
        for field in Self::canonical_fields() {
            if !field.active_by_default() {
                continue;
            }
            let Some(provider) = field.default_provider else {
                continue;
            };
            insert_path(&mut root, field.path, provider(&context));
        }
        root
    }

    pub fn default_yaml(paths: &ConfigPaths) -> Result<String, serde_yaml::Error> {
        serde_yaml::to_string(&Self::default_document(paths))
    }

    pub fn reference_yaml() -> String {
        let paths = ConfigPaths::new("/data/cyder/config/config.yaml");
        let context = ConfigDefaultContext { paths: &paths };
        let mut output = String::from(
            "# Cyder reference configuration. Generated from ConfigSpec; do not edit this tracked copy.\n\
# Copy this output to the selected config.yaml, replace every REPLACE_* placeholder,\n\
# restrict file permissions, then run `cyder-api check config`.\n\
# Runtime priority: code defaults < selected config.yaml < five allowlisted CYDER_* variables.\n\
# This file is documentation only and is never an implicit runtime source.\n\
# Generate jwt_secret with `openssl rand -base64 48`.\n\
# Generate secret_encryption.encryption_key with `openssl rand -hex 32`.\n\n",
        );

        let main_fields = Self::canonical_fields()
            .filter(|field| field.reference_visibility == ReferenceVisibility::Visible)
            .filter(|field| field.active_for(false, false))
            .map(|field| (field, reference_value(field, &context)))
            .collect::<Vec<_>>();
        render_reference_fields(&mut output, &main_fields, false);

        output.push_str(
            "\n# Optional Redis configuration. Replace the `redis: null` field above with this mapping.\n",
        );
        let redis_fields = Self::canonical_fields()
            .filter(|field| field.activity == FieldActivity::RedisConfigured)
            .map(|field| (field, reference_value(field, &context)))
            .collect::<Vec<_>>();
        render_reference_fields(&mut output, &redis_fields, true);

        output.push_str(
            "\n# Alternative S3 Artifact backend. Replace the entire request_artifact.backend mapping above.\n",
        );
        let artifact_type = Self::field("request_artifact.backend.type")
            .expect("Artifact discriminator must exist in ConfigSpec");
        let mut s3_fields = vec![(artifact_type, Value::String("S3".to_string()))];
        s3_fields.extend(
            Self::canonical_fields()
                .filter(|field| field.activity == FieldActivity::ArtifactS3)
                .map(|field| (field, reference_value(field, &context))),
        );
        render_reference_fields(&mut output, &s3_fields, true);
        output
    }
}

fn reference_value(field: &FieldSpec, context: &ConfigDefaultContext<'_>) -> Value {
    match field.path {
        "jwt_secret" => Value::String("REPLACE_ME".to_string()),
        "secret_encryption.encryption_key" => {
            Value::String("REPLACE_WITH_64_HEX_CHARACTERS".to_string())
        }
        "request_artifact.backend.endpoint_url" => {
            Value::String("REPLACE_WITH_S3_ENDPOINT_URL".to_string())
        }
        "request_artifact.backend.region" => Value::String("REPLACE_WITH_S3_REGION".to_string()),
        "request_artifact.backend.bucket" => {
            Value::String("REPLACE_WITH_DEDICATED_S3_BUCKET".to_string())
        }
        "request_artifact.backend.key_prefix" => Value::Null,
        "request_artifact.backend.access_key_id" => {
            Value::String("REPLACE_WITH_S3_ACCESS_KEY_ID".to_string())
        }
        "request_artifact.backend.secret_access_key" => {
            Value::String("REPLACE_WITH_S3_SECRET_ACCESS_KEY".to_string())
        }
        _ => field
            .default_provider
            .map(|provider| provider(context))
            .unwrap_or(Value::Null),
    }
}

fn render_reference_fields(output: &mut String, fields: &[(&FieldSpec, Value)], commented: bool) {
    let mut open_parents = Vec::<&str>::new();
    for (field, value) in fields {
        let segments = field.path.split('.').collect::<Vec<_>>();
        let parents = &segments[..segments.len() - 1];
        let common = open_parents
            .iter()
            .zip(parents.iter())
            .take_while(|(left, right)| left == right)
            .count();
        for (depth, parent) in parents.iter().enumerate().skip(common) {
            render_reference_line(output, depth, &format!("{parent}:"), commented);
        }
        open_parents = parents.to_vec();

        let depth = parents.len();
        let mut metadata = format!("# Field: {} — {}", field.path, field.description);
        if let Some(environment) = field.environment {
            write!(metadata, "; environment override: {environment}")
                .expect("writing to String cannot fail");
        }
        if matches!(field.requirement, FieldRequirement::Required) {
            metadata.push_str("; required before serve");
        } else if matches!(field.requirement, FieldRequirement::RequiredForArtifactS3) {
            metadata.push_str("; required when the S3 backend is selected");
        }
        render_reference_line(output, depth, &metadata, commented);
        let leaf = segments.last().expect("field paths have a leaf");
        let rendered = serde_yaml::to_string(value)
            .expect("ConfigSpec reference values must serialize")
            .trim()
            .to_string();
        render_reference_line(output, depth, &format!("{leaf}: {rendered}"), commented);
    }
}

fn render_reference_line(output: &mut String, depth: usize, content: &str, commented: bool) {
    if commented {
        output.push_str("# ");
    }
    for _ in 0..depth {
        output.push_str("  ");
    }
    output.push_str(content);
    output.push('\n');
}

fn yaml<T: Serialize>(value: T) -> Value {
    serde_yaml::to_value(value).expect("configuration defaults must serialize")
}

fn insert_path(root: &mut Value, path: &str, value: Value) {
    let mut current = root;
    let mut segments = path.split('.').peekable();
    while let Some(segment) = segments.next() {
        let mapping = current
            .as_mapping_mut()
            .expect("configuration spec paths must only traverse mappings");
        let key = Value::String(segment.to_string());
        if segments.peek().is_none() {
            mapping.insert(key, value);
            return;
        }
        current = mapping
            .entry(key)
            .or_insert_with(|| Value::Mapping(Mapping::new()));
    }
}

macro_rules! provider {
    ($name:ident, $expression:expr) => {
        fn $name(_: &ConfigDefaultContext<'_>) -> Value {
            yaml($expression)
        }
    };
}

provider!(default_host, "0.0.0.0");
provider!(default_port, 8000_u16);
provider!(default_proxy, Option::<String>::None);
provider!(default_log_level, "info");
provider!(default_timezone, Option::<String>::None);
provider!(
    default_wallet_currency,
    WalletConfig::default().default_currency
);
provider!(default_max_body_size, 100_usize * 1024 * 1024);
provider!(default_metrics_enabled, MetricsConfig::default().enabled);
provider!(
    default_metrics_rollup_bucket_seconds,
    MetricsConfig::default().rollup_bucket_seconds
);
provider!(
    default_metrics_ingest_batch_size,
    MetricsConfig::default().ingest_batch_size
);
provider!(
    default_metrics_reconciliation_batch_size,
    MetricsConfig::default().reconciliation_batch_size
);
provider!(
    default_metrics_provider_runtime_default_window_seconds,
    MetricsConfig::default().provider_runtime_default_window_seconds
);
provider!(
    default_metrics_request_record_query_fallback_enabled,
    MetricsConfig::default().request_record_query_fallback_enabled
);
provider!(
    default_metrics_reconciliation_worker_interval_seconds,
    MetricsConfig::default().reconciliation_worker_interval_seconds
);
provider!(
    default_metrics_reconciliation_worker_recent_window_seconds,
    MetricsConfig::default().reconciliation_worker_recent_window_seconds
);
provider!(
    default_metrics_reconciliation_worker_safety_lag_seconds,
    MetricsConfig::default().reconciliation_worker_safety_lag_seconds
);
provider!(
    default_prometheus_enabled,
    PrometheusConfig::default().enabled
);
provider!(default_prometheus_secret, Option::<String>::None);
provider!(
    default_cost_analysis_reconciliation_batch_size,
    CostAnalysisConfig::default().reconciliation_batch_size
);
provider!(
    default_cost_analysis_reconciliation_worker_interval_seconds,
    CostAnalysisConfig::default().reconciliation_worker_interval_seconds
);
provider!(
    default_cost_analysis_reconciliation_safety_lag_seconds,
    CostAnalysisConfig::default().reconciliation_safety_lag_seconds
);
provider!(
    default_evidence_writer_queue_capacity,
    EvidenceWriterConfig::default().queue_capacity
);
provider!(
    default_evidence_writer_max_admission_waiters,
    EvidenceWriterConfig::default().max_admission_waiters
);
provider!(
    default_evidence_writer_admission_wait_timeout_ms,
    EvidenceWriterConfig::default().admission_wait_timeout_ms
);
provider!(
    default_evidence_writer_max_buffered_bytes,
    EvidenceWriterConfig::default().max_buffered_bytes
);
provider!(
    default_evidence_writer_max_persist_attempts,
    EvidenceWriterConfig::default().max_persist_attempts
);
provider!(
    default_evidence_writer_retry_initial_backoff_ms,
    EvidenceWriterConfig::default().retry_initial_backoff_ms
);
provider!(
    default_evidence_writer_retry_max_backoff_ms,
    EvidenceWriterConfig::default().retry_max_backoff_ms
);
provider!(default_artifact_backend_type, "LOCAL");
provider!(
    default_artifact_local_root,
    RequestArtifactLocalBackendConfig::default().root
);
provider!(
    default_artifact_local_min_free_bytes,
    RequestArtifactLocalBackendConfig::default().min_free_bytes
);
provider!(
    default_artifact_local_min_free_percent,
    RequestArtifactLocalBackendConfig::default().min_free_percent
);
provider!(
    default_artifact_s3_connect_timeout_seconds,
    RequestArtifactS3BackendConfig::default_timeouts().0
);
provider!(
    default_artifact_s3_operation_attempt_timeout_seconds,
    RequestArtifactS3BackendConfig::default_timeouts().1
);
provider!(
    default_artifact_s3_operation_timeout_seconds,
    RequestArtifactS3BackendConfig::default_timeouts().2
);
provider!(
    default_artifact_s3_stream_idle_timeout_seconds,
    RequestArtifactS3BackendConfig::default_timeouts().3
);
provider!(
    default_artifact_queue_capacity,
    RequestArtifactConfig::default().queue_capacity
);
provider!(
    default_artifact_worker_concurrency,
    RequestArtifactConfig::default().worker_concurrency
);
provider!(
    default_artifact_max_buffered_plaintext_bytes,
    RequestArtifactConfig::default().max_buffered_plaintext_bytes
);
provider!(
    default_artifact_completion_timeout_seconds,
    RequestArtifactConfig::default().completion_timeout_seconds
);
provider!(
    default_artifact_shutdown_drain_timeout_seconds,
    RequestArtifactConfig::default().shutdown_drain_timeout_seconds
);
provider!(
    default_artifact_orphan_grace_seconds,
    RequestArtifactConfig::default().orphan_grace_seconds
);
provider!(
    default_artifact_reconcile_interval_seconds,
    RequestArtifactConfig::default().reconcile_interval_seconds
);
provider!(
    default_artifact_reconcile_batch_size,
    RequestArtifactConfig::default().reconcile_batch_size
);
provider!(default_db_pool_size, 5_u32);
provider!(
    default_database_io_max_waiters,
    DatabaseIoConfig::default().max_waiters
);
provider!(
    default_database_io_queue_wait_timeout_seconds,
    DatabaseIoConfig::default().queue_wait_timeout_seconds
);
provider!(
    default_database_io_operation_deadline_seconds,
    DatabaseIoConfig::default().operation_deadline_seconds
);
provider!(
    default_database_io_sqlite_busy_timeout_seconds,
    DatabaseIoConfig::default().sqlite_busy_timeout_seconds
);
provider!(default_redis, Option::<String>::None);
provider!(default_redis_url, RedisConfig::default().url);
provider!(default_redis_pool_size, RedisConfig::default().pool_size);
provider!(default_redis_key_prefix, RedisConfig::default().key_prefix);
provider!(default_deployment_mode, DeploymentConfig::default().mode);
provider!(default_manager_auth_browser_origin, Option::<String>::None);
provider!(
    default_client_identity_trusted_proxy_cidrs,
    ClientIdentityConfig::default().trusted_proxy_cidrs
);
provider!(
    default_client_identity_max_forwarded_hops,
    ClientIdentityConfig::default().max_forwarded_hops
);
provider!(default_id_worker_id, IdConfig::default().worker_id);
provider!(
    default_outbound_http_connect_timeout_seconds,
    OutboundHttpConfig::default().connect_timeout_seconds
);
provider!(
    default_outbound_http_auxiliary_total_timeout_seconds,
    OutboundHttpConfig::default().auxiliary_total_timeout_seconds
);
provider!(
    default_shutdown_request_grace_seconds,
    ShutdownConfig::default().request_grace_seconds
);
provider!(
    default_shutdown_force_cancel_grace_seconds,
    ShutdownConfig::default().force_cancel_grace_seconds
);
provider!(
    default_shutdown_total_timeout_seconds,
    ShutdownConfig::default().total_timeout_seconds
);
provider!(
    default_proxy_request_send_seconds,
    ProxyRequestConfig::default().timeouts.request_send_seconds
);
provider!(
    default_proxy_first_byte_seconds,
    ProxyRequestConfig::default().timeouts.first_byte_seconds
);
provider!(
    default_proxy_response_idle_seconds,
    ProxyRequestConfig::default().timeouts.response_idle_seconds
);
provider!(
    default_proxy_total_seconds,
    ProxyRequestConfig::default().timeouts.total_seconds
);
provider!(
    default_proxy_upstream_error_body_limit_bytes,
    ProxyRequestConfig::default().upstream_error_body_limit_bytes
);
provider!(
    default_proxy_non_stream_raw_body_limit_bytes,
    ProxyRequestConfig::default()
        .non_stream_response
        .raw_body_limit_bytes
);
provider!(
    default_proxy_non_stream_decoded_body_limit_bytes,
    ProxyRequestConfig::default()
        .non_stream_response
        .decoded_body_limit_bytes
);
provider!(
    default_proxy_sse_line_limit_bytes,
    ProxyRequestConfig::default().sse_response.line_limit_bytes
);
provider!(
    default_proxy_sse_event_limit_bytes,
    ProxyRequestConfig::default().sse_response.event_limit_bytes
);
provider!(
    default_proxy_sse_buffer_limit_bytes,
    ProxyRequestConfig::default()
        .sse_response
        .buffer_limit_bytes
);
provider!(
    default_proxy_sse_frame_count_limit,
    ProxyRequestConfig::default().sse_response.frame_count_limit
);
provider!(
    default_proxy_sse_upstream_body_limit_bytes,
    ProxyRequestConfig::default()
        .sse_response
        .upstream_body_limit_bytes
);
provider!(
    default_proxy_sse_downstream_body_limit_bytes,
    ProxyRequestConfig::default()
        .sse_response
        .downstream_body_limit_bytes
);
provider!(
    default_proxy_image_max_in_flight,
    ProxyRequestConfig::default().image_generation.max_in_flight
);
provider!(
    default_proxy_image_sse_line_limit_bytes,
    ProxyRequestConfig::default()
        .image_generation
        .sse_framing
        .line_limit_bytes
);
provider!(
    default_proxy_image_sse_event_limit_bytes,
    ProxyRequestConfig::default()
        .image_generation
        .sse_framing
        .event_limit_bytes
);
provider!(
    default_proxy_image_sse_buffer_limit_bytes,
    ProxyRequestConfig::default()
        .image_generation
        .sse_framing
        .buffer_limit_bytes
);
provider!(default_cache_backend, CacheCatalogConfig::default().backend);
provider!(default_cache_ttl, CacheCatalogConfig::default().ttl);
provider!(
    default_cache_negative_ttl,
    CacheCatalogConfig::default().negative_ttl
);
provider!(
    default_cache_redis_key_prefix,
    CacheCatalogConfig::default().redis.key_prefix
);
provider!(
    default_runtime_state_backend,
    RuntimeStateConfig::default().backend
);
provider!(
    default_runtime_state_redis_key_prefix,
    RuntimeStateConfig::default().redis.key_prefix
);
provider!(
    default_runtime_state_api_key_concurrency_lease_ttl_seconds,
    RuntimeStateConfig::default()
        .redis
        .api_key_concurrency_lease_ttl_seconds
);
provider!(
    default_runtime_state_ttl_seconds,
    RuntimeStateConfig::default().redis.state_ttl_seconds
);
provider!(
    default_runtime_state_fallback_to_memory,
    RuntimeStateConfig::default().fallback_to_memory
);
provider!(
    default_secret_encryption_downstream_mode,
    DownstreamSecretMode::default()
);
provider!(
    default_secret_encryption_previous_key,
    Option::<String>::None
);

fn default_db_url(context: &ConfigDefaultContext<'_>) -> Value {
    yaml(
        context
            .paths
            .persistence
            .sqlite_db_path
            .display()
            .to_string(),
    )
}

macro_rules! field {
    ($path:literal, $default:expr, $origin:ident, $sensitivity:ident, $requirement:ident, $activity:ident, $environment:expr, $description:literal) => {
        FieldSpec {
            path: $path,
            canonical_path: $path,
            default_origin: DefaultOrigin::$origin,
            default_provider: $default,
            sensitivity: FieldSensitivity::$sensitivity,
            requirement: FieldRequirement::$requirement,
            activity: FieldActivity::$activity,
            environment: $environment,
            description: $description,
            reference_visibility: ReferenceVisibility::Visible,
        }
    };
    (variant $path:literal, $default:expr, $origin:ident, $sensitivity:ident, $requirement:ident, $activity:ident, $description:literal) => {
        FieldSpec {
            path: $path,
            canonical_path: $path,
            default_origin: DefaultOrigin::$origin,
            default_provider: $default,
            sensitivity: FieldSensitivity::$sensitivity,
            requirement: FieldRequirement::$requirement,
            activity: FieldActivity::$activity,
            environment: None,
            description: $description,
            reference_visibility: ReferenceVisibility::CommentedVariant,
        }
    };
    (alias $path:literal => $canonical:literal) => {
        FieldSpec {
            path: $path,
            canonical_path: $canonical,
            default_origin: DefaultOrigin::None,
            default_provider: None,
            sensitivity: FieldSensitivity::Public,
            requirement: FieldRequirement::Optional,
            activity: FieldActivity::Always,
            environment: None,
            description: "Legacy cache input alias accepted for compatibility",
            reference_visibility: ReferenceVisibility::HiddenAlias,
        }
    };
}

static FIELDS: &[FieldSpec] = &[
    field!(
        "host",
        Some(default_host),
        Code,
        Public,
        Optional,
        Always,
        Some("CYDER_HOST"),
        "HTTP listener host"
    ),
    field!(
        "port",
        Some(default_port),
        Code,
        Public,
        Optional,
        Always,
        Some("CYDER_PORT"),
        "HTTP listener port"
    ),
    field!(
        "jwt_secret",
        None,
        None,
        Secret,
        Required,
        Always,
        None,
        "Manager JWT root secret"
    ),
    field!(
        "db_url",
        Some(default_db_url),
        Derived,
        CredentialUrl,
        Optional,
        Always,
        None,
        "SQLite path or PostgreSQL URL"
    ),
    field!(
        "proxy",
        Some(default_proxy),
        Code,
        CredentialUrl,
        Optional,
        Always,
        None,
        "Optional outbound proxy URL"
    ),
    field!(
        "log_level",
        Some(default_log_level),
        Code,
        Public,
        Optional,
        Always,
        Some("CYDER_LOG_LEVEL"),
        "Application log level"
    ),
    field!(
        "timezone",
        Some(default_timezone),
        Code,
        Public,
        Optional,
        Always,
        Some("CYDER_TIMEZONE"),
        "Optional IANA timezone"
    ),
    field!(
        "wallet.default_currency",
        Some(default_wallet_currency),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Default currency for new User wallets (USD or CNY)"
    ),
    field!(
        "max_body_size",
        Some(default_max_body_size),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Maximum downstream request body bytes"
    ),
    field!(
        "metrics.enabled",
        Some(default_metrics_enabled),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Enable persistent metrics processing"
    ),
    field!(
        "metrics.rollup_bucket_seconds",
        Some(default_metrics_rollup_bucket_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Metrics rollup bucket width; fixed at 60 seconds"
    ),
    field!(
        "metrics.ingest_batch_size",
        Some(default_metrics_ingest_batch_size),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Metrics ingest batch size"
    ),
    field!(
        "metrics.reconciliation_batch_size",
        Some(default_metrics_reconciliation_batch_size),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Metrics reconciliation batch size"
    ),
    field!(
        "metrics.provider_runtime_default_window_seconds",
        Some(default_metrics_provider_runtime_default_window_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Default provider runtime window"
    ),
    field!(
        "metrics.request_record_query_fallback_enabled",
        Some(default_metrics_request_record_query_fallback_enabled),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Allow request-record query fallback"
    ),
    field!(
        "metrics.reconciliation_worker_interval_seconds",
        Some(default_metrics_reconciliation_worker_interval_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Metrics reconciliation interval"
    ),
    field!(
        "metrics.reconciliation_worker_recent_window_seconds",
        Some(default_metrics_reconciliation_worker_recent_window_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Metrics recent reconciliation window"
    ),
    field!(
        "metrics.reconciliation_worker_safety_lag_seconds",
        Some(default_metrics_reconciliation_worker_safety_lag_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Metrics reconciliation safety lag"
    ),
    field!(
        "prometheus.enabled",
        Some(default_prometheus_enabled),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Enable current-process OpenMetrics"
    ),
    field!(
        "prometheus.secret",
        Some(default_prometheus_secret),
        Code,
        Secret,
        Optional,
        Always,
        None,
        "Optional dedicated metrics bearer secret"
    ),
    field!(
        "cost_analysis.reconciliation_batch_size",
        Some(default_cost_analysis_reconciliation_batch_size),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Cost reconciliation batch size"
    ),
    field!(
        "cost_analysis.reconciliation_worker_interval_seconds",
        Some(default_cost_analysis_reconciliation_worker_interval_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Cost reconciliation interval"
    ),
    field!(
        "cost_analysis.reconciliation_safety_lag_seconds",
        Some(default_cost_analysis_reconciliation_safety_lag_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Cost reconciliation safety lag"
    ),
    field!(
        "evidence_writer.queue_capacity",
        Some(default_evidence_writer_queue_capacity),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence writer queue capacity"
    ),
    field!(
        "evidence_writer.max_admission_waiters",
        Some(default_evidence_writer_max_admission_waiters),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence admission waiter limit"
    ),
    field!(
        "evidence_writer.admission_wait_timeout_ms",
        Some(default_evidence_writer_admission_wait_timeout_ms),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence admission timeout"
    ),
    field!(
        "evidence_writer.max_buffered_bytes",
        Some(default_evidence_writer_max_buffered_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence memory budget"
    ),
    field!(
        "evidence_writer.max_persist_attempts",
        Some(default_evidence_writer_max_persist_attempts),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence persistence attempt limit"
    ),
    field!(
        "evidence_writer.retry_initial_backoff_ms",
        Some(default_evidence_writer_retry_initial_backoff_ms),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence initial retry backoff"
    ),
    field!(
        "evidence_writer.retry_max_backoff_ms",
        Some(default_evidence_writer_retry_max_backoff_ms),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Evidence maximum retry backoff"
    ),
    field!(
        "request_artifact.backend.type",
        Some(default_artifact_backend_type),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact backend discriminator"
    ),
    field!(
        "request_artifact.backend.root",
        Some(default_artifact_local_root),
        Derived,
        SensitiveLocator,
        Optional,
        ArtifactLocal,
        None,
        "Local Artifact root"
    ),
    field!(
        "request_artifact.backend.min_free_bytes",
        Some(default_artifact_local_min_free_bytes),
        Code,
        Public,
        Optional,
        ArtifactLocal,
        None,
        "Local Artifact free-byte reserve"
    ),
    field!(
        "request_artifact.backend.min_free_percent",
        Some(default_artifact_local_min_free_percent),
        Code,
        Public,
        Optional,
        ArtifactLocal,
        None,
        "Local Artifact free-percent reserve"
    ),
    field!(variant "request_artifact.backend.endpoint_url", None, None, SensitiveLocator, RequiredForArtifactS3, ArtifactS3, "S3 endpoint URL"),
    field!(variant "request_artifact.backend.region", None, None, SensitiveLocator, RequiredForArtifactS3, ArtifactS3, "S3 region"),
    field!(variant "request_artifact.backend.bucket", None, None, SensitiveLocator, RequiredForArtifactS3, ArtifactS3, "Dedicated S3 bucket"),
    field!(variant "request_artifact.backend.key_prefix", None, None, SensitiveLocator, Optional, ArtifactS3, "Dedicated S3 key prefix"),
    field!(variant "request_artifact.backend.access_key_id", None, None, Secret, RequiredForArtifactS3, ArtifactS3, "S3 access key id"),
    field!(variant "request_artifact.backend.secret_access_key", None, None, Secret, RequiredForArtifactS3, ArtifactS3, "S3 secret access key"),
    field!(variant "request_artifact.backend.connect_timeout_seconds", Some(default_artifact_s3_connect_timeout_seconds), Code, Public, Optional, ArtifactS3, "S3 connection timeout"),
    field!(variant "request_artifact.backend.operation_attempt_timeout_seconds", Some(default_artifact_s3_operation_attempt_timeout_seconds), Code, Public, Optional, ArtifactS3, "S3 attempt timeout"),
    field!(variant "request_artifact.backend.operation_timeout_seconds", Some(default_artifact_s3_operation_timeout_seconds), Code, Public, Optional, ArtifactS3, "S3 operation timeout"),
    field!(variant "request_artifact.backend.stream_idle_timeout_seconds", Some(default_artifact_s3_stream_idle_timeout_seconds), Code, Public, Optional, ArtifactS3, "S3 stream idle timeout"),
    field!(
        "request_artifact.queue_capacity",
        Some(default_artifact_queue_capacity),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact queue capacity"
    ),
    field!(
        "request_artifact.worker_concurrency",
        Some(default_artifact_worker_concurrency),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact worker concurrency"
    ),
    field!(
        "request_artifact.max_buffered_plaintext_bytes",
        Some(default_artifact_max_buffered_plaintext_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact plaintext memory budget"
    ),
    field!(
        "request_artifact.completion_timeout_seconds",
        Some(default_artifact_completion_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact completion timeout"
    ),
    field!(
        "request_artifact.shutdown_drain_timeout_seconds",
        Some(default_artifact_shutdown_drain_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact shutdown drain timeout"
    ),
    field!(
        "request_artifact.orphan_grace_seconds",
        Some(default_artifact_orphan_grace_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact orphan grace period"
    ),
    field!(
        "request_artifact.reconcile_interval_seconds",
        Some(default_artifact_reconcile_interval_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact reconciliation interval"
    ),
    field!(
        "request_artifact.reconcile_batch_size",
        Some(default_artifact_reconcile_batch_size),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Artifact reconciliation batch size"
    ),
    field!(
        "db_pool_size",
        Some(default_db_pool_size),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Database pool size"
    ),
    field!(
        "database_io.max_waiters",
        Some(default_database_io_max_waiters),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Database queue waiter limit"
    ),
    field!(
        "database_io.queue_wait_timeout_seconds",
        Some(default_database_io_queue_wait_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Database queue wait timeout"
    ),
    field!(
        "database_io.operation_deadline_seconds",
        Some(default_database_io_operation_deadline_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Database operation deadline"
    ),
    field!(
        "database_io.sqlite_busy_timeout_seconds",
        Some(default_database_io_sqlite_busy_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SQLite busy timeout"
    ),
    field!(
        "redis",
        Some(default_redis),
        Code,
        CredentialUrl,
        Optional,
        Always,
        None,
        "Optional Redis configuration"
    ),
    field!(variant "redis.url", Some(default_redis_url), Code, CredentialUrl, Optional, RedisConfigured, "Redis connection URL"),
    field!(variant "redis.pool_size", Some(default_redis_pool_size), Code, Public, Optional, RedisConfigured, "Redis pool size"),
    field!(variant "redis.key_prefix", Some(default_redis_key_prefix), Code, Public, Optional, RedisConfigured, "Redis key prefix"),
    field!(
        "deployment.mode",
        Some(default_deployment_mode),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Deployment mode"
    ),
    field!(
        "manager_auth.browser_origin",
        Some(default_manager_auth_browser_origin),
        Code,
        Public,
        Optional,
        Always,
        Some("CYDER_MANAGER_AUTH_BROWSER_ORIGIN"),
        "Manager browser origin"
    ),
    field!(
        "client_identity.trusted_proxy_cidrs",
        Some(default_client_identity_trusted_proxy_cidrs),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Trusted reverse proxy networks"
    ),
    field!(
        "client_identity.max_forwarded_hops",
        Some(default_client_identity_max_forwarded_hops),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Maximum forwarding chain length"
    ),
    field!(
        "id.worker_id",
        Some(default_id_worker_id),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Reserved Snowflake worker id"
    ),
    field!(
        "outbound_http.connect_timeout_seconds",
        Some(default_outbound_http_connect_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Outbound connection timeout"
    ),
    field!(
        "outbound_http.auxiliary_total_timeout_seconds",
        Some(default_outbound_http_auxiliary_total_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Auxiliary request total timeout"
    ),
    field!(
        "shutdown.request_grace_seconds",
        Some(default_shutdown_request_grace_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Natural completion grace for dispatched requests"
    ),
    field!(
        "shutdown.force_cancel_grace_seconds",
        Some(default_shutdown_force_cancel_grace_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Forced request cancellation convergence grace"
    ),
    field!(
        "shutdown.total_timeout_seconds",
        Some(default_shutdown_total_timeout_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Global shutdown hard timeout"
    ),
    field!(
        "proxy_request.timeouts.request_send_seconds",
        Some(default_proxy_request_send_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Proxy request send timeout"
    ),
    field!(
        "proxy_request.timeouts.first_byte_seconds",
        Some(default_proxy_first_byte_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Proxy first-byte timeout"
    ),
    field!(
        "proxy_request.timeouts.response_idle_seconds",
        Some(default_proxy_response_idle_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Proxy response idle timeout"
    ),
    field!(
        "proxy_request.timeouts.total_seconds",
        Some(default_proxy_total_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Proxy total timeout"
    ),
    field!(
        "proxy_request.upstream_error_body_limit_bytes",
        Some(default_proxy_upstream_error_body_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Upstream error body limit"
    ),
    field!(
        "proxy_request.non_stream_response.raw_body_limit_bytes",
        Some(default_proxy_non_stream_raw_body_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Non-stream raw body limit"
    ),
    field!(
        "proxy_request.non_stream_response.decoded_body_limit_bytes",
        Some(default_proxy_non_stream_decoded_body_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Non-stream decoded body limit"
    ),
    field!(
        "proxy_request.sse_response.line_limit_bytes",
        Some(default_proxy_sse_line_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SSE line limit"
    ),
    field!(
        "proxy_request.sse_response.event_limit_bytes",
        Some(default_proxy_sse_event_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SSE event limit"
    ),
    field!(
        "proxy_request.sse_response.buffer_limit_bytes",
        Some(default_proxy_sse_buffer_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SSE buffer limit"
    ),
    field!(
        "proxy_request.sse_response.frame_count_limit",
        Some(default_proxy_sse_frame_count_limit),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SSE frame count limit"
    ),
    field!(
        "proxy_request.sse_response.upstream_body_limit_bytes",
        Some(default_proxy_sse_upstream_body_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SSE upstream body limit"
    ),
    field!(
        "proxy_request.sse_response.downstream_body_limit_bytes",
        Some(default_proxy_sse_downstream_body_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "SSE downstream body limit"
    ),
    field!(
        "proxy_request.image_generation.max_in_flight",
        Some(default_proxy_image_max_in_flight),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Process-local image generation concurrency limit"
    ),
    field!(
        "proxy_request.image_generation.sse_framing.line_limit_bytes",
        Some(default_proxy_image_sse_line_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Image SSE line limit"
    ),
    field!(
        "proxy_request.image_generation.sse_framing.event_limit_bytes",
        Some(default_proxy_image_sse_event_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Image SSE event limit"
    ),
    field!(
        "proxy_request.image_generation.sse_framing.buffer_limit_bytes",
        Some(default_proxy_image_sse_buffer_limit_bytes),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Image SSE parser buffer limit"
    ),
    field!(
        "cache.catalog.backend",
        Some(default_cache_backend),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Catalog cache backend"
    ),
    field!(
        "cache.catalog.ttl",
        Some(default_cache_ttl),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Catalog cache TTL"
    ),
    field!(
        "cache.catalog.negative_ttl",
        Some(default_cache_negative_ttl),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Catalog negative-cache TTL"
    ),
    field!(
        "cache.catalog.redis.key_prefix",
        Some(default_cache_redis_key_prefix),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Catalog Redis key prefix"
    ),
    field!(alias "cache.backend" => "cache.catalog.backend"),
    field!(alias "cache.ttl" => "cache.catalog.ttl"),
    field!(alias "cache.negative_ttl" => "cache.catalog.negative_ttl"),
    field!(alias "cache.redis.key_prefix" => "cache.catalog.redis.key_prefix"),
    field!(
        "runtime_state.backend",
        Some(default_runtime_state_backend),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Runtime state backend"
    ),
    field!(
        "runtime_state.redis.key_prefix",
        Some(default_runtime_state_redis_key_prefix),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Runtime-state Redis prefix"
    ),
    field!(
        "runtime_state.redis.api_key_concurrency_lease_ttl_seconds",
        Some(default_runtime_state_api_key_concurrency_lease_ttl_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "API-key concurrency lease TTL"
    ),
    field!(
        "runtime_state.redis.state_ttl_seconds",
        Some(default_runtime_state_ttl_seconds),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Runtime-state TTL"
    ),
    field!(
        "runtime_state.fallback_to_memory",
        Some(default_runtime_state_fallback_to_memory),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Allow runtime-state memory fallback"
    ),
    field!(
        "secret_encryption.downstream_mode",
        Some(default_secret_encryption_downstream_mode),
        Code,
        Public,
        Optional,
        Always,
        None,
        "Downstream secret storage mode"
    ),
    field!(
        "secret_encryption.encryption_key",
        None,
        None,
        Secret,
        Required,
        Always,
        None,
        "Current 32-byte encryption key"
    ),
    field!(
        "secret_encryption.previous_encryption_key",
        Some(default_secret_encryption_previous_key),
        Code,
        Secret,
        Optional,
        Always,
        None,
        "Previous encryption key during rotation"
    ),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn schema_coverage_has_one_spec_per_canonical_leaf_and_all_variants() {
        let paths = ConfigPaths::for_test(env!("CARGO_MANIFEST_DIR"));
        let canonical = ConfigSpec::canonical_fields()
            .map(|field| field.path)
            .collect::<BTreeSet<_>>();
        assert_eq!(canonical.len(), ConfigSpec::canonical_fields().count());
        assert_eq!(canonical.len(), 100);

        for required in [
            "jwt_secret",
            "secret_encryption.encryption_key",
            "request_artifact.backend.root",
            "request_artifact.backend.endpoint_url",
            "request_artifact.backend.access_key_id",
            "request_artifact.backend.secret_access_key",
            "redis.url",
            "cache.catalog.redis.key_prefix",
            "shutdown.request_grace_seconds",
            "shutdown.force_cancel_grace_seconds",
            "shutdown.total_timeout_seconds",
            "proxy_request.image_generation.max_in_flight",
            "proxy_request.image_generation.sse_framing.line_limit_bytes",
            "proxy_request.image_generation.sse_framing.event_limit_bytes",
            "proxy_request.image_generation.sse_framing.buffer_limit_bytes",
        ] {
            assert!(canonical.contains(required), "missing spec for {required}");
        }

        let document = ConfigSpec::default_document(&paths);
        assert!(document.get("jwt_secret").is_none());
        assert!(
            document["secret_encryption"]
                .get("encryption_key")
                .is_none()
        );
        assert_eq!(document["request_artifact"]["backend"]["type"], "LOCAL");
        assert!(
            document["request_artifact"]["backend"]
                .get("endpoint_url")
                .is_none()
        );
        assert!(document["redis"].is_null());
        assert_eq!(document["wallet"]["default_currency"], "USD");
        assert_eq!(
            ConfigSpec::field("wallet.default_currency")
                .unwrap()
                .environment,
            None
        );
    }

    #[test]
    fn environment_aliases_are_the_exact_five_field_allowlist() {
        let aliases = ConfigSpec::canonical_fields()
            .filter_map(|field| field.environment.map(|name| (name, field.path)))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            aliases,
            BTreeSet::from([
                ("CYDER_HOST", "host"),
                ("CYDER_LOG_LEVEL", "log_level"),
                (
                    "CYDER_MANAGER_AUTH_BROWSER_ORIGIN",
                    "manager_auth.browser_origin"
                ),
                ("CYDER_PORT", "port"),
                ("CYDER_TIMEZONE", "timezone"),
            ])
        );
    }

    #[test]
    fn required_and_sensitive_metadata_cover_stable_and_conditional_secrets() {
        for path in ["jwt_secret", "secret_encryption.encryption_key"] {
            let field = ConfigSpec::field(path).unwrap();
            assert_eq!(field.requirement, FieldRequirement::Required);
            assert_eq!(field.sensitivity, FieldSensitivity::Secret);
            assert!(field.default_provider.is_none());
        }

        for path in [
            "request_artifact.backend.endpoint_url",
            "request_artifact.backend.region",
            "request_artifact.backend.bucket",
            "request_artifact.backend.access_key_id",
            "request_artifact.backend.secret_access_key",
        ] {
            let field = ConfigSpec::field(path).unwrap();
            assert_eq!(field.requirement, FieldRequirement::RequiredForArtifactS3);
            assert_eq!(field.activity, FieldActivity::ArtifactS3);
        }
    }

    #[test]
    fn final_config_and_jwt_secret_debug_and_safe_serialization_never_echo_canary() {
        const JWT_CANARY: &str = "jwt-canary-task-one-0123456789-unique";
        let paths = ConfigPaths::for_test(env!("CARGO_MANIFEST_DIR"));
        let mut document = ConfigSpec::default_document(&paths);
        document["jwt_secret"] = Value::String(JWT_CANARY.to_string());
        document["secret_encryption"]["encryption_key"] =
            Value::String(crate::config::test_support::TEST_ENCRYPTION_KEY.to_string());
        let config: crate::config::FinalConfig =
            serde_yaml::from_value(document).expect("explicit valid config must deserialize");

        assert_eq!(config.jwt_secret.expose(), JWT_CANARY);
        for output in [
            format!("{config:?}"),
            serde_yaml::to_string(&config).expect("safe YAML serialization must succeed"),
            serde_json::to_string(&config).expect("safe JSON serialization must succeed"),
        ] {
            assert!(
                !output.contains(JWT_CANARY),
                "secret leaked through {output}"
            );
        }

        let malformed = format!("nested: {JWT_CANARY}\n");
        let error = serde_yaml::from_str::<crate::config::JwtSecret>(&malformed)
            .expect_err("non-string JWT secret must fail")
            .to_string();
        assert_eq!(error, "jwt_secret must be a string");
        assert!(!error.contains(JWT_CANARY));
    }

    #[test]
    fn tracked_reference_is_byte_identical_and_covers_every_canonical_field() {
        let rendered = ConfigSpec::reference_yaml();
        let tracked = include_str!("../../../config.example.yaml");
        assert_eq!(tracked.as_bytes(), rendered.as_bytes());
        assert!(rendered.ends_with('\n'));
        assert!(!rendered.contains('\r'));

        for field in ConfigSpec::canonical_fields() {
            assert!(
                rendered.contains(&format!("Field: {} —", field.path)),
                "reference output is missing {}",
                field.path
            );
        }
        for alias in ConfigSpec::fields().iter().filter(|field| field.is_alias()) {
            assert!(
                !rendered.contains(&format!("Field: {} —", alias.path)),
                "input-only alias must not become a reference field: {}",
                alias.path
            );
        }
    }

    #[test]
    fn reference_main_document_matches_typed_defaults_and_uses_unusable_secret_placeholders() {
        let reference = ConfigSpec::reference_yaml();
        let document: Value = serde_yaml::from_str(&reference)
            .expect("reference YAML must have a valid main mapping");
        let paths = ConfigPaths::new("/data/cyder/config/config.yaml");
        let context = ConfigDefaultContext { paths: &paths };

        for field in ConfigSpec::canonical_fields()
            .filter(|field| field.reference_visibility == ReferenceVisibility::Visible)
            .filter(|field| field.active_for(false, false))
            .filter(|field| !matches!(field.requirement, FieldRequirement::Required))
        {
            let Some(provider) = field.default_provider else {
                continue;
            };
            assert_eq!(
                reference_value_at_path(&document, field.path),
                Some(&provider(&context)),
                "reference default drifted for {}",
                field.path
            );
        }
        assert_eq!(document["jwt_secret"], "REPLACE_ME");
        assert_eq!(
            document["secret_encryption"]["encryption_key"],
            "REPLACE_WITH_64_HEX_CHARACTERS"
        );
        assert!(reference.contains("openssl rand -base64 48"));
        assert!(reference.contains("openssl rand -hex 32"));
        assert!(!reference.contains(crate::config::test_support::TEST_JWT_SECRET));
        assert!(!reference.contains(crate::config::test_support::TEST_ENCRYPTION_KEY));
    }

    fn reference_value_at_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
        let mut current = root;
        for segment in path.split('.') {
            current = current.get(segment)?;
        }
        Some(current)
    }
}
