//! Source31 → Current32 changes only two Provider TEXT constraints.
mod apply;
pub(crate) mod postgres;
mod postgres_catalog;
pub(crate) mod sqlite;
#[path = "../database_refactor_phase3/sqlite_tokens.rs"]
mod sqlite_tokens;

use std::collections::BTreeMap;

pub const VERSION: &str = "20261102120000";
pub const TARGET_MANIFEST: &str = include_str!("target-manifest.json");
pub(crate) type Result<T = ()> = std::result::Result<T, MigrationError>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationCode {
    SourceBoundary,
    Catalog,
    InvalidSource,
    Preservation,
    Database,
    InjectedFailure,
}
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Provider32 migration {code:?}: {field}")]
pub struct MigrationError {
    pub code: MigrationCode,
    pub field: &'static str,
}
fn error(code: MigrationCode, _: Option<i64>, field: &'static str) -> MigrationError {
    MigrationError { code, field }
}
fn db(field: &'static str) -> MigrationError {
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
    AfterCopy,
    AfterReplaceConstraints,
    BeforeRegistration,
    AfterRegistrationBeforeCommit,
}
impl FailurePoint {
    fn check(self, at: Self) -> Result {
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
}
fn manifest() -> Result<BTreeMap<String, Vec<String>>> {
    serde_json::from_str(TARGET_MANIFEST).map_err(|_| db("target manifest"))
}
fn is_target(versions: &[String]) -> bool {
    versions.len() == 32
        && versions[31] == VERSION
        && super::request_evidence_v24::is_target(&versions[..31])
}
fn source_or_target(versions: &[String]) -> Result<bool> {
    if is_target(versions) {
        Ok(false)
    } else if super::request_evidence_v24::is_target(versions) {
        Ok(true)
    } else {
        Err(error(
            MigrationCode::SourceBoundary,
            None,
            "requires exact source31 or target32 registration",
        ))
    }
}
