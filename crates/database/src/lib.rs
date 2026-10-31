//! Persistence contracts and implementations for the Cyder gateway.

mod bootstrap;
#[cfg(any(test, feature = "test-support"))]
pub use bootstrap::database_refactor_phase1::prepare::FailurePoint as Phase1MigrationFailure;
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
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

pub mod api_key;
#[cfg(any(test, feature = "test-support"))]
pub mod api_key_acl_rule;
pub mod catalog_v2;
#[cfg(any(test, feature = "test-support"))]
pub mod cost_v7;
#[cfg(any(test, feature = "test-support"))]
pub mod credit;
#[path = "credit_account/current.rs"]
pub mod credit_account;
#[path = "credit_replenishment/current.rs"]
pub mod credit_replenishment;
pub mod current_rows;
pub mod error;
#[cfg(any(test, feature = "test-support"))]
pub mod fx;
#[path = "fx_rate/current.rs"]
pub mod fx_rate;
#[cfg(any(test, feature = "test-support"))]
#[path = "credit_account/mod.rs"]
mod historical_credit_account;
#[cfg(any(test, feature = "test-support"))]
#[path = "credit_replenishment/mod.rs"]
mod historical_credit_replenishment;
#[cfg(any(test, feature = "test-support"))]
#[path = "fx_rate/mod.rs"]
mod historical_fx_rate;
#[cfg(any(test, feature = "test-support"))]
#[path = "query_v2.rs"]
mod historical_query_v2;
#[cfg(any(test, feature = "test-support"))]
#[path = "request_artifact.rs"]
mod historical_request_artifact;
#[cfg(any(test, feature = "test-support"))]
pub mod legacy_schedule_check;
pub mod logical_public_name;
#[cfg(any(test, feature = "test-support"))]
pub mod manager_auth;
pub mod model_diagnostics;
pub mod operation_audit;
pub mod pricing_schedule;
pub mod provider;
#[path = "query_v2/current.rs"]
pub mod query_v2;
#[path = "request_artifact/current.rs"]
pub mod request_artifact;
pub mod request_patch;
pub mod runtime;
pub mod sensitive_content;
pub mod startup;
pub mod statistics;
pub mod system_setting;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v17;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v18;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v19;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v20;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v21;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v22;
#[cfg(any(test, feature = "test-support"))]
pub mod terminal_v23;
pub mod terminal_v24;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod user;
pub mod user_admission_policy;
pub mod user_auth;
pub mod user_group;
pub mod user_key_policy;
#[cfg(feature = "test-support")]
pub use bootstrap::user_login::CandidateFailure;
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

#[cfg(not(any(test, feature = "test-support")))]
pub(crate) use schema::postgres as _postgres_schema;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use schema::source_postgres as _postgres_schema;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use schema::source_sqlite as _sqlite_schema;
#[cfg(not(any(test, feature = "test-support")))]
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
                #[allow(dead_code)]
                #[inline(always)]
                pub fn from_db(self) -> super::$name {
                    super::$name { $( $field: self.$field, )+ }
                }

                #[allow(dead_code)]
                #[inline(always)]
                pub fn to_db(x: &super::$name) -> Self {
                    Self { $( $field: x.$field.clone(), )+ }
                }
            }
        }
    }
}

pub(crate) use db_object;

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
    }
}

pub(crate) use db_object_no_default;

pub(crate) use bootstrap::{
    run_postgres_migrations, run_postgres_migrations_with_generator,
    run_postgres_migrations_with_generator_and_currency, run_postgres_source_migrations_for_test,
    run_sqlite_migrations, run_sqlite_migrations_with_generator,
    run_sqlite_migrations_with_generator_and_currency, run_sqlite_source_migrations_for_test,
    validate_sqlite_schema,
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

pub type DbResult<T> = Result<T, error::PersistenceError>;

#[derive(Serialize)]
pub struct ListResult<T> {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub list: Vec<T>,
}

// Explicit historical readers preserve Source27 migration assertions only.
#[cfg(any(test, feature = "test-support"))]
#[rustfmt::skip]
#[path = "test_support/source27/query_v2/mod.rs"]
pub mod source27_query_v2;
#[cfg(any(test, feature = "test-support"))]
#[rustfmt::skip]
#[path = "test_support/source27/statistics/mod.rs"]
pub mod source27_statistics;

/// Frozen Source28 statistics for historical fixtures only; Current uses V22.
#[cfg(any(test, feature = "test-support"))]
#[path = "test_support/source28/statistics/mod.rs"]
pub mod source28_statistics;
