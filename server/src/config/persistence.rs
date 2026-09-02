use std::{
    ffi::OsString,
    fmt, fs, io,
    path::{Component, Path, PathBuf},
};

use cyder_tools::log::warn;

use super::paths::ConfigPaths;

pub const CYDER_DATA_DIR_ENV: &str = "CYDER_DATA_DIR";
pub const CYDER_CONFIG_PATH_ENV: &str = "CYDER_CONFIG_PATH";

const DEFAULT_RELEASE_DATA_DIR: &str = "/data/cyder";
const CONTAINER_TMP_DIR: &str = "/tmp/cyder-api";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildProfile {
    Debug,
    Release,
}

impl BuildProfile {
    pub fn current() -> Self {
        if cfg!(debug_assertions) {
            Self::Debug
        } else {
            Self::Release
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistencePaths {
    pub data_dir: Option<PathBuf>,
    pub config_dir: PathBuf,
    pub db_dir: PathBuf,
    pub sqlite_db_path: PathBuf,
    pub tmp_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPathSet {
    pub user_config_path: PathBuf,
    pub user_config_path_required: bool,
    pub persistence: PersistencePaths,
    pub ignored_empty_environment_variables: Vec<String>,
}

#[derive(Debug)]
pub struct RuntimePathPreparationError {
    operation: &'static str,
    path: PathBuf,
    source: io::Error,
}

impl fmt::Display for RuntimePathPreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "failed to {} '{}': {}",
            self.operation,
            self.path.display(),
            self.source
        )
    }
}

impl std::error::Error for RuntimePathPreparationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersistenceEnvironment {
    data_dir: Option<OsString>,
    config_path: Option<OsString>,
}

impl PersistenceEnvironment {
    pub fn current() -> Self {
        Self {
            data_dir: std::env::var_os(CYDER_DATA_DIR_ENV),
            config_path: std::env::var_os(CYDER_CONFIG_PATH_ENV),
        }
    }

    #[cfg(test)]
    pub fn from_values(data_dir: Option<&str>, config_path: Option<&str>) -> Self {
        Self {
            data_dir: data_dir.map(OsString::from),
            config_path: config_path.map(OsString::from),
        }
    }
}

pub fn resolve_current_path_set() -> ResolvedPathSet {
    resolve_path_set(
        PersistenceEnvironment::current(),
        BuildProfile::current(),
        current_dir(),
        default_debug_data_dir(),
    )
}

pub fn prepare_runtime_paths(paths: &ConfigPaths) -> Result<(), RuntimePathPreparationError> {
    if let Some(data_dir) = paths.persistence.data_dir.as_ref() {
        create_dir(data_dir, "create data directory")?;
    }
    create_dir(&paths.persistence.config_dir, "create config directory")?;
    create_dir(&paths.persistence.db_dir, "create database directory")?;
    create_dir(&paths.persistence.tmp_dir, "create temporary directory")?;
    warn_about_retired_managed_config_files(&paths.persistence.config_dir);
    Ok(())
}

fn create_dir(path: &Path, operation: &'static str) -> Result<(), RuntimePathPreparationError> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    fs::create_dir_all(path).map_err(|source| RuntimePathPreparationError {
        operation,
        path: path.to_path_buf(),
        source,
    })
}

fn warn_about_retired_managed_config_files(config_dir: &Path) {
    for file_name in ["config.override.yaml", "config.override.history.jsonl"] {
        let path = config_dir.join(file_name);
        if path.exists() {
            warn!(
                "ignoring retired managed configuration file '{}'; move any required settings to config.yaml and restart",
                path.display()
            );
        }
    }
}

pub fn resolve_path_set(
    environment: PersistenceEnvironment,
    profile: BuildProfile,
    current_dir: PathBuf,
    debug_data_dir: PathBuf,
) -> ResolvedPathSet {
    let mut ignored_empty_environment_variables = Vec::new();
    let data_dir = non_empty_env_path(
        environment.data_dir,
        CYDER_DATA_DIR_ENV,
        &mut ignored_empty_environment_variables,
    )
    .map(|path| absolutize_path(path, &current_dir));
    let user_config_override = non_empty_env_path(
        environment.config_path,
        CYDER_CONFIG_PATH_ENV,
        &mut ignored_empty_environment_variables,
    )
    .map(|path| absolutize_path(path, &current_dir));

    if let Some(data_dir) = data_dir {
        return data_dir_path_set(
            data_dir,
            user_config_override,
            PathBuf::from(CONTAINER_TMP_DIR),
            ignored_empty_environment_variables,
        );
    }

    if profile == BuildProfile::Debug {
        let debug_data_dir = normalize_path(debug_data_dir);
        return data_dir_path_set(
            debug_data_dir.clone(),
            user_config_override,
            debug_data_dir.join("tmp"),
            ignored_empty_environment_variables,
        );
    }

    data_dir_path_set(
        PathBuf::from(DEFAULT_RELEASE_DATA_DIR),
        user_config_override,
        PathBuf::from(CONTAINER_TMP_DIR),
        ignored_empty_environment_variables,
    )
}

fn data_dir_path_set(
    data_dir: PathBuf,
    user_config_override: Option<PathBuf>,
    tmp_dir: PathBuf,
    ignored_empty_environment_variables: Vec<String>,
) -> ResolvedPathSet {
    let config_dir = data_dir.join("config");
    let db_dir = data_dir.join("db");
    let user_config_path_required = user_config_override.is_some();

    ResolvedPathSet {
        user_config_path: user_config_override.unwrap_or_else(|| config_dir.join("config.yaml")),
        user_config_path_required,
        persistence: PersistencePaths {
            data_dir: Some(data_dir),
            config_dir,
            db_dir: db_dir.clone(),
            sqlite_db_path: db_dir.join("cyder.sqlite"),
            tmp_dir,
        },
        ignored_empty_environment_variables,
    }
}

fn non_empty_env_path(
    value: Option<OsString>,
    name: &'static str,
    ignored_empty_environment_variables: &mut Vec<String>,
) -> Option<PathBuf> {
    let value = value?;
    if value.as_os_str().is_empty() {
        ignored_empty_environment_variables.push(name.to_string());
        return None;
    }
    Some(PathBuf::from(value))
}

fn absolutize_path(path: PathBuf, current_dir: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_path(path)
    } else {
        normalize_path(current_dir.join(path))
    }
}

fn current_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn default_debug_data_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = if let Some(parent) = manifest_dir.parent() {
        parent.to_path_buf()
    } else {
        manifest_dir
    };
    repo_root.join(".cyder").join("dev")
}

fn normalize_path(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
            Component::RootDir | Component::Prefix(_) => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_and_custom_data_dirs_derive_only_runtime_and_user_config_paths() {
        let release = resolve_path_set(
            PersistenceEnvironment::default(),
            BuildProfile::Release,
            PathBuf::from("/work"),
            PathBuf::from("/repo/.cyder/dev"),
        );
        assert_eq!(
            release.user_config_path,
            PathBuf::from("/data/cyder/config/config.yaml")
        );
        assert_eq!(
            release.persistence.sqlite_db_path,
            PathBuf::from("/data/cyder/db/cyder.sqlite")
        );
        assert_eq!(release.persistence.tmp_dir, PathBuf::from("/tmp/cyder-api"));

        let custom = resolve_path_set(
            PersistenceEnvironment::from_values(Some("/srv/cyder"), None),
            BuildProfile::Release,
            PathBuf::from("/work"),
            PathBuf::from("/repo/.cyder/dev"),
        );
        assert_eq!(
            custom.user_config_path,
            PathBuf::from("/srv/cyder/config/config.yaml")
        );
        assert_eq!(
            custom.persistence.sqlite_db_path,
            PathBuf::from("/srv/cyder/db/cyder.sqlite")
        );
    }

    #[test]
    fn debug_profile_and_relative_overrides_are_normalized_without_io() {
        let resolved = resolve_path_set(
            PersistenceEnvironment::from_values(
                Some("cyder-data/../cyder-data"),
                Some("configs/../configs/config.yaml"),
            ),
            BuildProfile::Debug,
            PathBuf::from("/work/app"),
            PathBuf::from("/repo/.cyder/dev"),
        );
        assert_eq!(
            resolved.persistence.data_dir,
            Some(PathBuf::from("/work/app/cyder-data"))
        );
        assert_eq!(
            resolved.user_config_path,
            PathBuf::from("/work/app/configs/config.yaml")
        );
        assert!(resolved.user_config_path_required);
    }

    #[test]
    fn empty_control_variables_are_recorded_and_treated_as_unset() {
        let resolved = resolve_path_set(
            PersistenceEnvironment::from_values(Some(""), Some("")),
            BuildProfile::Release,
            PathBuf::from("/work"),
            PathBuf::from("/repo/.cyder/dev"),
        );
        assert_eq!(
            resolved.ignored_empty_environment_variables,
            vec![
                CYDER_DATA_DIR_ENV.to_string(),
                CYDER_CONFIG_PATH_ENV.to_string()
            ]
        );
        assert_eq!(
            resolved.user_config_path,
            PathBuf::from("/data/cyder/config/config.yaml")
        );
        assert!(!resolved.user_config_path_required);
    }

    #[test]
    fn runtime_preparation_creates_only_runtime_directories_and_ignores_legacy_default_path() {
        let temp_dir = tempfile::tempdir().expect("temp directory should be created");
        let paths = ConfigPaths::for_test(temp_dir.path());
        let legacy = paths.persistence.config_dir.join("config.default.yaml");
        fs::create_dir_all(&legacy).expect("legacy path fixture should be created as a directory");

        prepare_runtime_paths(&paths).expect("runtime directories should be prepared");

        assert!(paths.persistence.data_dir.as_ref().unwrap().is_dir());
        assert!(paths.persistence.config_dir.is_dir());
        assert!(paths.persistence.db_dir.is_dir());
        assert!(paths.persistence.tmp_dir.is_dir());
        assert!(legacy.is_dir(), "legacy default path must remain untouched");
    }

    #[test]
    fn runtime_preparation_error_reports_operation_and_path() {
        let temp_dir = tempfile::tempdir().expect("temp directory should be created");
        let mut paths = ConfigPaths::for_test(temp_dir.path());
        let blocked = temp_dir.path().join("blocked-tmp");
        fs::write(&blocked, "not a directory").expect("blocking file should be written");
        paths.persistence.tmp_dir = blocked.clone();

        let error = prepare_runtime_paths(&paths).expect_err("runtime preparation should fail");
        let message = error.to_string();
        assert!(message.contains("create temporary directory"));
        assert!(message.contains(&blocked.display().to_string()));
    }
}
