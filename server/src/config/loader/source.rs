use std::{fs, io};

use crate::config::paths::ConfigPaths;

use super::{ConfigLoadError, ConfigLoadOptions, validation::validate_retired_fields};

pub(super) enum UserConfigSource {
    Required,
    Optional,
    Absent,
}

pub(super) fn resolve_user_config_source(
    paths: &ConfigPaths,
) -> Result<UserConfigSource, ConfigLoadError> {
    if paths.user_config_path_required {
        validate_required_user_config_file(paths)?;
        validate_retired_fields(paths)?;
        Ok(UserConfigSource::Required)
    } else if paths.user_config_path.exists() {
        validate_retired_fields(paths)?;
        Ok(UserConfigSource::Optional)
    } else {
        Ok(UserConfigSource::Absent)
    }
}

pub(super) fn environment_source(
    options: ConfigLoadOptions,
) -> Result<Option<crate::config::env::EnvironmentConfigSource>, ConfigLoadError> {
    if options.include_environment {
        crate::config::env::EnvironmentConfigSource::current()
            .map(Some)
            .map_err(ConfigLoadError::Environment)
    } else {
        Ok(None)
    }
}

fn validate_required_user_config_file(paths: &ConfigPaths) -> Result<(), ConfigLoadError> {
    let metadata =
        fs::metadata(&paths.user_config_path).map_err(|source| ConfigLoadError::ReadUser {
            path: paths.user_config_path.clone(),
            source,
        })?;
    if !metadata.is_file() {
        return Err(ConfigLoadError::ReadUser {
            path: paths.user_config_path.clone(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "path is not a file"),
        });
    }
    fs::File::open(&paths.user_config_path)
        .map(|_| ())
        .map_err(|source| ConfigLoadError::ReadUser {
            path: paths.user_config_path.clone(),
            source,
        })
}
