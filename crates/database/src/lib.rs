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

#[cfg(test)]
use diesel::{Connection, SqliteConnection, connection::SimpleConnection};
use serde::Serialize;
use std::error::Error as StdError;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(test)]
use tempfile::TempDir;

pub mod api_key;
pub mod api_key_acl_rule;
pub mod api_key_rollup;
pub mod cost_analysis;
pub mod cost_fact;
pub mod cost_usd;
pub mod credit;
pub mod credit_account;
pub mod credit_replenishment;
pub mod error;
pub mod fx;
pub mod fx_rate;
pub mod logical_model;
pub mod logical_model_lifecycle;
pub mod logical_public_name;
pub mod manager_auth;
pub mod metrics;
pub mod model;
pub mod provider;
pub mod provider_runtime;
pub mod rate_card;
pub mod request_artifact;
pub mod request_diagnostic;
pub mod request_patch;
pub mod request_record;
pub mod runtime;
pub mod startup;
pub mod stat;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod transform_diagnostics;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::TestDatabase;
pub mod usage_fact;

#[cfg(test)]
mod migration_smoke_tests;

#[cfg(test)]
mod channel_migration_smoke_tests;

#[cfg(test)]
mod configuration_repository_tests;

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

#[cfg(test)]
pub(crate) fn open_test_sqlite_connection(file_name: &str) -> (TempDir, SqliteConnection) {
    let (temp_dir, db_url) = create_test_sqlite_db(file_name);
    let mut connection =
        SqliteConnection::establish(&db_url).expect("sqlite connection should be established");
    apply_test_sqlite_pragmas(&mut connection).expect("sqlite test pragmas should apply");
    (temp_dir, connection)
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
    SqliteForeignKeyCheck {
        path: PathBuf,
        violations: i64,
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
            Self::SqliteForeignKeyCheck { path, violations } => write!(
                f,
                "sqlite foreign key check failed for '{}': {violations} violation(s)",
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
            Self::SqliteForeignKeyCheck { .. } => "sqlite_foreign_key_check",
            Self::Migration { .. } => "migration",
        }
    }
}

impl StdError for DatabaseInitError {}

pub(crate) use schema::postgres as _postgres_schema;
pub(crate) use schema::sqlite as _sqlite_schema;

macro_rules! db_object {
    (
        $(
            $( #[$attr:meta] )*
            pub struct $name:ident {
                $( $( #[$field_attr:meta] )* $vis:vis $field:ident : $typ:ty ),+
                $(,)?
            }
        )+
    ) => {
        $(
            #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
            pub struct $name { $( $vis $field : $typ, )+ }
        )+

        pub(crate) mod _postgres_model {
            $( $crate::db_object! { @expand postgres |  $( #[$attr] )* | $name |  $( $( #[$field_attr] )* $field : $typ ),+ } )+
        }
        pub(crate) mod _sqlite_model {
            $( $crate::db_object! { @expand sqlite |  $( #[$attr] )* | $name |  $( $( #[$field_attr] )* $field : $typ ),+ } )+
        }
    };
    ( @expand $db_type:ident | $( #[$attr:meta] )* | $name:ident | $( $( #[$field_attr:meta] )* $vis:vis $field:ident : $typ:ty),+) => {
        paste::paste! {
            #[allow(unused_imports)] use super::*;
            #[allow(unused_imports)] use $crate::[<_ $db_type _schema>]::*;
            #[allow(unused_imports)] use diesel::prelude::*;

            $( #[$attr] )*
            pub struct [<$name Db>] { $(
                $( #[$field_attr] )* $vis $field : $typ,
            )+ }

            impl [<$name Db>] {
                // The macro deliberately provides symmetric conversions, while individual
                // Diesel row shapes may be query-only or write-only.
                #[allow(dead_code)]
                #[inline(always)]
                pub fn from_db(self) -> super::$name {
                    super::$name { $( $field: self.$field, )+ }
                }

                #[allow(dead_code)]
                #[inline(always)]
                pub fn to_db(x: &super::$name) -> Self {
                    Self {
                        $( $field: x.$field.clone(), )+
                    }
                }
            }
        }
    }
}

pub(crate) use db_object;

/// Variant of `db_object!` for aggregates that contain required domain enums
/// and therefore must not acquire an implicit Rust `Default` contract.
macro_rules! db_object_no_default {
    (
        $(
            $( #[$attr:meta] )*
            pub struct $name:ident {
                $( $( #[$field_attr:meta] )* $vis:vis $field:ident : $typ:ty ),+
                $(,)?
            }
        )+
    ) => {
        $(
            #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
            pub struct $name { $( $vis $field : $typ, )+ }
        )+

        pub(crate) mod _postgres_model {
            $( $crate::db_object! { @expand postgres |  $( #[$attr] )* | $name |  $( $( #[$field_attr] )* $field : $typ ),+ } )+
        }
        pub(crate) mod _sqlite_model {
            $( $crate::db_object! { @expand sqlite |  $( #[$attr] )* | $name |  $( $( #[$field_attr] )* $field : $typ ),+ } )+
        }
    };
}

pub(crate) use db_object_no_default;

pub(crate) use bootstrap::{
    run_postgres_migrations, run_sqlite_migrations, validate_sqlite_schema,
};

pub(crate) fn ensure_sqlite_db_file(db_url: &str) -> Result<(), DatabaseInitError> {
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
            std::fs::create_dir_all(parent_dir).map_err(|source| DatabaseInitError::Io {
                operation: "create sqlite database directory",
                path: parent_dir.to_path_buf(),
                source,
            })?;
        }
    }

    File::create(db_path).map_err(|source| DatabaseInitError::Io {
        operation: "create sqlite database file",
        path: db_path.to_path_buf(),
        source,
    })?;
    Ok(())
}

#[cfg(test)]
const SQLITE_TEST_BUSY_TIMEOUT_MS: u64 = 5_000;
#[cfg(test)]
fn create_test_sqlite_db(file_name: &str) -> (TempDir, String) {
    let temp_dir = tempfile::tempdir().expect("temp dir should be created");
    let db_url = temp_dir
        .path()
        .join(file_name)
        .to_string_lossy()
        .into_owned();
    ensure_sqlite_db_file(&db_url).expect("test sqlite db file should be created");
    (temp_dir, db_url)
}

#[cfg(test)]
fn apply_test_sqlite_pragmas(
    connection: &mut SqliteConnection,
) -> Result<(), diesel::result::Error> {
    connection.batch_execute(&format!(
        "PRAGMA journal_mode = WAL; PRAGMA busy_timeout = {SQLITE_TEST_BUSY_TIMEOUT_MS};"
    ))
}

pub type DbResult<T> = Result<T, error::PersistenceError>;

#[derive(Serialize)]
pub struct ListResult<T> {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub list: Vec<T>,
}
