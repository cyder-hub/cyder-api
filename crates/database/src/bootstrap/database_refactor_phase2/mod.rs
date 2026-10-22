//! Source28 preparation and29 migration; Current bootstrap owns the full prefix transaction.
mod catalog;
pub(crate) mod convert;
mod finance;
mod fx;
pub(crate) mod postgres;
mod postgres_catalog;
pub(crate) mod preservation;
pub(crate) mod schema_contract;
pub(crate) mod source;
pub(crate) mod sqlite;
mod sqlite_catalog;
mod validate;

use serde::Serialize;
use source::SourceConnection;
use thiserror::Error;

pub(crate) const VERSION: &str = "20261020120000";
pub(crate) const SESSION_REVOCATION_REASON: &str = "DATABASE_REFACTOR_PHASE2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PreparationCode {
    SourceBoundary,
    Catalog,
    Database,
    Ownership,
    InvalidValue,
    InvalidInteger,
    InvalidDigest,
    NonstandardBasis,
    UnsupportedCurrencyReference,
    Overflow,
    UnapprovedReference,
    DependencyCycle,
    Preservation,
    InjectedFailure,
}

/// Only code-owned paths and numeric identities leave this boundary. In
/// particular Diesel errors, JSON, SQL row details and Secret bytes do not.
#[derive(Clone, Debug, PartialEq, Eq, Error, Serialize)]
#[error("phase2 {code:?}: {table} row={row_id:?} related={related_id:?} field={field}")]
pub struct PreparationError {
    pub code: PreparationCode,
    pub table: &'static str,
    pub row_id: Option<i64>,
    pub related_id: Option<i64>,
    pub field: String,
}
impl PreparationError {
    pub(crate) fn new(
        code: PreparationCode,
        table: &'static str,
        row_id: Option<i64>,
        field: impl Into<String>,
    ) -> Self {
        Self {
            code,
            table,
            row_id,
            related_id: None,
            field: field.into(),
        }
    }
    pub(crate) fn related(mut self, id: i64) -> Self {
        self.related_id = Some(id);
        self
    }
}
impl From<diesel::result::Error> for PreparationError {
    fn from(_: diesel::result::Error) -> Self {
        source::db("transaction")
    }
}
pub(crate) type Result<T = ()> = std::result::Result<T, PreparationError>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PreparationSummary {
    pub retained_cards: i64,
    pub retained_price_versions: i64,
    pub removed_unsupported_cards: i64,
    pub retained_calendar_versions: i64,
    pub reset_wallets: i64,
    pub closed_wallets: i64,
    pub reset_plans: i64,
    pub removed_plan_versions: i64,
    pub retained_fx_fact_id: Option<i64>,
    pub sessions_to_revoke: i64,
}
pub(crate) struct PreparedMigration {
    pub catalog: catalog::SourceCatalog,
    pub summary: PreparationSummary,
}

/// Fault injection has no configuration, environment or product API surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailurePoint {
    None,
    AfterPreparation,
    AfterHistoryClear,
    AfterConfigCopy,
    BeforeConstraintsRestore,
    BeforeRegistration,
}
impl FailurePoint {
    pub(crate) fn check(self, at: Self) -> Result {
        if self != Self::None && self == at {
            Err(PreparationError::new(
                PreparationCode::InjectedFailure,
                "migration",
                None,
                "test fault",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    pub applied: bool,
    pub preparation: Option<PreparationSummary>,
}

/// The caller owns one outer transaction, all staging, DDL and registration.
/// No authoritative table is mutated here. Task9/10 apply the prepared values.
pub(crate) fn prepare(source: &mut SourceConnection<'_>, now: i64) -> Result<PreparedMigration> {
    safe_time(now, "migration", None)?;
    let catalog = catalog::inspect(source)?;
    validate::source_values(source, now)?;
    let mut summary = PreparationSummary::default();
    summary.retained_calendar_versions = source.count(
        "pricing_schedule_version",
        "SELECT COUNT(*) AS value FROM pricing_schedule_version",
    )?;
    preservation::snapshot_unchanged(source)?;
    convert::stage(source, now, &mut summary)?;
    finance::stage(source, now, &mut summary)?;
    preservation::stage_sessions_and_settings(source, now, &mut summary)?;
    fx::stage(source, now, &mut summary)?;
    Ok(PreparedMigration { catalog, summary })
}
/// Report every affected CLOSED User in fixed-size pages without retaining a
/// potentially large list in the migration summary or exposing account Secrets.
pub(crate) fn closed_users(source: &mut SourceConnection<'_>, after: i64) -> Result<Vec<i64>> {
    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type=diesel::sql_types::BigInt)]
        user_id: i64,
    }
    Ok(source
        .load::<Row>(
            "credit_account",
            "SELECT user_id FROM phase2_closed_wallet WHERE user_id>$1 ORDER BY user_id LIMIT 64",
            after,
        )?
        .into_iter()
        .map(|r| r.user_id)
        .collect())
}
impl PreparedMigration {
    pub(crate) fn assert_target(&self, source: &mut SourceConnection<'_>) -> Result {
        preservation::verify_target(source)
    }
    pub(crate) fn discard_staging(&self, source: &mut SourceConnection<'_>) -> Result {
        preservation::discard(source)
    }
}
pub(crate) fn safe_time(value: i64, table: &'static str, id: Option<i64>) -> Result {
    if !(0..=9_007_199_254_740_991).contains(&value) {
        return Err(PreparationError::new(
            PreparationCode::InvalidValue,
            table,
            id,
            "timestamp",
        ));
    }
    Ok(())
}
pub(crate) fn next_revision(value: i64, table: &'static str, id: i64) -> Result<i64> {
    if value < 0 {
        return Err(PreparationError::new(
            PreparationCode::InvalidValue,
            table,
            Some(id),
            "revision",
        ));
    }
    value.checked_add(1).ok_or_else(|| {
        PreparationError::new(PreparationCode::Overflow, table, Some(id), "revision")
    })
}
pub(crate) fn fields(columns: &[&str]) -> String {
    columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests;
