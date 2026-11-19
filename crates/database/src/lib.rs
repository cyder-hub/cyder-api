//! Persistence contracts and implementations for the Cyder gateway.

mod bootstrap;
mod config;
mod schema;
mod secret;

pub use config::DatabaseIoConfig;
pub use secret::{
    IncompleteStoredSecret, StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState,
    StoredSecretEnvelope, StoredSecretEnvelopeState,
};

use serde::Serialize;
use std::error::Error as StdError;
use std::fmt;
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};

pub mod api_key;
pub mod catalog;
pub mod credit_account;
pub mod credit_replenishment;
pub mod current_rows;
pub mod error;
pub mod fx_rate;
pub mod logical_public_name;
pub mod model_diagnostics;
pub mod operation_audit;
pub mod pricing_schedule;
pub mod provider;
pub mod query;
#[path = "request_artifact/current.rs"]
pub mod request_artifact;
pub mod request_patch;
pub mod runtime;
pub mod sensitive_content;
pub mod startup;
pub mod statistics;
pub mod system_setting;
pub mod terminal;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod user;
pub mod user_admission_policy;
pub mod user_auth;
pub mod user_group;
pub mod user_key_policy;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::TestDatabase;

pub(crate) enum DbType {
    Postgres,
    Sqlite,
}

fn parse_db_type(db_url: &str) -> DbType {
    if db_url.starts_with("postgres") {
        DbType::Postgres
    } else {
        DbType::Sqlite
    }
}

#[derive(Debug)]
pub enum DatabaseInitError {
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    SqliteConnection {
        path: PathBuf,
        source: String,
    },
    PostgresConnection {
        source: String,
    },
    SqlitePragma {
        path: PathBuf,
        source: String,
    },
    Migration {
        backend: &'static str,
        source: String,
    },
}

impl fmt::Display for DatabaseInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                operation,
                path,
                source,
            } => write!(f, "failed to {operation} '{}': {source}", path.display()),
            Self::SqliteConnection { path, source } => write!(
                f,
                "failed to establish sqlite migration connection for '{}': {source}",
                path.display()
            ),
            Self::PostgresConnection { source } => {
                write!(
                    f,
                    "failed to establish postgres migration connection: {source}"
                )
            }
            Self::SqlitePragma { path, source } => write!(
                f,
                "failed to apply sqlite pragmas for '{}': {source}",
                path.display()
            ),
            Self::Migration { backend, source } => {
                write!(f, "failed to run {backend} migrations: {source}")
            }
        }
    }
}

impl DatabaseInitError {
    pub fn category(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io",
            Self::SqliteConnection { .. } => "sqlite_connection",
            Self::PostgresConnection { .. } => "postgres_connection",
            Self::SqlitePragma { .. } => "sqlite_pragma",
            Self::Migration { .. } => "migration",
        }
    }
}

impl StdError for DatabaseInitError {}

pub(crate) use schema::postgres as _postgres_schema;
pub(crate) use schema::sqlite as _sqlite_schema;

pub(crate) fn ensure_sqlite_db_file(db_url: &str) -> Result<(), DatabaseInitError> {
    if db_url == ":memory:" {
        return Ok(());
    }
    let db_path = Path::new(db_url);
    if db_path.exists() {
        if db_path.is_file() {
            return Ok(());
        }
        return Err(DatabaseInitError::Io {
            operation: "create sqlite database file",
            path: db_path.to_path_buf(),
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "path exists but is not a file",
            ),
        });
    }

    if let Some(parent_dir) = db_path.parent().filter(|path| !path.as_os_str().is_empty()) {
        if parent_dir.exists() && !parent_dir.is_dir() {
            return Err(DatabaseInitError::Io {
                operation: "create sqlite database directory",
                path: parent_dir.to_path_buf(),
                source: io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "path exists but is not a directory",
                ),
            });
        }
        if !parent_dir.exists() {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder
                .create(parent_dir)
                .map_err(|source| DatabaseInitError::Io {
                    operation: "create sqlite database directory",
                    path: parent_dir.to_path_buf(),
                    source,
                })?;
        }
    }

    // Concurrent first startups must never truncate the other initializer's file.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(db_path) {
        Ok(_) => {}
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists && db_path.is_file() => {}
        Err(source) => {
            return Err(DatabaseInitError::Io {
                operation: "create sqlite database file",
                path: db_path.to_path_buf(),
                source,
            });
        }
    }
    Ok(())
}

pub type DbResult<T> = Result<T, error::PersistenceError>;

#[derive(Serialize)]
pub struct ListResult<T> {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub list: Vec<T>,
}
