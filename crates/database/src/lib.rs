//! Persistence contracts and implementations for the Cyder gateway.

mod config;
mod schema;
mod secret;

pub use config::DatabaseIoConfig;
pub use secret::{
    IncompleteStoredSecret, StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState,
    StoredSecretEnvelope, StoredSecretEnvelopeState,
};

#[cfg(test)]
use diesel::{Connection, connection::SimpleConnection};
use diesel::{PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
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
pub mod model_source_binding;
pub mod portable_config;
pub mod provider;
pub mod provider_runtime;
pub mod rate_card;
pub mod reported_cost_evidence;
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

// R9.9 is the deliberate clean-database boundary. Only that baseline and the
// explicitly known post-baseline increments are embedded by the product.
const SQLITE_CLEAN_BASELINE_MIGRATIONS: EmbeddedMigrations =
    embed_migrations!("migrations/sqlite_clean");
const POSTGRES_CLEAN_BASELINE_MIGRATIONS: EmbeddedMigrations =
    embed_migrations!("migrations/postgres_clean");

const TERMINAL_BASELINE_VERSION: &str = "20260907090000";
const R97_PORTABLE_V2_ONLY_VERSION: &str = "20260911090000";
const REQUEST_USD_COST_VERSION: &str = "20260915090000";
const COST_ANALYSIS_USD_PROJECTION_VERSION: &str = "20260915100000";
const PROVIDER_BALANCE_QUERY_VERSION: &str = "20260915120000";
const TERMINAL_TABLE_NAMES: &[&str] = &[
    "api_key",
    "api_key_credential",
    "api_key_quota_rollup",
    "api_key_version",
    "api_key_version_acl_rule",
    "cost_analysis_measure_projection",
    "cost_analysis_projection_state",
    "cost_analysis_request_projection",
    "cost_fact",
    "credit_account",
    "credit_adjustment_receipt",
    "credit_balance_projection",
    "credit_replenishment_cycle",
    "credit_replenishment_plan",
    "credit_replenishment_plan_version",
    "credit_settlement",
    "credit_transaction",
    "fx_rate_fact",
    "fx_rate_observation",
    "fx_rate_source_state",
    "logical_model",
    "logical_model_version",
    "manager_auth_instance",
    "manager_credential",
    "manager_totp_recovery_code",
    "metric_http_status_rollup_minute",
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_usage_rollup_minute",
    "model",
    "model_version",
    "model_version_source_binding",
    "portable_config_import_receipt",
    "pricing_adjustment",
    "provider",
    "provider_credential",
    "provider_version",
    "rate_card",
    "rate_card_version",
    "reported_cost_evidence",
    "request_artifact",
    "request_diagnostic",
    "request_patch_variant",
    "request_patch_variant_version",
    "request_record",
    "request_record_detail",
    "request_transform_issue_projection",
    "request_transform_segment_projection",
    "upstream_source",
    "upstream_source_version",
    "usage_fact",
];
const CURRENT_TABLE_NAMES: &[&str] = &[
    "api_key",
    "api_key_credential",
    "api_key_quota_rollup",
    "api_key_version",
    "api_key_version_acl_rule",
    "cost_analysis_measure_projection",
    "cost_analysis_projection_state",
    "cost_analysis_request_projection",
    "cost_fact",
    "cost_usd_backfill_run",
    "cost_usd_fact",
    "credit_account",
    "credit_adjustment_receipt",
    "credit_balance_projection",
    "credit_replenishment_cycle",
    "credit_replenishment_plan",
    "credit_replenishment_plan_version",
    "credit_settlement",
    "credit_transaction",
    "fx_rate_fact",
    "fx_rate_observation",
    "fx_rate_source_state",
    "logical_model",
    "logical_model_version",
    "manager_auth_instance",
    "manager_credential",
    "manager_totp_recovery_code",
    "metric_http_status_rollup_minute",
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_usage_rollup_minute",
    "model",
    "model_version",
    "model_version_source_binding",
    "portable_config_import_receipt",
    "pricing_adjustment",
    "provider",
    "provider_credential",
    "provider_version",
    "rate_card",
    "rate_card_version",
    "reported_cost_evidence",
    "request_artifact",
    "request_diagnostic",
    "request_patch_variant",
    "request_patch_variant_version",
    "request_record",
    "request_record_detail",
    "request_record_usd_initial",
    "request_transform_issue_projection",
    "request_transform_segment_projection",
    "upstream_source",
    "upstream_source_version",
    "usage_fact",
];

type MigrationBootstrapResult<T = ()> = Result<T, Box<dyn StdError + Send + Sync>>;

#[derive(QueryableByName)]
struct DbCountRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct DbTextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SchemaState {
    Empty,
    Known,
}

#[derive(Debug)]
struct UnsupportedSchemaError {
    backend: &'static str,
}

impl fmt::Display for UnsupportedSchemaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} database contains an old, unknown, or partial schema; R9.7 requires an empty target or an exact known baseline/increment sequence",
            self.backend
        )
    }
}

impl StdError for UnsupportedSchemaError {}

fn expected_terminal_tables() -> Vec<&'static str> {
    let mut tables = CURRENT_TABLE_NAMES.to_vec();
    tables.sort_unstable();
    tables
}

fn sqlite_schema_state(connection: &mut SqliteConnection) -> MigrationBootstrapResult<SchemaState> {
    let tables = diesel::sql_query(
        "SELECT name AS value FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
           AND name <> '__diesel_schema_migrations'
         ORDER BY name",
    )
    .load::<DbTextRow>(connection)?
    .into_iter()
    .map(|row| row.value)
    .collect::<Vec<_>>();
    let migration_table_exists = diesel::sql_query(
        "SELECT COUNT(*) AS count FROM sqlite_master
         WHERE type = 'table' AND name = '__diesel_schema_migrations'",
    )
    .get_result::<DbCountRow>(connection)?
    .count
        == 1;
    let versions = if migration_table_exists {
        diesel::sql_query(
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
        )
        .load::<DbTextRow>(connection)?
        .into_iter()
        .map(|row| row.value)
        .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    classify_schema("sqlite", &tables, &versions)
}

fn postgres_schema_state(connection: &mut PgConnection) -> MigrationBootstrapResult<SchemaState> {
    let tables = diesel::sql_query(
        "SELECT table_name AS value FROM information_schema.tables
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'
           AND table_name <> '__diesel_schema_migrations'
         ORDER BY table_name",
    )
    .load::<DbTextRow>(connection)?
    .into_iter()
    .map(|row| row.value)
    .collect::<Vec<_>>();
    let migration_table_exists = diesel::sql_query(
        "SELECT COUNT(*) AS count FROM information_schema.tables
         WHERE table_schema = current_schema()
           AND table_name = '__diesel_schema_migrations'",
    )
    .get_result::<DbCountRow>(connection)?
    .count
        == 1;
    let versions = if migration_table_exists {
        diesel::sql_query(
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
        )
        .load::<DbTextRow>(connection)?
        .into_iter()
        .map(|row| row.value)
        .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    classify_schema("postgres", &tables, &versions)
}

fn classify_schema(
    backend: &'static str,
    tables: &[String],
    versions: &[String],
) -> MigrationBootstrapResult<SchemaState> {
    if tables.is_empty() && versions.is_empty() {
        return Ok(SchemaState::Empty);
    }
    let expected = expected_terminal_tables();
    let exact_current_tables = tables
        .iter()
        .map(String::as_str)
        .eq(expected.iter().copied());
    let mut expected_baseline = TERMINAL_TABLE_NAMES.to_vec();
    expected_baseline.sort_unstable();
    let exact_baseline_tables = tables
        .iter()
        .map(String::as_str)
        .eq(expected_baseline.iter().copied());
    let known_baseline_versions = versions == [TERMINAL_BASELINE_VERSION]
        || versions == [TERMINAL_BASELINE_VERSION, R97_PORTABLE_V2_ONLY_VERSION];
    let known_current_versions = versions
        == [
            TERMINAL_BASELINE_VERSION,
            R97_PORTABLE_V2_ONLY_VERSION,
            REQUEST_USD_COST_VERSION,
            COST_ANALYSIS_USD_PROJECTION_VERSION,
            PROVIDER_BALANCE_QUERY_VERSION,
        ]
        || versions
            == [
                TERMINAL_BASELINE_VERSION,
                R97_PORTABLE_V2_ONLY_VERSION,
                REQUEST_USD_COST_VERSION,
                COST_ANALYSIS_USD_PROJECTION_VERSION,
            ]
        || versions
            == [
                TERMINAL_BASELINE_VERSION,
                R97_PORTABLE_V2_ONLY_VERSION,
                REQUEST_USD_COST_VERSION,
            ];
    if (exact_baseline_tables && known_baseline_versions)
        || (exact_current_tables && known_current_versions)
    {
        return Ok(SchemaState::Known);
    }
    Err(Box::new(UnsupportedSchemaError { backend }))
}

pub(crate) fn run_sqlite_migrations(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    let _known_state = sqlite_schema_state(connection)?;
    connection.run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)?;
    Ok(())
}

pub(crate) fn run_postgres_migrations(connection: &mut PgConnection) -> MigrationBootstrapResult {
    let _known_state = postgres_schema_state(connection)?;
    connection.run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)?;
    Ok(())
}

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
