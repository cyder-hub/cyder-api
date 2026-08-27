use config::{Config, File, FileFormat};

use crate::config::{
    FinalConfig, paths::ConfigPaths, persistence::DEFAULT_CONFIG_SNAPSHOT_VERSION,
    programmatic_default_config_for_paths,
};

use super::ConfigLoadError;

#[derive(Debug, Clone)]
pub struct LoadedDefaultConfig {
    pub merged_yaml: String,
}

pub fn load_default_config(paths: &ConfigPaths) -> Result<LoadedDefaultConfig, ConfigLoadError> {
    let program_default_config = programmatic_default_config_for_paths(paths);
    let default_yaml_str = serde_yaml::to_string(&program_default_config)
        .map_err(|err| ConfigLoadError::SerializeDefault(err.to_string()))?;

    let default_builder = Config::builder()
        .add_source(File::from_str(&default_yaml_str, FileFormat::Yaml))
        .add_source(File::from(paths.default_config_path.as_path()).required(false));

    let default_config: FinalConfig = default_builder
        .build()
        .map_err(|err| ConfigLoadError::BuildDefault(err.to_string()))?
        .try_deserialize()
        .map_err(|err| ConfigLoadError::DeserializeDefault(err.to_string()))?;

    let mut merged_value = serde_yaml::to_value(&default_config)
        .map_err(|err| ConfigLoadError::SerializeDefault(err.to_string()))?;
    let Some(root) = merged_value.as_mapping_mut() else {
        return Err(ConfigLoadError::SerializeDefault(
            "default configuration did not serialize to a mapping".to_string(),
        ));
    };
    root.insert(
        serde_yaml::Value::String("config_snapshot_version".to_string()),
        serde_yaml::Value::Number(serde_yaml::Number::from(DEFAULT_CONFIG_SNAPSHOT_VERSION)),
    );
    let merged_yaml = serde_yaml::to_string(&merged_value)
        .map_err(|err| ConfigLoadError::SerializeDefault(err.to_string()))?;

    Ok(LoadedDefaultConfig { merged_yaml })
}
