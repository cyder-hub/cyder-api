use std::{ffi::OsString, fmt, str::FromStr};

use chrono_tz::Tz;
use serde_yaml::Value;

use crate::logging::THIRD_PARTY_DEBUG_ENV;

use super::persistence::{CYDER_CONFIG_PATH_ENV, CYDER_DATA_DIR_ENV};

pub const CYDER_HOST_ENV: &str = "CYDER_HOST";
pub const CYDER_PORT_ENV: &str = "CYDER_PORT";
pub const CYDER_BASE_PATH_ENV: &str = "CYDER_BASE_PATH";
pub const CYDER_LOG_LEVEL_ENV: &str = "CYDER_LOG_LEVEL";
pub const CYDER_TIMEZONE_ENV: &str = "CYDER_TIMEZONE";
pub const CYDER_MANAGER_AUTH_BROWSER_ORIGIN_ENV: &str = "CYDER_MANAGER_AUTH_BROWSER_ORIGIN";

pub const ALLOWED_CONFIG_ENV_VARS: &[&str] = &[
    CYDER_HOST_ENV,
    CYDER_PORT_ENV,
    CYDER_BASE_PATH_ENV,
    CYDER_LOG_LEVEL_ENV,
    CYDER_TIMEZONE_ENV,
    CYDER_MANAGER_AUTH_BROWSER_ORIGIN_ENV,
];

#[derive(Debug, Clone, PartialEq)]
pub struct EnvironmentOverride {
    pub name: &'static str,
    pub path: &'static str,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoredEnvironmentKind {
    Unknown,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredEnvironmentVariable {
    pub name: String,
    pub kind: IgnoredEnvironmentKind,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EnvironmentConfigSource {
    pub overrides: Vec<EnvironmentOverride>,
    pub ignored: Vec<IgnoredEnvironmentVariable>,
}

impl EnvironmentConfigSource {
    pub fn current() -> Result<Self, EnvironmentConfigError> {
        Self::from_environment(SystemEnvironment::current())
    }

    fn from_environment(environment: SystemEnvironment) -> Result<Self, EnvironmentConfigError> {
        let mut source = Self {
            overrides: Vec::new(),
            ignored: ignored_environment_variables(&environment),
        };

        insert_string_env(&mut source, &environment, CYDER_HOST_ENV, "host")?;
        insert_port_env(&mut source, &environment)?;
        insert_base_path_env(&mut source, &environment)?;
        insert_log_level_env(&mut source, &environment)?;
        insert_timezone_env(&mut source, &environment)?;
        insert_string_env(
            &mut source,
            &environment,
            CYDER_MANAGER_AUTH_BROWSER_ORIGIN_ENV,
            "manager_auth.browser_origin",
        )?;

        source.overrides.sort_by_key(|item| item.path);
        source
            .ignored
            .sort_by(|left, right| left.name.cmp(&right.name));
        Ok(source)
    }
}

#[derive(Debug, Clone)]
pub enum EnvironmentConfigError {
    NonUnicode {
        name: &'static str,
    },
    InvalidValue {
        name: &'static str,
        expected: &'static str,
    },
}

impl fmt::Display for EnvironmentConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonUnicode { name } => {
                write!(
                    formatter,
                    "environment variable {name} contains non-Unicode data"
                )
            }
            Self::InvalidValue { name, expected } => write!(
                formatter,
                "environment variable {name} is invalid; expected {expected}"
            ),
        }
    }
}

impl std::error::Error for EnvironmentConfigError {}

#[derive(Debug, Clone, Default)]
struct SystemEnvironment {
    values: Vec<(String, OsString)>,
}

impl SystemEnvironment {
    fn current() -> Self {
        Self {
            values: std::env::vars_os()
                .filter_map(|(name, value)| name.into_string().ok().map(|name| (name, value)))
                .collect(),
        }
    }

    #[cfg(test)]
    fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        Self {
            values: pairs
                .iter()
                .map(|(name, value)| ((*name).to_string(), OsString::from(value)))
                .collect(),
        }
    }

    fn value(&self, name: &'static str) -> Option<&OsString> {
        self.values
            .iter()
            .find_map(|(candidate, value)| (candidate == name).then_some(value))
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.values.iter().map(|(name, _)| name.as_str())
    }
}

fn ignored_environment_variables(
    environment: &SystemEnvironment,
) -> Vec<IgnoredEnvironmentVariable> {
    environment
        .names()
        .filter_map(ignored_environment_variable)
        .collect()
}

fn ignored_environment_variable(name: &str) -> Option<IgnoredEnvironmentVariable> {
    if ALLOWED_CONFIG_ENV_VARS.contains(&name)
        || matches!(
            name,
            CYDER_DATA_DIR_ENV | CYDER_CONFIG_PATH_ENV | THIRD_PARTY_DEBUG_ENV
        )
        || name.starts_with("CYDER_TEST_")
    {
        return None;
    }

    let reason = if name.starts_with("CYDER_") {
        "not in the configuration environment allowlist; configure this value in YAML"
    } else if matches!(
        name,
        "HOST" | "PORT" | "BASE_PATH" | "LOG_LEVEL" | "TIMEZONE"
    ) {
        "unprefixed configuration variables are ignored; use the CYDER_* allowlist"
    } else if matches!(
        name,
        "DB_URL"
            | "SECRET_KEY"
            | "PASSWORD_SALT"
            | "JWT_SECRET"
            | "API_KEY_JWT_SECRET"
            | "REDIS_URL"
    ) {
        "this configuration field must come from YAML and cannot be overridden by environment"
    } else {
        return None;
    };
    Some(IgnoredEnvironmentVariable {
        name: name.to_string(),
        kind: IgnoredEnvironmentKind::Unknown,
        reason,
    })
}

fn insert_string_env(
    source: &mut EnvironmentConfigSource,
    environment: &SystemEnvironment,
    name: &'static str,
    path: &'static str,
) -> Result<(), EnvironmentConfigError> {
    let Some(raw) = read_non_empty_string(source, environment, name)? else {
        return Ok(());
    };
    source.overrides.push(EnvironmentOverride {
        name,
        path,
        value: Value::String(raw),
    });
    Ok(())
}

fn insert_port_env(
    source: &mut EnvironmentConfigSource,
    environment: &SystemEnvironment,
) -> Result<(), EnvironmentConfigError> {
    let Some(raw) = read_non_empty_string(source, environment, CYDER_PORT_ENV)? else {
        return Ok(());
    };
    let port = raw.parse::<u16>().ok().filter(|value| *value > 0).ok_or(
        EnvironmentConfigError::InvalidValue {
            name: CYDER_PORT_ENV,
            expected: "an integer in 1..=65535",
        },
    )?;
    source.overrides.push(EnvironmentOverride {
        name: CYDER_PORT_ENV,
        path: "port",
        value: serde_yaml::to_value(port).expect("u16 must serialize"),
    });
    Ok(())
}

fn insert_base_path_env(
    source: &mut EnvironmentConfigSource,
    environment: &SystemEnvironment,
) -> Result<(), EnvironmentConfigError> {
    let Some(raw) = read_non_empty_string(source, environment, CYDER_BASE_PATH_ENV)? else {
        return Ok(());
    };
    if !raw.starts_with('/') {
        return Err(EnvironmentConfigError::InvalidValue {
            name: CYDER_BASE_PATH_ENV,
            expected: "a path starting with /",
        });
    }
    source.overrides.push(EnvironmentOverride {
        name: CYDER_BASE_PATH_ENV,
        path: "base_path",
        value: Value::String(raw),
    });
    Ok(())
}

fn insert_log_level_env(
    source: &mut EnvironmentConfigSource,
    environment: &SystemEnvironment,
) -> Result<(), EnvironmentConfigError> {
    let Some(raw) = read_non_empty_string(source, environment, CYDER_LOG_LEVEL_ENV)? else {
        return Ok(());
    };
    let level = raw.to_ascii_lowercase();
    if !matches!(
        level.as_str(),
        "trace" | "debug" | "info" | "warn" | "error"
    ) {
        return Err(EnvironmentConfigError::InvalidValue {
            name: CYDER_LOG_LEVEL_ENV,
            expected: "trace, debug, info, warn, or error",
        });
    }
    source.overrides.push(EnvironmentOverride {
        name: CYDER_LOG_LEVEL_ENV,
        path: "log_level",
        value: Value::String(level),
    });
    Ok(())
}

fn insert_timezone_env(
    source: &mut EnvironmentConfigSource,
    environment: &SystemEnvironment,
) -> Result<(), EnvironmentConfigError> {
    let Some(raw) = read_non_empty_string(source, environment, CYDER_TIMEZONE_ENV)? else {
        return Ok(());
    };
    Tz::from_str(&raw).map_err(|_| EnvironmentConfigError::InvalidValue {
        name: CYDER_TIMEZONE_ENV,
        expected: "a valid IANA timezone name",
    })?;
    source.overrides.push(EnvironmentOverride {
        name: CYDER_TIMEZONE_ENV,
        path: "timezone",
        value: Value::String(raw),
    });
    Ok(())
}

fn read_non_empty_string(
    source: &mut EnvironmentConfigSource,
    environment: &SystemEnvironment,
    name: &'static str,
) -> Result<Option<String>, EnvironmentConfigError> {
    let Some(value) = environment.value(name) else {
        return Ok(None);
    };
    if value.is_empty() {
        source.ignored.push(empty_environment(name));
        return Ok(None);
    }

    let value = value
        .clone()
        .into_string()
        .map_err(|_| EnvironmentConfigError::NonUnicode { name })?;
    if value.trim().is_empty() {
        source.ignored.push(empty_environment(name));
        return Ok(None);
    }
    Ok(Some(value))
}

fn empty_environment(name: &'static str) -> IgnoredEnvironmentVariable {
    IgnoredEnvironmentVariable {
        name: name.to_string(),
        kind: IgnoredEnvironmentKind::Empty,
        reason: "empty allowlisted environment variable is treated as unset",
    }
}

#[cfg(test)]
pub(crate) fn source_from_pairs(
    pairs: &[(&str, &str)],
) -> Result<EnvironmentConfigSource, EnvironmentConfigError> {
    EnvironmentConfigSource::from_environment(SystemEnvironment::from_pairs(pairs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlisted_environment_source_maps_only_the_six_canonical_fields() {
        let source = source_from_pairs(&[
            (CYDER_HOST_ENV, "127.0.0.1"),
            (CYDER_PORT_ENV, "9000"),
            (CYDER_BASE_PATH_ENV, "/gateway"),
            (CYDER_LOG_LEVEL_ENV, "DEBUG"),
            (CYDER_TIMEZONE_ENV, "Asia/Shanghai"),
            (
                CYDER_MANAGER_AUTH_BROWSER_ORIGIN_ENV,
                "https://admin.example.com",
            ),
            ("CYDER_DB_URL", "postgres://ignored"),
        ])
        .expect("environment should parse");
        assert_eq!(
            source
                .overrides
                .iter()
                .map(|item| (item.name, item.path))
                .collect::<Vec<_>>(),
            vec![
                (CYDER_BASE_PATH_ENV, "base_path"),
                (CYDER_HOST_ENV, "host"),
                (CYDER_LOG_LEVEL_ENV, "log_level"),
                (
                    CYDER_MANAGER_AUTH_BROWSER_ORIGIN_ENV,
                    "manager_auth.browser_origin"
                ),
                (CYDER_PORT_ENV, "port"),
                (CYDER_TIMEZONE_ENV, "timezone"),
            ]
        );
        assert_eq!(source.ignored.len(), 1);
        assert_eq!(source.ignored[0].name, "CYDER_DB_URL");
    }

    #[test]
    fn invalid_values_report_only_the_variable_name() {
        for (name, value) in [
            (CYDER_PORT_ENV, "not-a-port"),
            (CYDER_TIMEZONE_ENV, "Not/AZone"),
        ] {
            let error = source_from_pairs(&[(name, value)]).expect_err("invalid value should fail");
            let message = error.to_string();
            assert!(message.contains(name));
            assert!(!message.contains(value));
        }
    }

    #[test]
    fn unknown_legacy_and_empty_variables_are_value_free_facts() {
        let source = source_from_pairs(&[
            ("LOG_LEVEL", "secret-debug-value"),
            ("DB_URL", "postgres://secret@ignored"),
            ("CYDER_DB_URL", "postgres://secret@ignored"),
            (CYDER_HOST_ENV, "  "),
        ])
        .expect("ignored variables should not fail parsing");
        assert!(source.overrides.is_empty());
        assert_eq!(
            source
                .ignored
                .iter()
                .map(|item| (item.name.as_str(), item.kind))
                .collect::<Vec<_>>(),
            vec![
                ("CYDER_DB_URL", IgnoredEnvironmentKind::Unknown),
                (CYDER_HOST_ENV, IgnoredEnvironmentKind::Empty),
                ("DB_URL", IgnoredEnvironmentKind::Unknown),
                ("LOG_LEVEL", IgnoredEnvironmentKind::Unknown),
            ]
        );
        let debug = format!("{source:?}");
        assert!(!debug.contains("secret-debug-value"));
        assert!(!debug.contains("postgres://secret@ignored"));
    }
}
