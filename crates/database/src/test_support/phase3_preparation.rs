//! Explicit isolated boundary probes; no product command or development DB selection.
pub use crate::bootstrap::database_refactor_phase3::{
    FailurePoint, MigrationCode, MigrationError, MigrationReport, TARGET_MANIFEST, VERSION,
};
use diesel::{PgConnection, SqliteConnection};

pub fn migrate_sqlite(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport, MigrationError> {
    crate::bootstrap::database_refactor_phase3::sqlite::apply(conn, now, fault)
}
pub fn validate_target_sqlite(conn: &mut SqliteConnection) -> Result<(), MigrationError> {
    crate::bootstrap::database_refactor_phase3::sqlite::validate_target(conn)
}

pub fn migrate_postgres(
    conn: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport, MigrationError> {
    crate::bootstrap::database_refactor_phase3::postgres::apply(conn, now, fault)
}
pub fn validate_target_postgres(conn: &mut PgConnection) -> Result<(), MigrationError> {
    crate::bootstrap::database_refactor_phase3::postgres::validate_target(conn)
}
pub fn target_postgres_catalog(
    conn: &mut PgConnection,
) -> Result<serde_json::Value, MigrationError> {
    crate::bootstrap::database_refactor_phase3::postgres::target_catalog(conn)
}

/// Normal Current owner, including its full historical-prefix transaction.
pub fn current_sqlite(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<(), String> {
    crate::bootstrap::current::sqlite_at(
        conn,
        &super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        now,
        fault,
    )
    .map_err(|e| e.to_string())
}
pub fn current_postgres(
    conn: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<(), String> {
    crate::bootstrap::current::postgres_at(
        conn,
        &super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        now,
        fault,
    )
    .map_err(|e| e.to_string())
}
