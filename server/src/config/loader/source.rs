use std::{fs, io, path::PathBuf};

use serde_yaml::Value;

use crate::config::paths::ConfigPaths;

use super::ConfigLoadError;

pub(super) struct UserConfigDocument {
    pub value: Value,
    pub normalized_path: PathBuf,
}

pub(super) fn load_user_config_document(
    paths: &ConfigPaths,
) -> Result<Option<UserConfigDocument>, ConfigLoadError> {
    let metadata = match fs::metadata(&paths.user_config_path) {
        Ok(metadata) => metadata,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && !paths.user_config_path_required =>
        {
            return Ok(None);
        }
        Err(source) => {
            return Err(ConfigLoadError::ReadUser {
                path: paths.user_config_path.clone(),
                source,
            });
        }
    };
    if !metadata.is_file() {
        return Err(ConfigLoadError::ReadUser {
            path: paths.user_config_path.clone(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "path is not a file"),
        });
    }

    let raw = fs::read_to_string(&paths.user_config_path).map_err(|source| {
        ConfigLoadError::ReadUser {
            path: paths.user_config_path.clone(),
            source,
        }
    })?;
    let value = if raw.trim().is_empty() {
        Value::Mapping(serde_yaml::Mapping::new())
    } else {
        serde_yaml::from_str(&raw).map_err(|error| ConfigLoadError::InvalidYaml {
            path: paths.user_config_path.clone(),
            field: safe_error_field(&error.to_string()),
        })?
    };
    if !value.is_mapping() {
        return Err(ConfigLoadError::InvalidYaml {
            path: paths.user_config_path.clone(),
            field: None,
        });
    }
    let normalized_path = fs::canonicalize(&paths.user_config_path)
        .unwrap_or_else(|_| paths.user_config_path.clone());
    Ok(Some(UserConfigDocument {
        value,
        normalized_path,
    }))
}

fn safe_error_field(message: &str) -> Option<String> {
    let field = message.split(": invalid type").next()?;
    (!field.is_empty()
        && field
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_')))
    .then(|| field.to_string())
}
