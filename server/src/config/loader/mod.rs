use std::{fmt, path::PathBuf};

use super::{FinalConfig, paths::ConfigPaths, report::ConfigPathFact};

pub use super::report::{
    ConfigCheckReport, ConfigDiagnostic, DiagnosticCode, DiagnosticSeverity, FieldSource,
    ProvenanceKind,
};

mod merge;
mod source;
mod validation;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigLoadOptions {
    pub include_environment: bool,
}

#[derive(Debug)]
pub struct ConfigResolution {
    pub config: Option<FinalConfig>,
    pub sources: Vec<FieldSource>,
    pub diagnostics: Vec<ConfigDiagnostic>,
    pub paths: Vec<ConfigPathFact>,
}

impl ConfigResolution {
    pub fn report(&self) -> ConfigCheckReport {
        ConfigCheckReport::new(
            self.config.as_ref(),
            self.sources.clone(),
            self.diagnostics.clone(),
            self.paths.clone(),
        )
    }
}

impl Default for ConfigLoadOptions {
    fn default() -> Self {
        Self {
            include_environment: true,
        }
    }
}

#[derive(Debug)]
pub enum ConfigLoadError {
    Locate(std::io::Error),
    ReadUser {
        path: PathBuf,
        source: std::io::Error,
    },
    InvalidYaml {
        path: PathBuf,
        field: Option<String>,
    },
    InvalidConfig(Vec<ConfigDiagnostic>),
}

impl fmt::Display for ConfigLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigLoadError::Locate(source) => write!(f, "cannot locate config.yaml: {source}"),
            ConfigLoadError::ReadUser { path, source } => write!(
                f,
                "failed to read required user configuration file '{}': {source}",
                path.display()
            ),
            ConfigLoadError::InvalidYaml { path, field } => {
                if let Some(field) = field {
                    write!(f, "configuration field '{field}' has an invalid type")
                } else {
                    write!(
                        f,
                        "configuration file '{}' is not valid YAML mapping",
                        path.display()
                    )
                }
            }
            ConfigLoadError::InvalidConfig(diagnostics) => {
                for (index, diagnostic) in diagnostics
                    .iter()
                    .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
                    .enumerate()
                {
                    writeln!(f)?;
                    if index > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "  {}. {:?}", index + 1, diagnostic.code)?;
                    if let Some(field) = &diagnostic.field {
                        write!(f, " [{field}]")?;
                    }
                    writeln!(f, ": {}", diagnostic.message)?;
                    if let Some(source) = &diagnostic.source {
                        writeln!(f, "     Source: {source}")?;
                    }
                    write!(f, "     Remediation: {}", diagnostic.remediation)?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ConfigLoadError {}

pub fn load_effective_config(
    paths: &ConfigPaths,
    options: ConfigLoadOptions,
) -> Result<FinalConfig, ConfigLoadError> {
    let resolution = resolve_config(paths, options)?;
    resolution
        .config
        .ok_or(ConfigLoadError::InvalidConfig(resolution.diagnostics))
}

pub fn resolve_config(
    paths: &ConfigPaths,
    options: ConfigLoadOptions,
) -> Result<ConfigResolution, ConfigLoadError> {
    merge::resolve_config(paths, options)
}
