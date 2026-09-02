#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

use cyder_tools::log::warn;

use super::persistence::{self, PersistencePaths, ResolvedPathSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    pub user_config_path: PathBuf,
    pub user_config_path_required: bool,
    pub persistence: PersistencePaths,
    pub ignored_empty_environment_variables: Vec<String>,
}

impl ConfigPaths {
    pub fn new(user_config_path: impl Into<PathBuf>) -> Self {
        Self {
            user_config_path: user_config_path.into(),
            user_config_path_required: false,
            persistence: default_release_persistence_paths(),
            ignored_empty_environment_variables: Vec::new(),
        }
    }

    pub fn for_current_build() -> Self {
        let paths = Self::for_current_build_quiet();
        for name in &paths.ignored_empty_environment_variables {
            warn!("ignoring empty environment variable {name}; treating it as unset");
        }
        paths
    }

    pub fn for_current_build_quiet() -> Self {
        Self::from_resolved_path_set(persistence::resolve_current_path_set())
    }

    fn from_resolved_path_set(resolved: ResolvedPathSet) -> Self {
        Self {
            user_config_path: resolved.user_config_path,
            user_config_path_required: resolved.user_config_path_required,
            persistence: resolved.persistence,
            ignored_empty_environment_variables: resolved.ignored_empty_environment_variables,
        }
    }

    #[cfg(test)]
    pub fn for_test(repo_root: impl AsRef<Path>) -> Self {
        let repo_root = repo_root.as_ref();
        Self::from_resolved_path_set(persistence::resolve_path_set(
            persistence::PersistenceEnvironment::default(),
            persistence::BuildProfile::Debug,
            repo_root.to_path_buf(),
            repo_root.join(".cyder").join("dev"),
        ))
    }
}

fn default_release_persistence_paths() -> PersistencePaths {
    persistence::resolve_path_set(
        persistence::PersistenceEnvironment::default(),
        persistence::BuildProfile::Release,
        PathBuf::from("."),
        PathBuf::from(".cyder").join("dev"),
    )
    .persistence
}
