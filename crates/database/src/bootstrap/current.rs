//! Current29 startup owns the complete supported prefix upgrade transaction.
//! Historical28 conversion is reused verbatim inside this owner's transaction.
use super::{
    MigrationBootstrapResult, MigrationState, database_refactor_phase1 as phase1,
    database_refactor_phase2::{self as phase2, FailurePoint, MigrationReport},
    require_supported_origin,
};
use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
use cyder_tools::log::info;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::{SimpleConnection, TransactionManager},
    sql_types::BigInt,
};

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

fn number(conn: &mut SqliteConnection, sql: &str) -> MigrationBootstrapResult<i64> {
    Ok(diesel::sql_query(sql).get_result::<Number>(conn)?.value)
}

pub(super) fn sqlite(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    sqlite_at(
        conn,
        generator,
        currency,
        chrono::Utc::now().timestamp_millis(),
        FailurePoint::None,
    )
}

pub(crate) fn sqlite_at(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: FailurePoint,
) -> MigrationBootstrapResult {
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err("Current29 requires a bootstrap-owned outer transaction".into());
    }
    require_supported_origin(super::sqlite_migration_state(conn)?)?;
    if number(conn, "SELECT count(*) AS value FROM sqlite_temp_master")? != 0 {
        return Err("Current29 requires an empty temporary schema".into());
    }
    let fk = number(
        conn,
        "SELECT foreign_keys AS value FROM pragma_foreign_keys",
    )?;
    let alter = number(
        conn,
        "SELECT legacy_alter_table AS value FROM pragma_legacy_alter_table",
    )?;
    let temp = number(conn, "SELECT temp_store AS value FROM pragma_temp_store")?;
    let mut result = (|| {
        conn.batch_execute(
            "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=FILE",
        )?;
        if number(
            conn,
            "SELECT foreign_keys AS value FROM pragma_foreign_keys",
        )? != 0
        {
            return Err("Current29 cannot disable foreign keys inside a caller transaction".into());
        }
        conn.immediate_transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
            // Re-read under the native write lock, including after a competing startup.
            let state = super::sqlite_migration_state(conn)?;
            require_supported_origin(state)?;
            if state == MigrationState::Current {
                phase2::sqlite::validate_target(conn)?;
                return Ok(MigrationReport {
                    applied: false,
                    preparation: None,
                });
            }
            if state != MigrationState::Source28 {
                phase1::sqlite::apply(
                    conn,
                    generator,
                    currency,
                    now,
                    phase1::prepare::FailurePoint::None,
                )?;
            }
            Ok(phase2::sqlite::apply_in_transaction(conn, now, fault)?)
        })
    })();
    if result.is_err() {
        if let Err(error) = phase2::sqlite::rollback_open_transaction(conn) {
            result = Err(error.into());
        }
    }
    let restored = conn.batch_execute(&format!(
        "PRAGMA legacy_alter_table={alter}; PRAGMA foreign_keys={fk}; PRAGMA temp_store={temp}"
    ));
    let report = match (result, restored) {
        (Err(error), Ok(())) => return Err(error),
        (Err(error), Err(_)) => {
            return Err(format!("{error}; Current29 connection restore failed").into());
        }
        (Ok(_), Err(_)) => return Err("Current29 committed; connection restore failed".into()),
        (Ok(report), Ok(())) => report,
    };
    log_committed("SQLite", report);
    Ok(())
}

pub(super) fn postgres(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    postgres_at(
        conn,
        generator,
        currency,
        chrono::Utc::now().timestamp_millis(),
        FailurePoint::None,
    )
}

pub(crate) fn postgres_at(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: FailurePoint,
) -> MigrationBootstrapResult {
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err("Current29 requires a bootstrap-owned outer transaction".into());
    }
    if diesel::sql_query(
        "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
    )
    .get_result::<Number>(conn)?
    .value
        != 0
    {
        return Err("Current29 requires an empty temporary schema".into());
    }
    let report = conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
        // Database-local transaction lock also covers an empty schema, before
        // Diesel creates the registration table. Native table locks remain in29.
        conn.batch_execute(
            "SET LOCAL lock_timeout='10s'; SELECT pg_advisory_xact_lock(731702201,29)",
        )?;
        let state = super::postgres_migration_state(conn)?;
        require_supported_origin(state)?;
        if !matches!(state, MigrationState::Current | MigrationState::Source28) {
            phase1::postgres::apply(
                conn,
                generator,
                currency,
                now,
                phase1::prepare::FailurePoint::None,
            )?;
        }
        Ok(phase2::postgres::apply_in_transaction(conn, now, fault)?)
    })?;
    log_committed("PostgreSQL", report);
    Ok(())
}

fn log_committed(backend: &str, report: MigrationReport) {
    if let Some(s) = report.preparation {
        info!(
            "Current29 {} migration committed: version={}, reset_wallets={}, reset_plans={}, affected_closed_users={}",
            backend,
            phase2::VERSION,
            s.reset_wallets,
            s.reset_plans,
            s.closed_wallets
        );
    }
}
