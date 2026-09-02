use serde_yaml::Value;

use super::{FinalConfig, paths::ConfigPaths, spec::ConfigSpec};

pub(crate) const TEST_JWT_SECRET: &str = "test-only-manager-jwt-secret-32-bytes-minimum";
pub(crate) const TEST_ENCRYPTION_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

pub(crate) fn valid_config() -> FinalConfig {
    let paths = ConfigPaths::new("config.yaml");
    valid_config_for_paths(&paths)
}

pub(crate) fn valid_runtime_config() -> FinalConfig {
    let paths = ConfigPaths::new("/data/cyder/config/config.yaml");
    super::finalize_loaded_config(valid_config_for_paths(&paths), &paths)
        .expect("explicit test runtime configuration must validate")
}

pub(crate) fn valid_config_for_paths(paths: &ConfigPaths) -> FinalConfig {
    let mut document = ConfigSpec::default_document(paths);
    let root = document
        .as_mapping_mut()
        .expect("configuration defaults must be a mapping");
    root.insert(
        Value::String("jwt_secret".to_string()),
        Value::String(TEST_JWT_SECRET.to_string()),
    );
    document["secret_encryption"]["encryption_key"] =
        Value::String(TEST_ENCRYPTION_KEY.to_string());
    serde_yaml::from_value(document).expect("explicit test configuration must deserialize")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn runtime_fixture_is_complete_without_reading_or_creating_runtime_paths() {
        let config = valid_runtime_config();
        assert_eq!(config.jwt_secret.expose(), TEST_JWT_SECRET);
        assert!(config.secret_encryption.encryption_key().is_some());
        assert_eq!(
            config
                .request_artifact
                .local_backend()
                .unwrap()
                .root
                .as_deref(),
            Some(Path::new("/data/cyder/artifacts"))
        );
    }
}
