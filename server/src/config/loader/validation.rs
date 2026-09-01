use std::fs;

use crate::config::{FinalConfig, finalize_loaded_config, paths::ConfigPaths};

use super::ConfigLoadError;

pub(super) fn validate_final_config(
    final_config: FinalConfig,
    paths: &ConfigPaths,
) -> Result<FinalConfig, ConfigLoadError> {
    final_config
        .secret_encryption
        .validate_for_runtime()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .validate_manager_auth()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .validate_database()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .validate_cost_analysis()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .prometheus
        .validate()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .evidence_writer
        .validate()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .validate_request_artifact()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .outbound_http
        .validate()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    final_config
        .proxy_request
        .validate()
        .map_err(ConfigLoadError::DeserializeEffective)?;
    finalize_loaded_config(final_config, paths).map_err(ConfigLoadError::DeserializeEffective)
}

pub(super) fn validate_retired_fields(paths: &ConfigPaths) -> Result<(), ConfigLoadError> {
    let raw = fs::read_to_string(&paths.user_config_path).map_err(|source| {
        ConfigLoadError::ReadUser {
            path: paths.user_config_path.clone(),
            source,
        }
    })?;
    let value: serde_yaml::Value = serde_yaml::from_str(&raw).map_err(|error| {
        ConfigLoadError::DeserializeEffective(format!(
            "failed to parse user configuration for retired timeout migration: {error}"
        ))
    })?;
    if let Some(proxy_request) = value
        .get("proxy_request")
        .and_then(|value| value.as_mapping())
    {
        let migrations = [
            (
                "connect_timeout_seconds",
                "outbound_http.connect_timeout_seconds",
            ),
            (
                "first_byte_timeout_seconds",
                "proxy_request.timeouts.first_byte_seconds",
            ),
            (
                "total_timeout_seconds",
                "proxy_request.timeouts.total_seconds",
            ),
        ];
        for (old_field, new_path) in migrations {
            if proxy_request.contains_key(serde_yaml::Value::String(old_field.to_string())) {
                return Err(ConfigLoadError::DeserializeEffective(format!(
                    "retired configuration field 'proxy_request.{old_field}' is not supported; use '{new_path}'"
                )));
            }
        }
    }
    if let Some(request_artifact) = value
        .get("request_artifact")
        .and_then(|value| value.as_mapping())
    {
        for old_field in ["local_root", "min_free_bytes", "min_free_percent"] {
            if request_artifact.contains_key(serde_yaml::Value::String(old_field.to_string())) {
                return Err(ConfigLoadError::DeserializeEffective(format!(
                    "retired configuration field 'request_artifact.{old_field}' is not supported; use 'request_artifact.backend'"
                )));
            }
        }
    }
    Ok(())
}
