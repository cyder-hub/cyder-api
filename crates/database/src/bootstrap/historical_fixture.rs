//! Explicit historical boundaries for migration acceptance, never product selection.

use super::*;

fn state(steps: usize) -> MigrationBootstrapResult<MigrationState> {
    let states = [
        MigrationState::SourceCurrent,
        MigrationState::UserFoundation,
        MigrationState::UserLogin,
        MigrationState::UserConsole,
        MigrationState::SensitiveContent,
        MigrationState::UserRoles,
        MigrationState::SelfStatistics,
        MigrationState::OperationAudit,
        MigrationState::OperationsStatistics,
        MigrationState::OperationsNotifications,
    ];
    steps
        .checked_sub(16)
        .and_then(|i| states.get(i))
        .copied()
        .ok_or_else(|| "historical fixture requires16—29 steps".into())
}

pub(crate) fn sqlite(conn: &mut SqliteConnection, steps: usize) -> MigrationBootstrapResult {
    let generator = &IdGenerator::new(0);
    let currency = AccountCurrency::Usd;
    match steps {
        29 => {
            sqlite(conn, 28)?;
            database_refactor_phase2::sqlite::apply(
                conn,
                1_800_000_000_000,
                database_refactor_phase2::FailurePoint::None,
            )
            .map(|_| ())
            .map_err(|e| e.into())
        }
        28 => database_refactor_phase1::sqlite::apply(
            conn,
            generator,
            currency,
            1_800_000_000_000,
            database_refactor_phase1::prepare::FailurePoint::None,
        )
        .map(|_| ()),
        27 => {
            run_sqlite_migrations_to_target(conn, generator, currency, MigrationTarget::FactsOnly27)
        }
        26 => run_sqlite_migrations_to_target(conn, generator, currency, MigrationTarget::Summary),
        _ => run_sqlite_migrations_to_target(
            conn,
            generator,
            currency,
            MigrationTarget::Historical(state(steps)?),
        ),
    }
}

pub(crate) fn postgres(conn: &mut PgConnection, steps: usize) -> MigrationBootstrapResult {
    let generator = &IdGenerator::new(0);
    let currency = AccountCurrency::Usd;
    match steps {
        29 => {
            postgres(conn, 28)?;
            database_refactor_phase2::postgres::apply(
                conn,
                1_800_000_000_000,
                database_refactor_phase2::FailurePoint::None,
            )
            .map(|_| ())
            .map_err(|e| e.into())
        }
        28 => database_refactor_phase1::postgres::apply(
            conn,
            generator,
            currency,
            1_800_000_000_000,
            database_refactor_phase1::prepare::FailurePoint::None,
        )
        .map(|_| ()),
        27 => run_postgres_migrations_to_target(
            conn,
            generator,
            currency,
            MigrationTarget::FactsOnly27,
        ),
        26 => {
            run_postgres_migrations_to_target(conn, generator, currency, MigrationTarget::Summary)
        }
        _ => run_postgres_migrations_to_target(
            conn,
            generator,
            currency,
            MigrationTarget::Historical(state(steps)?),
        ),
    }
}
