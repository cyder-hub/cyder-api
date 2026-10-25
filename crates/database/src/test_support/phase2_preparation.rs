//! Connection-owned preparation probes. No product migration entry point.
use crate::bootstrap::database_refactor_phase2::{self as phase2, source::SourceConnection};
use diesel::{PgConnection, SqliteConnection};
pub use phase2::{
    FailurePoint, MigrationReport, PreparationCode, PreparationError, PreparationSummary,
};

/// Caller owns a test-local outer transaction and the resulting temp tables.
pub fn prepare_sqlite(
    conn: &mut SqliteConnection,
    now: i64,
) -> Result<PreparationSummary, PreparationError> {
    Ok(phase2::prepare(&mut SourceConnection::Sqlite(conn), now)?.summary)
}
pub fn verify_unchanged_sqlite(conn: &mut SqliteConnection) -> Result<(), PreparationError> {
    phase2::preservation::verify_unchanged(&mut SourceConnection::Sqlite(conn))
}
pub fn discard_sqlite(conn: &mut SqliteConnection) -> Result<(), PreparationError> {
    phase2::preservation::discard(&mut SourceConnection::Sqlite(conn))
}
pub fn closed_users_sqlite(
    conn: &mut SqliteConnection,
    after: i64,
) -> Result<Vec<i64>, PreparationError> {
    phase2::closed_users(&mut SourceConnection::Sqlite(conn), after)
}

/// Explicit isolated Source28→29 boundary; does not execute older prefix steps.
pub fn migrate_sqlite(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport, PreparationError> {
    phase2::sqlite::apply(conn, now, fault)
}

pub fn validate_target_sqlite(conn: &mut SqliteConnection) -> Result<(), PreparationError> {
    phase2::sqlite::validate_target(conn)
}

pub fn prepare_postgres(
    conn: &mut PgConnection,
    now: i64,
) -> Result<PreparationSummary, PreparationError> {
    Ok(phase2::prepare(&mut SourceConnection::Postgres(conn), now)?.summary)
}
pub fn discard_postgres(conn: &mut PgConnection) -> Result<(), PreparationError> {
    phase2::preservation::discard(&mut SourceConnection::Postgres(conn))
}
pub fn migrate_postgres(
    conn: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport, PreparationError> {
    phase2::postgres::apply(conn, now, fault)
}
pub fn validate_target_postgres(conn: &mut PgConnection) -> Result<(), PreparationError> {
    phase2::postgres::validate_target(conn)
}

/// Real Current owner with a fixed test clock/fault, not a separate migration implementation.
pub fn current_sqlite(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<(), String> {
    crate::bootstrap::current::sqlite_with_phase2_fault(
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
    crate::bootstrap::current::postgres_with_phase2_fault(
        conn,
        &super::test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        now,
        fault,
    )
    .map_err(|e| e.to_string())
}

pub fn historical_sqlite(conn: &mut SqliteConnection, steps: usize) -> Result<(), String> {
    crate::bootstrap::historical_fixture::sqlite(conn, steps).map_err(|e| e.to_string())
}
pub fn historical_postgres(conn: &mut PgConnection, steps: usize) -> Result<(), String> {
    crate::bootstrap::historical_fixture::postgres(conn, steps).map_err(|e| e.to_string())
}
