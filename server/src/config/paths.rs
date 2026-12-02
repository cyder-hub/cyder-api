use std::{
    env, io,
    path::{Path, PathBuf},
};

pub const CYDER_CONFIG_PATH_ENV: &str = "CYDER_CONFIG_PATH";

#[derive(Debug, Clone)]
pub struct ConfigPaths {
    pub user_config_path: PathBuf,
}

impl ConfigPaths {
    pub fn current() -> io::Result<Self> {
        let path = match env::var_os(CYDER_CONFIG_PATH_ENV).filter(|value| !value.is_empty()) {
            Some(path) => std::path::absolute(path)?,
            None => env::current_exe()?.with_file_name("config.yaml"),
        };
        Ok(Self {
            user_config_path: path,
        })
    }

    #[cfg(test)]
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            user_config_path: std::path::absolute(path).unwrap(),
        }
    }

    pub(crate) fn resolve(&self, path: &Path) -> PathBuf {
        let joined = self.directory().join(path);
        let mut resolved = PathBuf::new();
        for component in joined.components() {
            match component {
                std::path::Component::ParentDir => {
                    resolved.pop();
                }
                std::path::Component::CurDir => {}
                _ => resolved.push(component.as_os_str()),
            }
        }
        resolved
    }

    pub fn directory(&self) -> &Path {
        self.user_config_path
            .parent()
            .unwrap_or(&self.user_config_path)
    }
}
