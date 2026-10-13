use std::{fmt::Write as _, fs, io, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{FinalConfig, RequestArtifactBackendConfig, paths::ConfigPaths};

pub const CONFIG_CHECK_SCHEMA_VERSION: u32 = 1;
pub const REDACTED_VALUE: &str = "<redacted>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceKind {
    CodeDefault,
    DerivedDefault,
    Yaml,
    Environment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldSource {
    pub field: String,
    pub kind: ProvenanceKind,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCode {
    UnknownField,
    IgnoredField,
    RetiredField,
    UnknownEnvironmentVariable,
    EmptyEnvironmentVariable,
    MissingRequired,
    InvalidYaml,
    InvalidType,
    InvalidValue,
    ConfigFileMissing,
    ConfigFileNotFile,
    ConfigFileUnreadable,
    PathTypeMismatch,
    PathUnreadable,
    PathPermissionIndeterminate,
    PathUnusable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigDiagnostic {
    pub severity: DiagnosticSeverity,
    pub code: DiagnosticCode,
    pub field: Option<String>,
    pub source: Option<String>,
    pub message: String,
    pub remediation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathStatus {
    Ready,
    WillCreate,
    Indeterminate,
    Error,
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigPathFact {
    pub name: String,
    pub path: Option<String>,
    pub status: PathStatus,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigCheckStatus {
    Valid,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigCheckReportV1 {
    pub schema_version: u32,
    pub status: ConfigCheckStatus,
    pub sources: Vec<FieldSource>,
    pub diagnostics: Vec<ConfigDiagnostic>,
    pub paths: Vec<ConfigPathFact>,
    pub effective_config: Value,
}

impl ConfigCheckReportV1 {
    pub fn new(
        config: Option<&FinalConfig>,
        sources: Vec<FieldSource>,
        diagnostics: Vec<ConfigDiagnostic>,
        paths: Vec<ConfigPathFact>,
    ) -> Self {
        let valid = config.is_some()
            && !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error);
        Self {
            schema_version: CONFIG_CHECK_SCHEMA_VERSION,
            status: if valid {
                ConfigCheckStatus::Valid
            } else {
                ConfigCheckStatus::Invalid
            },
            sources,
            diagnostics,
            paths,
            effective_config: if valid {
                redacted_effective_config(config.expect("valid reports have typed config"))
            } else {
                Value::Null
            },
        }
    }

    pub fn render_human(&self) -> String {
        let mut output = String::new();
        let warning_count = self
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Warning)
            .count();
        let error_count = self.diagnostics.len() - warning_count;

        writeln!(output, "Summary").expect("writing to String cannot fail");
        writeln!(output, "  Status: {:?}", self.status).expect("writing to String cannot fail");
        writeln!(output, "  Warnings: {warning_count}").expect("writing to String cannot fail");
        writeln!(output, "  Errors: {error_count}\n").expect("writing to String cannot fail");

        writeln!(output, "Sources").expect("writing to String cannot fail");
        if self.sources.is_empty() {
            writeln!(output, "  none").expect("writing to String cannot fail");
        } else {
            for source in &self.sources {
                write!(output, "  {} <- {:?}", source.field, source.kind)
                    .expect("writing to String cannot fail");
                if let Some(origin) = &source.source {
                    write!(output, " ({origin})").expect("writing to String cannot fail");
                }
                output.push('\n');
            }
        }
        output.push('\n');

        writeln!(output, "Warnings/Errors").expect("writing to String cannot fail");
        if self.diagnostics.is_empty() {
            writeln!(output, "  none").expect("writing to String cannot fail");
        } else {
            for (index, diagnostic) in self.diagnostics.iter().enumerate() {
                if index > 0 {
                    output.push('\n');
                }
                write!(output, "  {:?} {:?}", diagnostic.severity, diagnostic.code)
                    .expect("writing to String cannot fail");
                if let Some(field) = &diagnostic.field {
                    write!(output, " [{field}]").expect("writing to String cannot fail");
                }
                if let Some(source) = &diagnostic.source {
                    write!(output, " ({source})").expect("writing to String cannot fail");
                }
                writeln!(output, ": {}", diagnostic.message)
                    .expect("writing to String cannot fail");
                writeln!(output, "    Remediation: {}", diagnostic.remediation)
                    .expect("writing to String cannot fail");
            }
        }
        output.push('\n');

        writeln!(output, "Paths").expect("writing to String cannot fail");
        if self.paths.is_empty() {
            writeln!(output, "  none").expect("writing to String cannot fail");
        } else {
            for path in &self.paths {
                writeln!(
                    output,
                    "  {}: {:?} - {} ({})",
                    path.name,
                    path.status,
                    path.path.as_deref().unwrap_or("not applicable"),
                    path.message
                )
                .expect("writing to String cannot fail");
            }
        }
        output.push('\n');

        writeln!(output, "Redacted Effective Config").expect("writing to String cannot fail");
        if self.effective_config.is_null() {
            writeln!(output, "null").expect("writing to String cannot fail");
        } else {
            writeln!(
                output,
                "{}",
                serde_json::to_string_pretty(&self.effective_config)
                    .expect("redacted configuration must serialize")
            )
            .expect("writing to String cannot fail");
        }
        output
    }
}

pub(crate) fn redacted_effective_config(config: &FinalConfig) -> Value {
    json!({
        "host": config.host,
        "port": config.port,
        "jwt_secret": REDACTED_VALUE,
        "db_url": redact_credential_url(&config.db_url),
        "proxy": config.proxy.as_ref().map(|value| value.redacted()),
        "log_level": config.log_level,
        "timezone": config.timezone,
        "wallet": config.wallet,
        "max_body_size": config.max_body_size,
        "metrics": config.metrics,
        "prometheus": {
            "enabled": config.prometheus.enabled,
            "secret": config.prometheus.secret.as_ref().map(|_| REDACTED_VALUE),
        },
        "performance_log": config.performance_log,
        "query_read":config.query_read,
        "evidence_writer": config.evidence_writer,
        "request_artifact": redacted_artifact(&config.request_artifact),
        "db_pool_size": config.db_pool_size,
        "database_io": config.database_io,
        "redis": config.redis.as_ref().map(|redis| json!({
            "url": redact_credential_url(&redis.url),
            "pool_size": redis.pool_size,
            "key_prefix": redis.key_prefix,
        })),
        "deployment": config.deployment,
        "manager_auth": config.manager_auth,
        "client_identity": config.client_identity,
        "id": config.id,
        "outbound_http": config.outbound_http,
        "shutdown": config.shutdown,
        "proxy_request": config.proxy_request,
        "cache": config.cache,
        "runtime_state": config.runtime_state,
        "secret_encryption": {
            "downstream_mode": config.secret_encryption.downstream_mode,
            "encryption_key": config.secret_encryption.encryption_key().map(|_| REDACTED_VALUE),
            "previous_encryption_key": config.secret_encryption.has_previous_encryption_key().then_some(REDACTED_VALUE),
        },
    })
}

fn redacted_artifact(config: &super::RequestArtifactConfig) -> Value {
    let backend = match &config.backend {
        RequestArtifactBackendConfig::Local(local) => json!({
            "type": "LOCAL",
            "root": local.root.as_ref().map(|_| REDACTED_VALUE),
            "min_free_bytes": local.min_free_bytes,
            "min_free_percent": local.min_free_percent,
        }),
        RequestArtifactBackendConfig::S3(s3) => json!({
            "type": "S3",
            "endpoint_url": REDACTED_VALUE,
            "region": REDACTED_VALUE,
            "bucket": REDACTED_VALUE,
            "key_prefix": s3.key_prefix.as_ref().map(|_| REDACTED_VALUE),
            "access_key_id": REDACTED_VALUE,
            "secret_access_key": REDACTED_VALUE,
            "connect_timeout_seconds": s3.connect_timeout_seconds,
            "operation_attempt_timeout_seconds": s3.operation_attempt_timeout_seconds,
            "operation_timeout_seconds": s3.operation_timeout_seconds,
            "stream_idle_timeout_seconds": s3.stream_idle_timeout_seconds,
        }),
    };
    json!({
        "backend": backend,
        "queue_capacity": config.queue_capacity,
        "worker_concurrency": config.worker_concurrency,
        "max_buffered_plaintext_bytes": config.max_buffered_plaintext_bytes,
        "completion_timeout_seconds": config.completion_timeout_seconds,
        "shutdown_drain_timeout_seconds": config.shutdown_drain_timeout_seconds,
        "orphan_grace_seconds": config.orphan_grace_seconds,
        "reconcile_interval_seconds": config.reconcile_interval_seconds,
        "reconcile_batch_size": config.reconcile_batch_size,
    })
}

fn redact_credential_url(value: &str) -> String {
    let Ok(mut url) = url::Url::parse(value) else {
        return REDACTED_VALUE.to_string();
    };
    if !url.username().is_empty() {
        if url.set_username("redacted").is_err() {
            return REDACTED_VALUE.to_string();
        }
    }
    if url.password().is_some() && url.set_password(Some("redacted")).is_err() {
        return REDACTED_VALUE.to_string();
    }
    if url.query().is_some() {
        url.set_query(Some("redacted"));
    }
    if url.fragment().is_some() {
        url.set_fragment(Some("redacted"));
    }
    url.to_string()
}

#[derive(Clone, Copy)]
enum ExpectedPathType {
    File,
    Directory,
}

pub(crate) fn inspect_config_paths(
    paths: &ConfigPaths,
    config: Option<&FinalConfig>,
) -> (Vec<ConfigPathFact>, Vec<ConfigDiagnostic>) {
    let mut facts = Vec::with_capacity(6);
    let mut diagnostics = Vec::new();
    facts.push(inspect_path(
        "config_file",
        &paths.user_config_path,
        ExpectedPathType::File,
        false,
        &mut diagnostics,
    ));
    if let Some(data_dir) = &paths.persistence.data_dir {
        facts.push(inspect_path(
            "data_root",
            data_dir,
            ExpectedPathType::Directory,
            true,
            &mut diagnostics,
        ));
    } else {
        facts.push(not_applicable("data_root"));
    }
    facts.push(inspect_path(
        "config_directory",
        &paths.persistence.config_dir,
        ExpectedPathType::Directory,
        true,
        &mut diagnostics,
    ));
    facts.push(inspect_path(
        "sqlite_database",
        &paths.persistence.sqlite_db_path,
        ExpectedPathType::File,
        true,
        &mut diagnostics,
    ));
    facts.push(inspect_path(
        "temporary_directory",
        &paths.persistence.tmp_dir,
        ExpectedPathType::Directory,
        true,
        &mut diagnostics,
    ));
    if let Some(local) = config.and_then(|config| config.request_artifact.local_backend()) {
        if let Some(root) = local.root.as_deref() {
            facts.push(inspect_path(
                "local_artifact_root",
                root,
                ExpectedPathType::Directory,
                true,
                &mut diagnostics,
            ));
        } else {
            facts.push(not_applicable("local_artifact_root"));
        }
    } else {
        facts.push(not_applicable("local_artifact_root"));
    }
    (facts, diagnostics)
}

fn inspect_path(
    name: &str,
    path: &Path,
    expected: ExpectedPathType,
    serve_creates: bool,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) -> ConfigPathFact {
    match fs::metadata(path) {
        Ok(metadata) => {
            let type_matches = match expected {
                ExpectedPathType::File => metadata.is_file(),
                ExpectedPathType::Directory => metadata.is_dir(),
            };
            if !type_matches {
                diagnostics.push(path_diagnostic(
                    DiagnosticSeverity::Error,
                    DiagnosticCode::PathTypeMismatch,
                    name,
                    path,
                    "resolved path has the wrong filesystem type",
                    "replace the path with the expected file or directory type",
                ));
                return path_fact(name, path, PathStatus::Error, "wrong filesystem type");
            }
            let readability = match expected {
                ExpectedPathType::File => fs::File::open(path).map(|_| ()),
                ExpectedPathType::Directory => fs::read_dir(path).map(|_| ()),
            };
            if let Err(error) = readability {
                diagnostics.push(path_diagnostic(
                    DiagnosticSeverity::Error,
                    DiagnosticCode::PathUnreadable,
                    name,
                    path,
                    "resolved path is not readable by the current process",
                    "grant read and traversal permission to the service account",
                ));
                return path_fact(
                    name,
                    path,
                    PathStatus::Error,
                    &format!("readability check failed ({})", io_kind(&error)),
                );
            }
            path_fact(
                name,
                path,
                PathStatus::Ready,
                "exists with the expected type",
            )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if !serve_creates {
                return path_fact(name, path, PathStatus::Indeterminate, "path does not exist");
            }
            match nearest_existing_parent(path) {
                Ok(Some(parent)) => path_fact(
                    name,
                    path,
                    PathStatus::WillCreate,
                    &format!(
                        "serve will attempt creation below '{}'; writability is not claimed by this read-only check",
                        parent.display()
                    ),
                ),
                Ok(None) => {
                    diagnostics.push(path_diagnostic(
                        DiagnosticSeverity::Warning,
                        DiagnosticCode::PathPermissionIndeterminate,
                        name,
                        path,
                        "no readable existing parent was found",
                        "create the parent path and grant the service account access before serving",
                    ));
                    path_fact(
                        name,
                        path,
                        PathStatus::Indeterminate,
                        "creation cannot be assessed",
                    )
                }
                Err(parent_error) => {
                    diagnostics.push(path_diagnostic(
                        DiagnosticSeverity::Warning,
                        DiagnosticCode::PathPermissionIndeterminate,
                        name,
                        path,
                        "the nearest existing parent cannot be inspected read-only",
                        "verify parent traversal and creation permissions for the service account",
                    ));
                    path_fact(
                        name,
                        path,
                        PathStatus::Indeterminate,
                        &format!("parent inspection failed ({})", io_kind(&parent_error)),
                    )
                }
            }
        }
        Err(error) => {
            diagnostics.push(path_diagnostic(
                DiagnosticSeverity::Error,
                DiagnosticCode::PathUnusable,
                name,
                path,
                "resolved path cannot be inspected",
                "fix the path and its parent permissions before serving",
            ));
            path_fact(
                name,
                path,
                PathStatus::Error,
                &format!("metadata check failed ({})", io_kind(&error)),
            )
        }
    }
}

fn nearest_existing_parent(path: &Path) -> io::Result<Option<&Path>> {
    let mut current = path.parent();
    while let Some(parent) = current {
        match fs::metadata(parent) {
            Ok(metadata) if metadata.is_dir() => {
                fs::read_dir(parent)?;
                return Ok(Some(parent));
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    "parent is not a directory",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => current = parent.parent(),
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

fn io_kind(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::NotFound => "not_found",
        io::ErrorKind::PermissionDenied => "permission_denied",
        io::ErrorKind::NotADirectory => "not_a_directory",
        io::ErrorKind::IsADirectory => "is_a_directory",
        _ => "io_error",
    }
}

fn path_diagnostic(
    severity: DiagnosticSeverity,
    code: DiagnosticCode,
    name: &str,
    path: &Path,
    message: &str,
    remediation: &str,
) -> ConfigDiagnostic {
    ConfigDiagnostic {
        severity,
        code,
        field: Some(name.to_string()),
        source: Some(path.display().to_string()),
        message: message.to_string(),
        remediation: remediation.to_string(),
    }
}

fn path_fact(name: &str, path: &Path, status: PathStatus, message: &str) -> ConfigPathFact {
    ConfigPathFact {
        name: name.to_string(),
        path: Some(path.display().to_string()),
        status,
        message: message.to_string(),
    }
}

fn not_applicable(name: &str) -> ConfigPathFact {
    ConfigPathFact {
        name: name.to_string(),
        path: None,
        status: PathStatus::NotApplicable,
        message: "not applicable to the resolved configuration".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::PathBuf};

    use crate::config::{
        loader::{ConfigLoadOptions, load_effective_config, resolve_config},
        test_support::{TEST_ENCRYPTION_KEY, TEST_JWT_SECRET},
    };

    use super::*;

    fn paths_for(temp_dir: &tempfile::TempDir) -> ConfigPaths {
        let root = temp_dir.path();
        let mut paths = ConfigPaths::new(root.join("config").join("config.yaml"));
        paths.persistence.data_dir = Some(root.join("data"));
        paths.persistence.config_dir = root.join("config");
        paths.persistence.db_dir = root.join("data").join("db");
        paths.persistence.sqlite_db_path = root.join("data").join("db").join("cyder.sqlite");
        paths.persistence.tmp_dir = root.join("tmp");
        paths
    }

    fn write_config(paths: &ConfigPaths, extra: &str) {
        fs::create_dir_all(
            paths
                .user_config_path
                .parent()
                .expect("config path should have a parent"),
        )
        .expect("config directory should be created for the fixture");
        fs::write(
            &paths.user_config_path,
            format!(
                "jwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n{extra}"
            ),
        )
        .expect("configuration fixture should be written");
    }

    #[test]
    fn report_v1_has_stable_schema_round_trip_and_five_human_sections_without_writes() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let paths = paths_for(&temp_dir);
        write_config(&paths, "port: 9123\nfuture_setting: ignored\n");
        let targets = [
            paths.persistence.data_dir.clone().unwrap(),
            paths.persistence.db_dir.clone(),
            paths.persistence.sqlite_db_path.clone(),
            paths.persistence.tmp_dir.clone(),
        ];
        assert!(targets.iter().all(|path| !path.exists()));

        let resolution = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("configuration resolution should not have an internal failure");
        let report = resolution.report();
        assert_eq!(report.schema_version, CONFIG_CHECK_SCHEMA_VERSION);
        assert_eq!(report.status, ConfigCheckStatus::Valid);
        assert!(!report.effective_config.is_null());
        assert!(targets.iter().all(|path| !path.exists()));
        assert!(
            report
                .sources
                .windows(2)
                .all(|items| items[0].field < items[1].field)
        );
        assert!(
            report
                .paths
                .iter()
                .any(|path| path.status == PathStatus::Ready)
        );
        assert!(
            report
                .paths
                .iter()
                .any(|path| path.status == PathStatus::WillCreate)
        );

        let encoded = serde_json::to_string(&report).expect("report should serialize");
        let decoded: ConfigCheckReportV1 =
            serde_json::from_str(&encoded).expect("report should round trip");
        assert_eq!(decoded, report);
        let keys = serde_json::from_str::<Value>(&encoded).unwrap()["schema_version"].as_u64();
        assert_eq!(keys, Some(1));
        assert_eq!(
            serde_json::from_str::<Value>(&encoded)
                .unwrap()
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                "schema_version",
                "status",
                "sources",
                "diagnostics",
                "paths",
                "effective_config",
            ])
        );

        let human = report.render_human();
        for section in [
            "Summary\n",
            "Sources\n",
            "Warnings/Errors\n",
            "Paths\n",
            "Redacted Effective Config\n",
        ] {
            assert!(human.contains(section), "missing human section {section:?}");
        }
    }

    #[test]
    fn diagnostic_and_path_enum_strings_are_fixed_for_schema_version_one() {
        let diagnostic_codes = [
            DiagnosticCode::UnknownField,
            DiagnosticCode::IgnoredField,
            DiagnosticCode::RetiredField,
            DiagnosticCode::UnknownEnvironmentVariable,
            DiagnosticCode::EmptyEnvironmentVariable,
            DiagnosticCode::MissingRequired,
            DiagnosticCode::InvalidYaml,
            DiagnosticCode::InvalidType,
            DiagnosticCode::InvalidValue,
            DiagnosticCode::ConfigFileMissing,
            DiagnosticCode::ConfigFileNotFile,
            DiagnosticCode::ConfigFileUnreadable,
            DiagnosticCode::PathTypeMismatch,
            DiagnosticCode::PathUnreadable,
            DiagnosticCode::PathPermissionIndeterminate,
            DiagnosticCode::PathUnusable,
        ];
        assert_eq!(
            serde_json::to_value(diagnostic_codes).unwrap(),
            json!([
                "unknown_field",
                "ignored_field",
                "retired_field",
                "unknown_environment_variable",
                "empty_environment_variable",
                "missing_required",
                "invalid_yaml",
                "invalid_type",
                "invalid_value",
                "config_file_missing",
                "config_file_not_file",
                "config_file_unreadable",
                "path_type_mismatch",
                "path_unreadable",
                "path_permission_indeterminate",
                "path_unusable"
            ])
        );
        assert_eq!(
            serde_json::to_value([
                PathStatus::Ready,
                PathStatus::WillCreate,
                PathStatus::Indeterminate,
                PathStatus::Error,
                PathStatus::NotApplicable,
            ])
            .unwrap(),
            json!([
                "ready",
                "will_create",
                "indeterminate",
                "error",
                "not_applicable"
            ])
        );
    }

    #[test]
    fn valid_report_and_safe_config_views_redact_every_sensitive_family() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let paths = paths_for(&temp_dir);
        let current_key = "11".repeat(32);
        let previous_key = "22".repeat(32);
        let canaries = [
            "jwt-success-canary-12345678901234567890",
            current_key.as_str(),
            previous_key.as_str(),
            "prometheus-success-canary-1234567890123456",
            "db-user-success-canary",
            "db-password-success-canary",
            "proxy-user-success-canary",
            "proxy-password-success-canary",
            "redis-user-success-canary",
            "redis-password-success-canary",
            "s3-locator-success-canary.example",
            "region-success-canary-1",
            "bucket-success-canary-1",
            "prefix-success-canary",
            "access-success-canary",
            "secret-success-canary",
        ];
        fs::create_dir_all(paths.user_config_path.parent().unwrap()).unwrap();
        fs::write(
            &paths.user_config_path,
            format!(
                "jwt_secret: '{}'\ndb_url: 'postgres://{}:{}@db.example/cyder'\nproxy: 'http://{}:{}@proxy.example:8080'\nprometheus:\n  enabled: true\n  secret: '{}'\nredis:\n  url: 'redis://{}:{}@redis.example:6379/0'\n  pool_size: 4\n  key_prefix: 'cyder:'\nrequest_artifact:\n  backend:\n    type: S3\n    endpoint_url: 'https://{}'\n    region: '{}'\n    bucket: '{}'\n    key_prefix: '{}'\n    access_key_id: '{}'\n    secret_access_key: '{}'\nsecret_encryption:\n  downstream_mode: recoverable\n  encryption_key: '{}'\n  previous_encryption_key: '{}'\n",
                canaries[0],
                canaries[4],
                canaries[5],
                canaries[6],
                canaries[7],
                canaries[3],
                canaries[8],
                canaries[9],
                canaries[10],
                canaries[11],
                canaries[12],
                canaries[13],
                canaries[14],
                canaries[15],
                current_key,
                previous_key,
            ),
        )
        .unwrap();

        let resolution = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("valid sensitive configuration should resolve");
        let config = resolution
            .config
            .as_ref()
            .expect("configuration should be valid");
        let report = resolution.report();
        assert_eq!(report.status, ConfigCheckStatus::Valid);
        assert_eq!(
            report
                .paths
                .iter()
                .find(|path| path.name == "local_artifact_root")
                .map(|path| path.status),
            Some(PathStatus::NotApplicable)
        );
        let output = format!(
            "{:?}\n{}\n{}\n{}",
            resolution,
            serde_json::to_string(&report).unwrap(),
            report.render_human(),
            serde_yaml::to_string(config).unwrap(),
        );
        for canary in canaries {
            assert!(
                !output.contains(canary),
                "sensitive canary leaked: {canary}"
            );
        }
        assert!(output.contains(REDACTED_VALUE));
    }

    #[test]
    fn invalid_credentials_types_and_locators_never_enter_reports_or_error_chains() {
        let cases = [
            (
                "db_url: 'mysql://user:db-invalid-canary@db.example/cyder'\n",
                "db-invalid-canary",
            ),
            (
                "proxy: 'ftp://user:proxy-invalid-canary@proxy.example'\n",
                "proxy-invalid-canary",
            ),
            (
                "redis:\n  url: 'not-a-redis-url-invalid-canary'\n",
                "invalid-canary",
            ),
            (
                "prometheus:\n  enabled: true\n  secret: 'prom-invalid-canary'\n",
                "prom-invalid-canary",
            ),
            (
                "jwt_secret:\n  nested: 'jwt-type-invalid-canary'\n",
                "jwt-type-invalid-canary",
            ),
            (
                "request_artifact:\n  backend:\n    type: S3\n    endpoint_url: 's3-endpoint-invalid-canary'\n    region: us-east-1\n    bucket: bucket-name\n    access_key_id: access\n    secret_access_key: secret\n",
                "s3-endpoint-invalid-canary",
            ),
        ];

        for (extra, canary) in cases {
            let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
            let paths = paths_for(&temp_dir);
            write_config(&paths, extra);
            let resolution = resolve_config(
                &paths,
                ConfigLoadOptions {
                    include_environment: false,
                },
            )
            .expect("invalid configuration is a reportable result");
            assert!(resolution.config.is_none());
            let report = resolution.report();
            assert_eq!(report.status, ConfigCheckStatus::Invalid);
            assert!(report.effective_config.is_null());
            let load_error = load_effective_config(
                &paths,
                ConfigLoadOptions {
                    include_environment: false,
                },
            )
            .expect_err("invalid configuration should fail serve loading");
            let output = format!(
                "{resolution:?}\n{load_error:?}\n{load_error}\n{}\n{}",
                serde_json::to_string(&report).unwrap(),
                report.render_human()
            );
            assert!(!output.contains(canary), "invalid canary leaked: {canary}");
        }
    }

    #[test]
    fn shared_resolver_rejects_runtime_state_without_redis_before_runtime_construction() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let paths = paths_for(&temp_dir);
        write_config(
            &paths,
            "runtime_state:\n  backend: redis\n  fallback_to_memory: false\n",
        );
        let resolution = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("invalid runtime state should remain reportable");
        assert!(resolution.config.is_none());
        assert!(resolution.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::InvalidValue
                && diagnostic.field.as_deref() == Some("runtime_state.backend")
                && diagnostic.message.contains("requires redis configuration")
        }));
    }

    #[test]
    fn path_inspection_distinguishes_wrong_type_indeterminate_and_not_applicable() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let wrong_type = temp_dir.path().join("file-instead-of-directory");
        fs::write(&wrong_type, "fixture").unwrap();
        let mut diagnostics = Vec::new();
        let wrong = inspect_path(
            "data_root",
            &wrong_type,
            ExpectedPathType::Directory,
            true,
            &mut diagnostics,
        );
        assert_eq!(wrong.status, PathStatus::Error);
        assert_eq!(diagnostics[0].code, DiagnosticCode::PathTypeMismatch);

        let relative = PathBuf::from(format!(
            "r9-task4-indeterminate-{}",
            temp_dir.path().file_name().unwrap().to_string_lossy()
        ));
        assert!(!relative.exists());
        diagnostics.clear();
        let indeterminate = inspect_path(
            "temporary_directory",
            &relative,
            ExpectedPathType::Directory,
            true,
            &mut diagnostics,
        );
        assert_eq!(indeterminate.status, PathStatus::Indeterminate);
        assert_eq!(
            diagnostics[0].code,
            DiagnosticCode::PathPermissionIndeterminate
        );
        assert_eq!(
            not_applicable("local_artifact_root").status,
            PathStatus::NotApplicable
        );
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_reported_when_permissions_are_enforced() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let path = temp_dir.path().join("unreadable.yaml");
        fs::write(&path, "fixture").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let open_is_denied = fs::File::open(&path).is_err();
        let mut diagnostics = Vec::new();
        let fact = inspect_path(
            "config_file",
            &path,
            ExpectedPathType::File,
            false,
            &mut diagnostics,
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        if open_is_denied {
            assert_eq!(fact.status, PathStatus::Error);
            assert_eq!(diagnostics[0].code, DiagnosticCode::PathUnreadable);
        }
    }
}
