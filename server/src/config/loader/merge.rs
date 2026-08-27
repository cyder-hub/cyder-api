use config::{Config, File, FileFormat};

use crate::config::{FinalConfig, paths::ConfigPaths};

use super::{
    ConfigLoadError, ConfigLoadOptions,
    defaults::load_default_config,
    source::{UserConfigSource, environment_source, resolve_user_config_source},
    validation::validate_final_config,
};

pub(super) fn load_effective_config(
    paths: &ConfigPaths,
    options: ConfigLoadOptions,
) -> Result<FinalConfig, ConfigLoadError> {
    let default = load_default_config(paths)?;

    let mut builder =
        Config::builder().add_source(File::from_str(&default.merged_yaml, FileFormat::Yaml));

    // Secret values are intentionally redacted when FinalConfig is serialized. Re-add the
    // managed default source so a deployment that explicitly placed secret_encryption there
    // still loads it without ever copying the value into the generated merged YAML snapshot.
    if paths.default_config_path.exists() {
        builder =
            builder.add_source(File::from(paths.default_config_path.as_path()).required(false));
    }

    builder = match resolve_user_config_source(paths)? {
        UserConfigSource::Required => {
            builder.add_source(File::from(paths.user_config_path.as_path()).required(true))
        }
        UserConfigSource::Optional => {
            builder.add_source(File::from(paths.user_config_path.as_path()).required(false))
        }
        UserConfigSource::Absent => builder,
    };

    if let Some(environment_source) = environment_source(options)? {
        builder = builder.add_source(environment_source);
    }

    let final_config: FinalConfig = builder
        .build()
        .map_err(|err| ConfigLoadError::BuildEffective(err.to_string()))?
        .try_deserialize()
        .map_err(|err| ConfigLoadError::DeserializeEffective(err.to_string()))?;

    validate_final_config(final_config, paths)
}
