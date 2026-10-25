//! Explicit Source29→30 boundary. Current is switched only after both backends pass.
pub(crate) mod postgres;
mod postgres_catalog;
pub(crate) mod sqlite;
mod sqlite_tokens;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

pub const VERSION: &str = "20261022120000";
pub const TARGET_MANIFEST: &str = include_str!("target-manifest.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum MigrationCode {
    SourceBoundary,
    Catalog,
    InvalidSource,
    Preservation,
    Database,
    InjectedFailure,
}

/// Code-owned context only; SQL errors may contain business values and never escape.
#[derive(Clone, Debug, PartialEq, Eq, Error, Serialize)]
#[error("phase3 {code:?}: {object} ({field})")]
pub struct MigrationError {
    pub code: MigrationCode,
    pub object: String,
    pub field: &'static str,
}
impl MigrationError {
    pub(crate) fn new(code: MigrationCode, object: &str, field: &'static str) -> Self {
        Self {
            code,
            object: object.into(),
            field,
        }
    }
}
impl From<diesel::result::Error> for MigrationError {
    fn from(_: diesel::result::Error) -> Self {
        db("transaction")
    }
}
pub(crate) type Result<T = ()> = std::result::Result<T, MigrationError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailurePoint {
    None,
    AfterSnapshot,
    AfterCopy,
    AfterRetirement,
    BeforeConstraintsRestore,
    BeforeRegistration,
    CorruptRetainedJson,
}
impl FailurePoint {
    pub(crate) fn check(self, at: Self) -> Result {
        if self == at {
            Err(MigrationError::new(
                MigrationCode::InjectedFailure,
                "migration",
                "test fault",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    pub applied: bool,
}

pub(crate) fn manifest() -> Result<BTreeMap<String, Vec<String>>> {
    serde_json::from_str(TARGET_MANIFEST).map_err(|_| db("target manifest"))
}
pub(crate) fn is_source29(versions: &[String]) -> bool {
    serde_json::from_str::<Vec<String>>(include_str!("source-versions.json"))
        .is_ok_and(|expected| versions == expected)
}
pub(crate) fn is_target30(versions: &[String]) -> bool {
    versions.len() == 30
        && versions.last().is_some_and(|v| v == VERSION)
        && is_source29(&versions[..29])
}
pub(crate) fn fields(columns: &[String]) -> String {
    columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(",")
}

pub(crate) fn retained_projection(table: &str, columns: &[String]) -> String {
    if table == "request_record" {
        let mut cols = columns[..columns.len() - 2]
            .iter()
            .map(|c| format!("r.\"{c}\""))
            .collect::<Vec<_>>();
        cols.extend([
            "'STANDARD' AS request_source".into(),
            "d.upstream_request_sent_after_ms".into(),
        ]);
        format!(
            "SELECT {} FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id",
            cols.join(",")
        )
    } else if table == "request_record_data" {
        format!(
            "SELECT {},'UNKNOWN' AS request_transform_status,'UNKNOWN' AS response_transform_status,NULL AS diagnostic_json FROM request_record_data",
            fields(&columns[..columns.len() - 3])
        )
    } else {
        format!("SELECT {} FROM \"{table}\"", fields(columns))
    }
}
pub(crate) fn db(object: &str) -> MigrationError {
    MigrationError::new(MigrationCode::Database, object, "database operation")
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct CatalogObject {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(rename = "table")]
    pub owner: String,
    pub sql: String,
}
