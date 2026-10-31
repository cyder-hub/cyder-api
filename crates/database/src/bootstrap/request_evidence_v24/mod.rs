//! Transactional Source30 → V24. Legacy parsing is confined to this upgrade boundary.
mod apply;
mod convert;
pub(crate) mod postgres;
mod postgres_catalog;
mod source;
pub(crate) mod sqlite;
#[path = "../database_refactor_phase3/sqlite_tokens.rs"]
mod sqlite_tokens;

use serde::Serialize;
use std::collections::BTreeMap;

pub const VERSION: &str = "20261030120000";
pub const TARGET_MANIFEST: &str = include_str!("target-manifest.json");
pub(crate) type Result<T = ()> = std::result::Result<T, MigrationError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum MigrationCode {
    SourceBoundary,
    Catalog,
    InvalidSource,
    FinancialMismatch,
    Preservation,
    Database,
    InjectedFailure,
}
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize)]
#[error("V24 migration {code:?}: record={record_id:?}, {field}")]
pub struct MigrationError {
    pub code: MigrationCode,
    pub record_id: Option<i64>,
    pub field: &'static str,
}
pub(crate) fn error(
    code: MigrationCode,
    record_id: Option<i64>,
    field: &'static str,
) -> MigrationError {
    MigrationError {
        code,
        record_id,
        field,
    }
}
pub(crate) fn db(field: &'static str) -> MigrationError {
    error(MigrationCode::Database, None, field)
}
impl From<diesel::result::Error> for MigrationError {
    fn from(_: diesel::result::Error) -> Self {
        db("database operation")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailurePoint {
    None,
    AfterSnapshot,
    AfterCopy,
    AfterReplace,
    BeforeRegistration,
}
impl FailurePoint {
    pub(crate) fn check(self, at: Self) -> Result {
        if self == at {
            Err(error(MigrationCode::InjectedFailure, None, "test fault"))
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    pub applied: bool,
    pub converted_requests: u64,
}
pub(crate) fn manifest() -> Result<BTreeMap<String, Vec<String>>> {
    serde_json::from_str(TARGET_MANIFEST).map_err(|_| db("target manifest"))
}
pub(crate) fn is_target(versions: &[String]) -> bool {
    versions.len() == 31
        && versions.last().is_some_and(|v| v == VERSION)
        && super::database_refactor_phase3::is_target30(&versions[..30])
}
pub(crate) fn source_or_target(versions: &[String]) -> Result<bool> {
    if is_target(versions) {
        Ok(false)
    } else if super::database_refactor_phase3::is_target30(versions) {
        Ok(true)
    } else {
        Err(error(
            MigrationCode::SourceBoundary,
            None,
            "requires exact Source30 or target31 registration",
        ))
    }
}
pub(crate) fn fields(columns: &[String]) -> String {
    super::database_refactor_phase3::fields(columns)
}
