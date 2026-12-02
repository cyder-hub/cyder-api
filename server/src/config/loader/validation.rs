use crate::config::{
    FinalConfig, finalize_loaded_config,
    paths::ConfigPaths,
    report::{ConfigDiagnostic, DiagnosticCode, DiagnosticSeverity},
    spec::ConfigSpec,
};

pub(super) fn validate_final_config(
    final_config: FinalConfig,
    paths: &ConfigPaths,
) -> Result<FinalConfig, Vec<ConfigDiagnostic>> {
    let mut diagnostics = Vec::new();
    let final_config = match finalize_loaded_config(final_config, paths) {
        Ok(config) => config,
        Err(message) => {
            diagnostics.push(invalid_value(None, message));
            return Err(diagnostics);
        }
    };

    check(
        &mut diagnostics,
        Some("secret_encryption.encryption_key"),
        final_config.secret_encryption.validate_for_runtime(),
    );
    check(
        &mut diagnostics,
        Some("manager_auth"),
        final_config.validate_manager_auth(),
    );
    check(
        &mut diagnostics,
        Some("db_url"),
        final_config.validate_database(),
    );
    check(
        &mut diagnostics,
        Some("timezone"),
        final_config.validate_timezone(),
    );
    check(
        &mut diagnostics,
        Some("metrics.provider_runtime_default_window_seconds"),
        final_config.metrics.validate(),
    );
    check(
        &mut diagnostics,
        Some("prometheus"),
        final_config.prometheus.validate(),
    );
    check(
        &mut diagnostics,
        Some("performance_log"),
        final_config.performance_log.validate(),
    );
    check(
        &mut diagnostics,
        Some("query_read"),
        final_config.query_read.validate(),
    );
    check(
        &mut diagnostics,
        Some("evidence_writer"),
        final_config.evidence_writer.validate(),
    );
    check(
        &mut diagnostics,
        Some("request_artifact"),
        final_config.validate_request_artifact(),
    );
    check(
        &mut diagnostics,
        Some("outbound_http"),
        final_config.outbound_http.validate(),
    );
    check(
        &mut diagnostics,
        Some("shutdown"),
        final_config.shutdown.validate(),
    );
    check(
        &mut diagnostics,
        Some("proxy_request"),
        final_config.proxy_request.validate(),
    );
    check(
        &mut diagnostics,
        Some("runtime_state"),
        final_config.validate_runtime_state(),
    );
    if let Some(proxy) = &final_config.proxy {
        check(&mut diagnostics, Some("proxy"), proxy.validate());
    }
    if let Some(redis) = &final_config.redis {
        check(&mut diagnostics, Some("redis.url"), redis.validate());
    }

    if diagnostics.is_empty() {
        Ok(final_config)
    } else {
        diagnostics.sort_by(|left, right| {
            (left.code, left.field.as_deref(), left.message.as_str()).cmp(&(
                right.code,
                right.field.as_deref(),
                right.message.as_str(),
            ))
        });
        diagnostics.dedup();
        Err(diagnostics)
    }
}

fn check(
    diagnostics: &mut Vec<ConfigDiagnostic>,
    fallback_field: Option<&str>,
    result: Result<(), String>,
) {
    if let Err(message) = result {
        diagnostics.push(invalid_value(fallback_field, message));
    }
}

fn invalid_value(fallback_field: Option<&str>, message: String) -> ConfigDiagnostic {
    let field = ConfigSpec::fields()
        .iter()
        .filter(|spec| message.contains(spec.path))
        .max_by_key(|spec| spec.path.len())
        .map(|spec| spec.path.to_string())
        .or_else(|| fallback_field.map(str::to_string));
    ConfigDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: DiagnosticCode::InvalidValue,
        field,
        source: None,
        message,
        remediation: "set the field to a value allowed by the configuration contract".to_string(),
    }
}
