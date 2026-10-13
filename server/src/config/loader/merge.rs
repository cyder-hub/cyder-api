use std::{collections::BTreeMap, fs, io};

use serde_yaml::{Mapping, Value};

use crate::config::{
    FinalConfig,
    env::{EnvironmentConfigError, EnvironmentConfigSource, IgnoredEnvironmentKind},
    paths::ConfigPaths,
    report::inspect_config_paths,
    spec::{ConfigDefaultContext, ConfigSpec, DefaultOrigin, FieldRequirement, FieldSpec},
};

use super::{
    ConfigDiagnostic, ConfigLoadError, ConfigLoadOptions, ConfigResolution, DiagnosticCode,
    DiagnosticSeverity, FieldSource, ProvenanceKind, source::load_user_config_document,
    validation::validate_final_config,
};

pub(super) fn resolve_config(
    paths: &ConfigPaths,
    options: ConfigLoadOptions,
) -> Result<ConfigResolution, ConfigLoadError> {
    let mut document = ConfigSpec::default_document(paths);
    let mut provenance = default_provenance(false, false);
    let mut diagnostics = Vec::new();

    let mut artifact_s3 = false;
    let mut redis_configured = false;
    let user = match load_user_config_document(paths) {
        Ok(user) => user,
        Err(error) => {
            diagnostics.push(load_error_diagnostic(&error, paths));
            normalize_facts(&mut provenance, &mut diagnostics, false, false);
            return Ok(finish_resolution(
                None,
                provenance.into_values().collect(),
                diagnostics,
                paths,
            ));
        }
    };
    if let Some(user) = user {
        artifact_s3 = value_at_path(&user.value, "request_artifact.backend.type")
            .and_then(Value::as_str)
            == Some("S3");
        redis_configured = value_at_path(&user.value, "redis").is_some_and(Value::is_mapping);
        apply_yaml_document(
            &mut document,
            &user.value,
            &user.normalized_path.display().to_string(),
            artifact_s3,
            redis_configured,
            &mut provenance,
            &mut diagnostics,
        );
    }

    apply_conditional_defaults(
        &mut document,
        paths,
        artifact_s3,
        redis_configured,
        &mut provenance,
    );

    if options.include_environment {
        match EnvironmentConfigSource::current() {
            Ok(environment) => apply_environment(
                &mut document,
                environment,
                &mut provenance,
                &mut diagnostics,
            ),
            Err(error) => diagnostics.push(environment_error_diagnostic(error)),
        }
    }

    collect_missing_required(&document, artifact_s3, &mut diagnostics);
    if !matches!(
        value_at_path(&document, "wallet.default_currency").and_then(Value::as_str),
        Some("USD" | "CNY")
    ) {
        diagnostics.push(ConfigDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::InvalidValue,
            field: Some("wallet.default_currency".to_string()),
            source: None,
            message: "wallet.default_currency must be USD or CNY".to_string(),
            remediation: "set wallet.default_currency to USD or CNY".to_string(),
        });
    }

    normalize_facts(
        &mut provenance,
        &mut diagnostics,
        artifact_s3,
        redis_configured,
    );
    let sources = provenance.into_values().collect::<Vec<_>>();
    if diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
    {
        return Ok(finish_resolution(None, sources, diagnostics, paths));
    }

    let config: FinalConfig = match serde_yaml::from_value(document) {
        Ok(config) => config,
        Err(error) => {
            diagnostics.push(deserialize_diagnostic(&error.to_string()));
            return Ok(finish_resolution(None, sources, diagnostics, paths));
        }
    };
    let config = match validate_final_config(config, paths) {
        Ok(config) => config,
        Err(validation_diagnostics) => {
            diagnostics.extend(validation_diagnostics);
            return Ok(finish_resolution(None, sources, diagnostics, paths));
        }
    };
    Ok(finish_resolution(Some(config), sources, diagnostics, paths))
}

fn finish_resolution(
    mut config: Option<FinalConfig>,
    sources: Vec<FieldSource>,
    mut diagnostics: Vec<ConfigDiagnostic>,
    paths: &ConfigPaths,
) -> ConfigResolution {
    let (path_facts, path_diagnostics) = inspect_config_paths(paths, config.as_ref());
    diagnostics.extend(path_diagnostics);
    sort_diagnostics(&mut diagnostics);
    if diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
    {
        config = None;
    }
    ConfigResolution {
        config,
        sources,
        diagnostics,
        paths: path_facts,
    }
}

fn collect_missing_required(
    document: &Value,
    artifact_s3: bool,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    for field in ConfigSpec::canonical_fields() {
        let required = matches!(field.requirement, FieldRequirement::Required)
            || (artifact_s3
                && matches!(field.requirement, FieldRequirement::RequiredForArtifactS3));
        if !required || value_at_path(document, field.path).is_some_and(|value| !value.is_null()) {
            continue;
        }
        diagnostics.push(ConfigDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::MissingRequired,
            field: Some(field.path.to_string()),
            source: None,
            message: if field.path == "secret_encryption.encryption_key"
                && value_at_path(document, "secret_encryption.previous_encryption_key")
                    .is_some_and(|value| !value.is_null())
            {
                "secret_encryption.encryption_key is required for all downstream modes; secret_encryption.previous_encryption_key requires encryption_key".to_string()
            } else {
                required_message(field.path)
            },
            remediation: required_remediation(field.path),
        });
    }
}

fn required_message(path: &str) -> String {
    match path {
        "secret_encryption.encryption_key" => {
            "secret_encryption.encryption_key is required for all downstream modes".to_string()
        }
        _ => format!("required configuration field '{path}' is missing"),
    }
}

fn required_remediation(path: &str) -> String {
    match path {
        "jwt_secret" => {
            "generate at least 32 random bytes and set jwt_secret in config.yaml".to_string()
        }
        "secret_encryption.encryption_key" => {
            "generate 32 random bytes, encode them as 64 hexadecimal characters, and set secret_encryption.encryption_key in config.yaml".to_string()
        }
        _ => format!("set '{path}' in config.yaml for the selected configuration variant"),
    }
}

fn load_error_diagnostic(error: &ConfigLoadError, paths: &ConfigPaths) -> ConfigDiagnostic {
    match error {
        ConfigLoadError::InvalidYaml { path, field } => ConfigDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::InvalidYaml,
            field: field.clone(),
            source: Some(path.display().to_string()),
            message: field.as_ref().map_or_else(
                || "configuration file is not valid YAML with a mapping root".to_string(),
                |field| format!("configuration field '{field}' has an invalid type"),
            ),
            remediation: "fix the YAML syntax or field type and run the check again".to_string(),
        },
        ConfigLoadError::ReadUser { path, source } => {
            let (code, message, remediation) = if source.kind() == io::ErrorKind::NotFound {
                (
                    DiagnosticCode::ConfigFileMissing,
                    "required configuration file does not exist",
                    "create the selected config.yaml or correct CYDER_CONFIG_PATH",
                )
            } else if fs::metadata(path).is_ok_and(|metadata| !metadata.is_file()) {
                (
                    DiagnosticCode::ConfigFileNotFile,
                    "selected configuration path is not a regular file",
                    "replace the path with a readable YAML file",
                )
            } else {
                (
                    DiagnosticCode::ConfigFileUnreadable,
                    "selected configuration file cannot be read",
                    "grant read permission to the service account or correct the path",
                )
            };
            ConfigDiagnostic {
                severity: DiagnosticSeverity::Error,
                code,
                field: None,
                source: Some(path.display().to_string()),
                message: message.to_string(),
                remediation: remediation.to_string(),
            }
        }
        _ => ConfigDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::InvalidValue,
            field: None,
            source: Some(paths.user_config_path.display().to_string()),
            message: "configuration resolution failed".to_string(),
            remediation: "review the configuration diagnostics and correct the selected input"
                .to_string(),
        },
    }
}

fn environment_error_diagnostic(error: EnvironmentConfigError) -> ConfigDiagnostic {
    if let EnvironmentConfigError::Retired { name } = error {
        return ConfigDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: DiagnosticCode::RetiredField,
            field: Some("base_path".to_string()),
            source: Some(name.to_string()),
            message: format!("retired environment variable {name} is not supported"),
            remediation:
                "remove CYDER_BASE_PATH; UI, management API, and proxy routes are fixed at /app, /api, and /ai"
                    .to_string(),
        };
    }
    let name = match error {
        EnvironmentConfigError::Retired { .. } => unreachable!("handled above"),
        EnvironmentConfigError::NonUnicode { name }
        | EnvironmentConfigError::InvalidValue { name, .. } => name,
    };
    let field = ConfigSpec::canonical_fields()
        .find(|field| field.environment == Some(name))
        .map(|field| field.path.to_string());
    ConfigDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: DiagnosticCode::InvalidValue,
        field,
        source: Some(name.to_string()),
        message: "allowlisted configuration environment variable is invalid".to_string(),
        remediation: "set the variable to the documented type or remove it to use YAML/defaults"
            .to_string(),
    }
}

fn deserialize_diagnostic(message: &str) -> ConfigDiagnostic {
    let field = ConfigSpec::canonical_fields()
        .filter(|field| message.contains(field.path))
        .max_by_key(|field| field.path.len())
        .map(|field| field.path.to_string())
        .or_else(|| {
            [
                "client_identity.trusted_proxy_cidrs",
                "client_identity.max_forwarded_hops",
                "secret_encryption.previous_encryption_key",
                "secret_encryption.encryption_key",
                "deployment.mode",
            ]
            .into_iter()
            .find(|candidate| message.contains(candidate))
            .map(str::to_string)
        });
    let safe_message = safe_deserialize_message(message, field.as_deref());
    ConfigDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: DiagnosticCode::InvalidType,
        field,
        source: None,
        message: safe_message,
        remediation: "use the type and enum spelling shown in the reference configuration"
            .to_string(),
    }
}

fn safe_deserialize_message(message: &str, field: Option<&str>) -> String {
    if message.contains("explicit CIDRs") {
        return "client_identity.trusted_proxy_cidrs entries must be explicit CIDRs".to_string();
    }
    if message.contains("canonical network addresses") {
        return "client_identity.trusted_proxy_cidrs entries must use canonical network addresses"
            .to_string();
    }
    if message.contains("invalid CIDR") {
        return "client_identity.trusted_proxy_cidrs contains an invalid CIDR".to_string();
    }
    if message.contains("duplicate CIDR") {
        return "client_identity.trusted_proxy_cidrs contains a duplicate CIDR".to_string();
    }
    if message.contains("max_forwarded_hops") {
        return "client_identity.max_forwarded_hops must be in 1..=32".to_string();
    }
    if message.contains("previous_encryption_key requires encryption_key") {
        return "secret_encryption.previous_encryption_key requires encryption_key".to_string();
    }
    if message.contains("previous_encryption_key must differ") {
        return "secret_encryption.previous_encryption_key must differ from encryption_key"
            .to_string();
    }
    if message.contains("must contain exactly 64 hexadecimal characters") {
        let field = if message.contains("previous_encryption_key") {
            "secret_encryption.previous_encryption_key"
        } else {
            "secret_encryption.encryption_key"
        };
        return format!("{field} must contain exactly 64 hexadecimal characters");
    }
    if field == Some("deployment.mode") || message.contains("unknown variant") {
        return "deployment.mode values invalid_mode and multi_instance are unsupported; use single_instance"
            .to_string();
    }
    field.map_or_else(
        || {
            "effective configuration does not match the required field type or value shape"
                .to_string()
        },
        |field| format!("configuration field '{field}' has an invalid type or value"),
    )
}

fn default_provenance(artifact_s3: bool, redis_configured: bool) -> BTreeMap<String, FieldSource> {
    ConfigSpec::canonical_fields()
        .filter(|field| field.active_for(artifact_s3, redis_configured))
        .filter(|field| field.default_provider.is_some())
        .map(|field| (field.path.to_string(), default_source(field)))
        .collect()
}

fn default_source(field: &FieldSpec) -> FieldSource {
    FieldSource {
        field: field.path.to_string(),
        kind: match field.default_origin {
            DefaultOrigin::Derived => ProvenanceKind::DerivedDefault,
            DefaultOrigin::Code | DefaultOrigin::None => ProvenanceKind::CodeDefault,
        },
        source: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_yaml_document(
    target: &mut Value,
    overlay: &Value,
    source: &str,
    artifact_s3: bool,
    redis_configured: bool,
    provenance: &mut BTreeMap<String, FieldSource>,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    let Some(mapping) = overlay.as_mapping() else {
        return;
    };
    apply_yaml_mapping(
        target,
        mapping,
        "",
        source,
        artifact_s3,
        redis_configured,
        provenance,
        diagnostics,
    );
}

#[allow(clippy::too_many_arguments)]
fn apply_yaml_mapping(
    target: &mut Value,
    overlay: &Mapping,
    parent: &str,
    source: &str,
    artifact_s3: bool,
    redis_configured: bool,
    provenance: &mut BTreeMap<String, FieldSource>,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    for (raw_key, value) in overlay {
        let Some(key) = raw_key.as_str() else {
            diagnostics.push(unknown_field(parent, source));
            continue;
        };
        let path = if parent.is_empty() {
            key.to_string()
        } else {
            format!("{parent}.{key}")
        };

        if let Some(replacement) = retired_replacement(&path) {
            diagnostics.push(ConfigDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: DiagnosticCode::RetiredField,
                field: Some(path.clone()),
                source: Some(source.to_string()),
                message: format!("retired configuration field '{path}' is not supported"),
                remediation: match replacement {
                    Some(replacement) => format!("use '{replacement}'"),
                    None if path == "base_path" => "remove base_path; UI, management API, and proxy routes are fixed at /app, /api, and /ai".to_string(),
                    None => format!("remove '{path}' from the configuration file; this field has no replacement"),
                },
            });
            continue;
        }

        let field = ConfigSpec::field(&path);
        let prefix = known_prefix(&path);
        if field.is_none() && !prefix {
            diagnostics.push(unknown_field(&path, source));
            continue;
        }

        if let Some(field) = field
            && !field.active_for(artifact_s3, redis_configured)
        {
            diagnostics.push(ConfigDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: DiagnosticCode::IgnoredField,
                field: Some(path),
                source: Some(source.to_string()),
                message: "configuration field is known but inactive for the selected variant"
                    .to_string(),
                remediation: "remove the field or select the matching configuration variant"
                    .to_string(),
            });
            continue;
        }

        if let Some(mapping) = value.as_mapping()
            && prefix
        {
            ensure_mapping_at_path(target, &path);
            apply_yaml_mapping(
                target,
                mapping,
                &path,
                source,
                artifact_s3,
                redis_configured,
                provenance,
                diagnostics,
            );
            continue;
        }

        if field.is_none() && prefix && !value.is_mapping() {
            diagnostics.push(invalid_type(&path, source));
        }
        if let Some(field) = field
            && !valid_input_shape(field, value)
        {
            diagnostics.push(invalid_type(&path, source));
        }

        let canonical_path = field.map_or(path.as_str(), |field| field.canonical_path);
        set_value_at_path(target, canonical_path, value.clone());
        let affected = if field.is_some() {
            vec![canonical_path.to_string()]
        } else {
            ConfigSpec::canonical_fields()
                .filter(|field| field.path.starts_with(&format!("{path}.")))
                .map(|field| field.path.to_string())
                .collect()
        };
        for field in affected {
            provenance.insert(
                field.clone(),
                FieldSource {
                    field,
                    kind: ProvenanceKind::Yaml,
                    source: Some(source.to_string()),
                },
            );
        }
    }
}

fn unknown_field(path: &str, source: &str) -> ConfigDiagnostic {
    ConfigDiagnostic {
        severity: DiagnosticSeverity::Warning,
        code: DiagnosticCode::UnknownField,
        field: (!path.is_empty()).then(|| path.to_string()),
        source: Some(source.to_string()),
        message: "unknown configuration field is ignored".to_string(),
        remediation: "remove the field or use a supported configuration path".to_string(),
    }
}

fn apply_conditional_defaults(
    document: &mut Value,
    paths: &ConfigPaths,
    artifact_s3: bool,
    redis_configured: bool,
    provenance: &mut BTreeMap<String, FieldSource>,
) {
    for field in ConfigSpec::canonical_fields() {
        if field.active_for(artifact_s3, redis_configured) {
            if !field.active_by_default()
                && value_at_path(document, field.path).is_none()
                && let Some(provider) = field.default_provider
            {
                set_value_at_path(
                    document,
                    field.path,
                    provider(&ConfigDefaultContext { paths }),
                );
                provenance
                    .entry(field.path.to_string())
                    .or_insert_with(|| default_source(field));
            }
        } else {
            remove_value_at_path(document, field.path);
            provenance.remove(field.path);
        }
    }
    if redis_configured {
        provenance.remove("redis");
    }
}

fn invalid_type(path: &str, source: &str) -> ConfigDiagnostic {
    let message = match path {
        "prometheus" => "prometheus must be a mapping".to_string(),
        "prometheus.enabled" => "prometheus.enabled must be a boolean".to_string(),
        "prometheus.secret" => "prometheus.secret must be a string or null".to_string(),
        _ => format!("configuration field '{path}' has an invalid type"),
    };
    ConfigDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: DiagnosticCode::InvalidType,
        field: Some(path.to_string()),
        source: Some(source.to_string()),
        message,
        remediation:
            "use the scalar, sequence, or mapping type shown in the reference configuration"
                .to_string(),
    }
}

fn valid_input_shape(field: &FieldSpec, value: &Value) -> bool {
    if value.is_null() {
        return matches!(
            field.path,
            "proxy"
                | "timezone"
                | "prometheus.secret"
                | "request_artifact.backend.root"
                | "request_artifact.backend.key_prefix"
                | "redis"
                | "manager_auth.browser_origin"
                | "secret_encryption.previous_encryption_key"
        );
    }
    if matches!(
        field.path,
        "jwt_secret"
            | "prometheus.secret"
            | "request_artifact.backend.endpoint_url"
            | "request_artifact.backend.root"
            | "request_artifact.backend.region"
            | "request_artifact.backend.bucket"
            | "request_artifact.backend.key_prefix"
            | "request_artifact.backend.access_key_id"
            | "request_artifact.backend.secret_access_key"
            | "secret_encryption.encryption_key"
            | "secret_encryption.previous_encryption_key"
            | "proxy"
            | "timezone"
            | "manager_auth.browser_origin"
    ) {
        return value.is_string();
    }
    if field.path == "redis" {
        return value.is_mapping();
    }
    let Some(provider) = field.default_provider else {
        return true;
    };
    let expected = provider(&ConfigDefaultContext {
        paths: &ConfigPaths::new("config.yaml"),
    });
    if matches!(&expected, Value::Number(_)) && value.as_i64().is_some_and(|number| number < 0) {
        return false;
    }
    matches!(
        (&expected, value),
        (Value::Bool(_), Value::Bool(_))
            | (Value::Number(_), Value::Number(_))
            | (Value::String(_), Value::String(_))
            | (Value::Sequence(_), Value::Sequence(_))
            | (Value::Mapping(_), Value::Mapping(_))
            | (Value::Null, Value::Null)
    )
}

fn apply_environment(
    document: &mut Value,
    environment: EnvironmentConfigSource,
    provenance: &mut BTreeMap<String, FieldSource>,
    diagnostics: &mut Vec<ConfigDiagnostic>,
) {
    for item in environment.overrides {
        set_value_at_path(document, item.path, item.value);
        provenance.insert(
            item.path.to_string(),
            FieldSource {
                field: item.path.to_string(),
                kind: ProvenanceKind::Environment,
                source: Some(item.name.to_string()),
            },
        );
    }
    for ignored in environment.ignored {
        diagnostics.push(ConfigDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: match ignored.kind {
                IgnoredEnvironmentKind::Unknown => DiagnosticCode::UnknownEnvironmentVariable,
                IgnoredEnvironmentKind::Empty => DiagnosticCode::EmptyEnvironmentVariable,
            },
            field: None,
            source: Some(ignored.name),
            message: ignored.reason.to_string(),
            remediation: "use config.yaml or one of the five allowlisted configuration variables"
                .to_string(),
        });
    }
}

fn normalize_facts(
    provenance: &mut BTreeMap<String, FieldSource>,
    diagnostics: &mut Vec<ConfigDiagnostic>,
    artifact_s3: bool,
    redis_configured: bool,
) {
    provenance.retain(|path, _| {
        ConfigSpec::field(path).is_some_and(|field| {
            field.active_for(artifact_s3, redis_configured)
                && !(redis_configured && field.path == "redis")
        })
    });
    sort_diagnostics(diagnostics);
}

fn sort_diagnostics(diagnostics: &mut Vec<ConfigDiagnostic>) {
    diagnostics.sort_by(|left, right| {
        (
            left.severity,
            left.code,
            left.field.as_deref(),
            left.source.as_deref(),
        )
            .cmp(&(
                right.severity,
                right.code,
                right.field.as_deref(),
                right.source.as_deref(),
            ))
    });
    diagnostics.dedup();
}

fn known_prefix(path: &str) -> bool {
    let prefix = format!("{path}.");
    ConfigSpec::fields()
        .iter()
        .any(|field| field.path.starts_with(&prefix))
}

fn retired_replacement(path: &str) -> Option<Option<&'static str>> {
    match path {
        "base_path" => Some(None),
        "metrics.enabled"
        | "metrics.rollup_bucket_seconds"
        | "metrics.ingest_batch_size"
        | "metrics.reconciliation_batch_size"
        | "metrics.request_record_query_fallback_enabled"
        | "metrics.reconciliation_worker_interval_seconds"
        | "metrics.reconciliation_worker_recent_window_seconds"
        | "metrics.reconciliation_worker_safety_lag_seconds"
        | "cost_analysis.reconciliation_batch_size"
        | "cost_analysis.reconciliation_worker_interval_seconds"
        | "cost_analysis.reconciliation_safety_lag_seconds"
        | "cost_analysis" => Some(None),
        "proxy_request.connect_timeout_seconds" => {
            Some(Some("outbound_http.connect_timeout_seconds"))
        }
        "proxy_request.first_byte_timeout_seconds" => {
            Some(Some("proxy_request.timeouts.first_byte_seconds"))
        }
        "proxy_request.total_timeout_seconds" => Some(Some("proxy_request.timeouts.total_seconds")),
        "request_artifact.local_root"
        | "request_artifact.min_free_bytes"
        | "request_artifact.min_free_percent" => Some(Some("request_artifact.backend")),
        _ => None,
    }
}

fn value_at_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        current = current
            .as_mapping()?
            .get(Value::String(segment.to_string()))?;
    }
    Some(current)
}

fn set_value_at_path(root: &mut Value, path: &str, value: Value) {
    let mut current = root;
    let mut segments = path.split('.').peekable();
    while let Some(segment) = segments.next() {
        if !current.is_mapping() {
            *current = Value::Mapping(Mapping::new());
        }
        let mapping = current.as_mapping_mut().expect("mapping was initialized");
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

fn ensure_mapping_at_path(root: &mut Value, path: &str) {
    if !value_at_path(root, path).is_some_and(Value::is_mapping) {
        set_value_at_path(root, path, Value::Mapping(Mapping::new()));
    }
}

fn remove_value_at_path(root: &mut Value, path: &str) {
    let mut segments = path.rsplitn(2, '.');
    let leaf = segments.next().unwrap_or(path);
    let Some(parent) = segments.next() else {
        if let Some(mapping) = root.as_mapping_mut() {
            mapping.remove(Value::String(leaf.to_string()));
        }
        return;
    };
    if let Some(mapping) = value_at_path_mut(root, parent).and_then(Value::as_mapping_mut) {
        mapping.remove(Value::String(leaf.to_string()));
    }
}

fn value_at_path_mut<'a>(root: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    let mut current = root;
    for segment in path.split('.') {
        current = current
            .as_mapping_mut()?
            .get_mut(Value::String(segment.to_string()))?;
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs};

    use crate::config::{
        CacheBackendType,
        env::{CYDER_HOST_ENV, source_from_pairs},
        test_support::{TEST_ENCRYPTION_KEY, TEST_JWT_SECRET},
    };

    use super::*;

    fn write_user_config(paths: &ConfigPaths, extra: &str) {
        if let Some(parent) = paths.user_config_path.parent() {
            fs::create_dir_all(parent).expect("user config parent should be created");
        }
        fs::write(
            &paths.user_config_path,
            format!(
                "jwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n{extra}"
            ),
        )
        .expect("user configuration should be written");
    }

    #[test]
    fn deep_merge_replaces_scalar_sequence_and_null_and_assigns_every_effective_source() {
        let temp_dir = tempfile::tempdir().expect("temp directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
        write_user_config(
            &paths,
            "host: 127.0.0.1\ntimezone: null\nclient_identity:\n  trusted_proxy_cidrs:\n    - 10.0.0.0/8\ncache:\n  backend: redis\n",
        );

        let resolution = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("configuration should resolve");
        let config = resolution
            .config
            .as_ref()
            .expect("configuration should be valid");
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.timezone, None);
        assert_eq!(config.client_identity.trusted_proxy_cidrs.len(), 1);
        assert_eq!(config.cache.catalog_backend(), CacheBackendType::Redis);

        let fields = resolution
            .sources
            .iter()
            .map(|source| source.field.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(fields.len(), resolution.sources.len());
        let effective_count = ConfigSpec::canonical_fields()
            .filter(|field| field.active_for(false, false))
            .count();
        assert_eq!(resolution.sources.len(), effective_count);
        assert_eq!(
            resolution
                .sources
                .iter()
                .find(|source| source.field == "db_url")
                .map(|source| source.kind),
            Some(ProvenanceKind::DerivedDefault)
        );
        let normalized_user_path = fs::canonicalize(&paths.user_config_path)
            .unwrap()
            .display()
            .to_string();
        for field in [
            "host",
            "timezone",
            "client_identity.trusted_proxy_cidrs",
            "cache.catalog.backend",
            "jwt_secret",
            "secret_encryption.encryption_key",
        ] {
            let source = resolution
                .sources
                .iter()
                .find(|source| source.field == field)
                .unwrap_or_else(|| panic!("missing source for {field}"));
            assert_eq!(source.kind, ProvenanceKind::Yaml);
            assert_eq!(
                source.source.as_deref(),
                Some(normalized_user_path.as_str())
            );
        }
        assert!(
            resolution
                .sources
                .iter()
                .any(|source| source.kind == ProvenanceKind::CodeDefault)
        );

        let repeated = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("the same configuration should resolve repeatedly");
        assert_eq!(resolution.sources, repeated.sources);
        assert_eq!(resolution.diagnostics, repeated.diagnostics);
    }

    #[test]
    fn unknown_and_inactive_fields_are_sorted_value_free_warnings() {
        let temp_dir = tempfile::tempdir().expect("temp directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
        let unknown_canary = "unknown-value-canary-task-three";
        let inactive_canary = "inactive-value-canary-task-three";
        write_user_config(
            &paths,
            &format!(
                "future_top_level: '{unknown_canary}'\nmetrics:\n  future_field: '{unknown_canary}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    endpoint_url: '{inactive_canary}'\n"
            ),
        );

        let resolution = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("warnings must not fail resolution");
        assert!(resolution.config.is_some());
        assert_eq!(
            resolution
                .diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.code, diagnostic.field.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                (DiagnosticCode::UnknownField, Some("future_top_level")),
                (DiagnosticCode::UnknownField, Some("metrics.future_field")),
                (
                    DiagnosticCode::IgnoredField,
                    Some("request_artifact.backend.endpoint_url")
                ),
            ]
        );
        let debug = format!("{resolution:?}");
        assert!(!debug.contains(unknown_canary));
        assert!(!debug.contains(inactive_canary));
    }

    #[test]
    fn retired_field_is_an_error_with_one_replacement_and_no_value() {
        let temp_dir = tempfile::tempdir().expect("temp directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
        let canary = "retired-value-canary-task-three";
        write_user_config(
            &paths,
            &format!("proxy_request:\n  connect_timeout_seconds: '{canary}'\n"),
        );

        let resolution = resolve_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("retired field should produce a configuration fact");
        assert!(resolution.config.is_none());
        assert_eq!(resolution.diagnostics.len(), 1);
        let diagnostic = &resolution.diagnostics[0];
        assert_eq!(diagnostic.code, DiagnosticCode::RetiredField);
        assert_eq!(
            diagnostic.field.as_deref(),
            Some("proxy_request.connect_timeout_seconds")
        );
        assert_eq!(
            diagnostic.remediation,
            "use 'outbound_http.connect_timeout_seconds'"
        );
        assert!(!format!("{diagnostic:?}").contains(canary));
    }

    #[test]
    fn base_path_is_retired_for_every_yaml_value_including_null() {
        for value in ["null", "/ai", "/gateway"] {
            let temp_dir = tempfile::tempdir().unwrap();
            let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
            write_user_config(&paths, &format!("base_path: {value}\n"));
            let resolution = resolve_config(
                &paths,
                ConfigLoadOptions {
                    include_environment: false,
                },
            )
            .unwrap();
            assert!(resolution.config.is_none());
            let retired = resolution
                .diagnostics
                .iter()
                .find(|item| item.field.as_deref() == Some("base_path"))
                .unwrap();
            assert_eq!(retired.code, DiagnosticCode::RetiredField);
            assert!(retired.remediation.contains("/app, /api, and /ai"));
            assert!(!retired.remediation.contains("use '"));
        }
    }

    #[test]
    fn environment_overrides_have_exact_names_and_ignored_facts_have_no_values() {
        let paths = ConfigPaths::new("config.yaml");
        let mut document = ConfigSpec::default_document(&paths);
        let mut provenance = default_provenance(false, false);
        let mut diagnostics = Vec::new();
        let source = source_from_pairs(&[
            (CYDER_HOST_ENV, "127.0.0.2"),
            ("CYDER_DB_URL", "postgres://environment-canary@ignored"),
            ("CYDER_PORT", "  "),
        ])
        .expect("environment fixture should parse");

        apply_environment(&mut document, source, &mut provenance, &mut diagnostics);
        normalize_facts(&mut provenance, &mut diagnostics, false, false);

        let host = provenance.get("host").expect("host source should exist");
        assert_eq!(host.kind, ProvenanceKind::Environment);
        assert_eq!(host.source.as_deref(), Some(CYDER_HOST_ENV));
        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.code, diagnostic.source.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                (
                    DiagnosticCode::UnknownEnvironmentVariable,
                    Some("CYDER_DB_URL")
                ),
                (DiagnosticCode::EmptyEnvironmentVariable, Some("CYDER_PORT")),
            ]
        );
        let debug = format!("{diagnostics:?}");
        assert!(!debug.contains("environment-canary"));
    }
}
