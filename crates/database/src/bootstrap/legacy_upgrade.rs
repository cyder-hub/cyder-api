//! Exact R9.9 terminal-schema to R10.1 in-place transition.
//!
//! The admission fingerprint and complete five-version registration are checked
//! before these routines are reachable. R10.1-owned configuration and request
//! graphs are rebuilt, while unrelated operational domains are copied through
//! transaction-local tables and restored into the new baseline.

use diesel::{Connection, PgConnection, SqliteConnection, connection::SimpleConnection};

use super::MigrationBootstrapResult;

const SQLITE_PRESERVE: &str = include_str!("sqlite_legacy_preserve.sql");
const SQLITE_CLEANUP: &str = include_str!("sqlite_legacy_cleanup.sql");
const SQLITE_RESTORE: &str = include_str!("sqlite_legacy_restore.sql");
const POSTGRES_PRESERVE: &str = include_str!("postgres_legacy_preserve.sql");
const POSTGRES_CLEANUP: &str = include_str!("postgres_legacy_cleanup.sql");
const POSTGRES_RESTORE: &str = include_str!("postgres_legacy_restore.sql");

const SQLITE_BASELINE_DOWN: &str = include_str!(
    "../../migrations/sqlite_channel/2026-09-16-090000_r101_channel_baseline/down.sql"
);
const SQLITE_BASELINE_UP: &str =
    include_str!("../../migrations/sqlite_channel/2026-09-16-090000_r101_channel_baseline/up.sql");
const POSTGRES_BASELINE_DOWN: &str = include_str!(
    "../../migrations/postgres_channel/2026-09-16-090000_r101_channel_baseline/down.sql"
);
const POSTGRES_BASELINE_UP: &str = include_str!(
    "../../migrations/postgres_channel/2026-09-16-090000_r101_channel_baseline/up.sql"
);

pub(super) fn sqlite(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    connection.batch_execute("PRAGMA foreign_keys = OFF;")?;
    let result = connection.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|tx| {
        tx.batch_execute(SQLITE_PRESERVE)?;
        tx.batch_execute(SQLITE_BASELINE_DOWN)?;
        tx.batch_execute(SQLITE_CLEANUP)?;
        tx.batch_execute(SQLITE_BASELINE_UP)?;
        tx.batch_execute(SQLITE_RESTORE)?;
        tx.batch_execute(super::SQLITE_CHANNEL_POLICY_UP)?;
        tx.batch_execute(
            "INSERT INTO __diesel_schema_migrations(version) VALUES('20260918090000');",
        )?;
        super::validate_sqlite_foreign_keys(tx)?;
        Ok(())
    });
    let foreign_keys = connection.batch_execute("PRAGMA foreign_keys = ON;");
    result?;
    foreign_keys?;
    Ok(())
}

pub(super) fn postgres(connection: &mut PgConnection) -> MigrationBootstrapResult {
    connection.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|tx| {
        tx.batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")?;
        tx.batch_execute(POSTGRES_PRESERVE)?;
        tx.batch_execute(POSTGRES_BASELINE_DOWN)?;
        tx.batch_execute(POSTGRES_CLEANUP)?;
        tx.batch_execute(POSTGRES_BASELINE_UP)?;
        tx.batch_execute("SET CONSTRAINTS ALL DEFERRED;")?;
        tx.batch_execute(POSTGRES_RESTORE)?;
        tx.batch_execute(super::POSTGRES_CHANNEL_POLICY_UP)?;
        tx.batch_execute(
            "INSERT INTO __diesel_schema_migrations(version) VALUES('20260918090000');",
        )?;
        Ok(())
    })?;
    Ok(())
}
