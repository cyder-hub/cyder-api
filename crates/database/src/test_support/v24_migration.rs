//! Isolated, explicit step31 boundary probes.
pub use crate::bootstrap::request_evidence_v24::{
    FailurePoint, MigrationCode, MigrationError, MigrationReport, TARGET_MANIFEST, VERSION,
};
use diesel::{PgConnection, SqliteConnection};
pub fn migrate_sqlite(
    c: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport, MigrationError> {
    crate::bootstrap::request_evidence_v24::sqlite::apply(c, now, fault)
}
pub fn migrate_postgres(
    c: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport, MigrationError> {
    crate::bootstrap::request_evidence_v24::postgres::apply(c, now, fault)
}
pub fn validate_sqlite(c: &mut SqliteConnection) -> Result<(), MigrationError> {
    crate::bootstrap::request_evidence_v24::sqlite::validate_target(c)
}
pub fn validate_postgres(c: &mut PgConnection) -> Result<(), MigrationError> {
    crate::bootstrap::request_evidence_v24::postgres::validate_target(c)
}
pub fn postgres_catalog(c: &mut PgConnection) -> Result<serde_json::Value, MigrationError> {
    crate::bootstrap::request_evidence_v24::postgres::target_catalog(c)
}
pub fn current_sqlite(
    c: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<(), String> {
    crate::bootstrap::current::sqlite_v24_at(
        c,
        super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        now,
        fault,
    )
    .map_err(|e| e.to_string())
}
pub fn current_postgres(c: &mut PgConnection, now: i64, fault: FailurePoint) -> Result<(), String> {
    crate::bootstrap::current::postgres_v24_at(
        c,
        super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        now,
        fault,
    )
    .map_err(|e| e.to_string())
}
