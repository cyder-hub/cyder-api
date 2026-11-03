//! Current32 owns one transaction across every supported historical prefix.
use super::{
    MigrationBootstrapResult, MigrationState, database_refactor_phase1 as phase1,
    database_refactor_phase2 as phase2, database_refactor_phase3 as phase3,
    provider_go_command as provider32, request_evidence_v24 as v24, require_supported_origin,
};
use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
use cyder_tools::log::info;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::{SimpleConnection, TransactionManager},
    sql_types::{BigInt, Text},
};

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
fn number(conn: &mut SqliteConnection, sql: &str) -> MigrationBootstrapResult<i64> {
    Ok(diesel::sql_query(sql).get_result::<Number>(conn)?.value)
}
fn valid_time(now: i64) -> MigrationBootstrapResult {
    if !(0..=9_007_199_254_740_991).contains(&now) {
        return Err("Current30 migration timestamp is invalid".into());
    }
    Ok(())
}
pub(super) fn sqlite(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    sqlite_provider32_at(
        conn,
        generator,
        currency,
        chrono::Utc::now().timestamp_millis(),
        provider32::FailurePoint::None,
    )
}
pub(crate) fn sqlite_provider32_at(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: provider32::FailurePoint,
) -> MigrationBootstrapResult {
    sqlite_with_faults(
        conn,
        generator,
        currency,
        now,
        phase2::FailurePoint::None,
        phase3::FailurePoint::None,
        Some(v24::FailurePoint::None),
        Some(fault),
    )
}
pub(crate) fn sqlite_v24_at(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: v24::FailurePoint,
) -> MigrationBootstrapResult {
    sqlite_with_faults(
        conn,
        generator,
        currency,
        now,
        phase2::FailurePoint::None,
        phase3::FailurePoint::None,
        Some(fault),
        None,
    )
}
pub(crate) fn sqlite_at(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: phase3::FailurePoint,
) -> MigrationBootstrapResult {
    sqlite_with_faults(
        conn,
        generator,
        currency,
        now,
        phase2::FailurePoint::None,
        fault,
        None,
        None,
    )
}
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn sqlite_with_phase2_fault(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: phase2::FailurePoint,
) -> MigrationBootstrapResult {
    sqlite_with_faults(
        conn,
        generator,
        currency,
        now,
        fault,
        phase3::FailurePoint::None,
        Some(v24::FailurePoint::None),
        None,
    )
}
fn sqlite_with_faults(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    phase2_fault: phase2::FailurePoint,
    fault: phase3::FailurePoint,
    target24: Option<v24::FailurePoint>,
    target32: Option<provider32::FailurePoint>,
) -> MigrationBootstrapResult {
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err("Current30 requires a bootstrap-owned outer transaction".into());
    }
    valid_time(now)?;
    require_supported_origin(super::sqlite_migration_state(conn)?)?;
    if number(conn, "SELECT count(*) AS value FROM sqlite_temp_master")? != 0 {
        return Err("Current30 requires an empty temporary schema".into());
    }
    if number(
        conn,
        "SELECT ignore_check_constraints AS value FROM pragma_ignore_check_constraints",
    )? != 0
    {
        return Err("Current30 requires CHECK validation".into());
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
            return Err("Current30 cannot disable foreign keys inside a caller transaction".into());
        }
        conn.immediate_transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
            let state = super::sqlite_migration_state(conn)?;
            require_supported_origin(state)?;
            if state == MigrationState::Current32 {
                let fault = target32.ok_or("frozen historical probe cannot read target32")?;
                let report = provider32::sqlite::apply_in_transaction(conn, fault)?;
                return Ok((
                    phase3::MigrationReport { applied: false },
                    None,
                    None,
                    Some(report),
                ));
            }
            if state == MigrationState::Current31 {
                let fault = target24.ok_or("frozen Current30 probe cannot read target31")?;
                let report = v24::sqlite::apply_in_transaction(conn, fault)?;
                return Ok((
                    phase3::MigrationReport { applied: false },
                    None,
                    Some(report),
                    target32
                        .map(|fault| provider32::sqlite::apply_in_transaction(conn, fault))
                        .transpose()?,
                ));
            }
            let mut historical = None;
            if state != MigrationState::Current && state != MigrationState::Source29 {
                if state != MigrationState::Source28 {
                    phase1::sqlite::apply(
                        conn,
                        generator,
                        currency,
                        now,
                        phase1::prepare::FailurePoint::None,
                    )?;
                }
                historical = Some(phase2::sqlite::apply_in_transaction(
                    conn,
                    now,
                    phase2_fault,
                )?);
            }
            let report = phase3::sqlite::apply_in_transaction(conn, now, fault)?;
            let converted = target24
                .map(|fault| v24::sqlite::apply_in_transaction(conn, fault))
                .transpose()?;
            let expanded = target32
                .map(|fault| provider32::sqlite::apply_in_transaction(conn, fault))
                .transpose()?;
            Ok((report, historical, converted, expanded))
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
    let (report, historical, converted, expanded) = match (result, restored) {
        (Err(error), Ok(())) => return Err(error),
        (Err(error), Err(_)) => {
            return Err(format!("{error}; Current30 connection restore failed").into());
        }
        (Ok(_), Err(_)) => return Err("Current30 committed; connection restore failed".into()),
        (Ok(report), Ok(())) => report,
    };
    log_committed("SQLite", report, historical);
    log_v24("SQLite", converted);
    log_provider32("SQLite", expanded);
    Ok(())
}
pub(super) fn postgres(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    postgres_provider32_at(
        conn,
        generator,
        currency,
        chrono::Utc::now().timestamp_millis(),
        provider32::FailurePoint::None,
    )
}
pub(crate) fn postgres_provider32_at(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: provider32::FailurePoint,
) -> MigrationBootstrapResult {
    postgres_with_faults(
        conn,
        generator,
        currency,
        now,
        phase2::FailurePoint::None,
        phase3::FailurePoint::None,
        Some(v24::FailurePoint::None),
        Some(fault),
    )
}
pub(crate) fn postgres_v24_at(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: v24::FailurePoint,
) -> MigrationBootstrapResult {
    postgres_with_faults(
        conn,
        generator,
        currency,
        now,
        phase2::FailurePoint::None,
        phase3::FailurePoint::None,
        Some(fault),
        None,
    )
}
pub(crate) fn postgres_at(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: phase3::FailurePoint,
) -> MigrationBootstrapResult {
    postgres_with_faults(
        conn,
        generator,
        currency,
        now,
        phase2::FailurePoint::None,
        fault,
        None,
        None,
    )
}
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn postgres_with_phase2_fault(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    fault: phase2::FailurePoint,
) -> MigrationBootstrapResult {
    postgres_with_faults(
        conn,
        generator,
        currency,
        now,
        fault,
        phase3::FailurePoint::None,
        Some(v24::FailurePoint::None),
        None,
    )
}
fn postgres_with_faults(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now: i64,
    phase2_fault: phase2::FailurePoint,
    fault: phase3::FailurePoint,
    target24: Option<v24::FailurePoint>,
    target32: Option<provider32::FailurePoint>,
) -> MigrationBootstrapResult {
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err("Current30 requires a bootstrap-owned outer transaction".into());
    }
    valid_time(now)?;
    if diesel::sql_query(
        "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
    )
    .get_result::<Number>(conn)?
    .value
        != 0
    {
        return Err("Current30 requires an empty temporary schema".into());
    }
    if diesel::sql_query("SELECT current_setting('session_replication_role') AS value")
        .get_result::<TextRow>(conn)?
        .value
        != "origin"
    {
        return Err("Current30 requires normal constraint enforcement".into());
    }
    let (report, historical, converted, expanded) = conn
        .transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
            conn.batch_execute(
                "SET LOCAL lock_timeout='10s'; SELECT pg_advisory_xact_lock(731702201,30)",
            )?;
            let state = super::postgres_migration_state(conn)?;
            require_supported_origin(state)?;
            if state == MigrationState::Current32 {
                let fault = target32.ok_or("frozen historical probe cannot read target32")?;
                let report = provider32::postgres::apply_in_transaction(conn, fault)?;
                return Ok((
                    phase3::MigrationReport { applied: false },
                    None,
                    None,
                    Some(report),
                ));
            }
            if state == MigrationState::Current31 {
                let fault = target24.ok_or("frozen Current30 probe cannot read target31")?;
                let report = v24::postgres::apply_in_transaction(conn, fault)?;
                return Ok((
                    phase3::MigrationReport { applied: false },
                    None,
                    Some(report),
                    target32
                        .map(|fault| provider32::postgres::apply_in_transaction(conn, fault))
                        .transpose()?,
                ));
            }
            let mut historical = None;
            if state != MigrationState::Current && state != MigrationState::Source29 {
                if state != MigrationState::Source28 {
                    phase1::postgres::apply(
                        conn,
                        generator,
                        currency,
                        now,
                        phase1::prepare::FailurePoint::None,
                    )?;
                }
                historical = Some(phase2::postgres::apply_in_transaction(
                    conn,
                    now,
                    phase2_fault,
                )?);
                release_postgres_historical_helpers(conn)?;
            }
            let report = phase3::postgres::apply_in_transaction(conn, now, fault)?;
            let converted = target24
                .map(|fault| v24::postgres::apply_in_transaction(conn, fault))
                .transpose()?;
            let expanded = target32
                .map(|fault| provider32::postgres::apply_in_transaction(conn, fault))
                .transpose()?;
            Ok((report, historical, converted, expanded))
        })?;
    log_committed("PostgreSQL", report, historical);
    log_v24("PostgreSQL", converted);
    log_provider32("PostgreSQL", expanded);
    Ok(())
}
// Current30 keeps the historical prefix and both rebuilds in one transaction.
// These frozen migrations used to release their helpers at the29 COMMIT.
// The caller's temporary schema was required to be empty before this owner began;
// drop only the closed set of migration-owned tables, leaving unknown objects to
// fail the phase3 boundary check.
fn release_postgres_historical_helpers(conn: &mut PgConnection) -> MigrationBootstrapResult {
    for name in [
        "r102_keep_provider",
        "r102_keep_provider_version",
        "r102_keep_provider_credential",
        "r102_keep_model",
        "r102_keep_model_version",
        "r102_keep_logical_model",
        "r102_keep_logical_model_version",
        "r102_keep_pricing_adjustment",
        "r102_keep_request_patch_variant",
        "r102_keep_request_patch_variant_version",
        "r102_keep_api_key",
        "r102_keep_api_key_version",
        "r102_keep_api_key_credential",
        "r102_keep_api_key_version_acl_rule",
        "r102_keep_api_key_quota_rollup",
        "r102_keep_credit_account",
        "r102_keep_credit_balance_projection",
        "r102_keep_credit_adjustment_receipt",
        "r102_keep_credit_replenishment_plan",
        "r102_keep_credit_replenishment_plan_version",
        "r102_keep_credit_replenishment_cycle",
        "r102_keep_credit_transaction",
        "r102_keep_manager_credential",
        "r102_keep_manager_auth_instance",
        "r102_keep_manager_totp_recovery_code",
        "r102_keep_fx_rate_source_state",
        "r102_keep_fx_rate_observation",
        "r102_keep_fx_rate_fact",
        "r10407_missing_billing_profile",
        "user_foundation_map",
        "user_login_parameters",
    ] {
        let exists = diesel::sql_query(
            "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema() AND relkind='r' AND relname=$1",
        )
        .bind::<Text, _>(name)
        .get_result::<Number>(conn)?
        .value;
        if exists != 0 {
            conn.batch_execute(&format!("DROP TABLE pg_temp.\"{name}\""))?;
        }
    }
    Ok(())
}
fn log_committed(
    backend: &str,
    report: phase3::MigrationReport,
    historical: Option<phase2::MigrationReport>,
) {
    if report.applied {
        info!(
            "Current30 {} migration committed: version={}",
            backend,
            phase3::VERSION
        );
    }
    if let Some(summary) = historical.and_then(|report| report.preparation) {
        info!(
            "Current30 {} historical29 conversion committed: reset_wallets={}, reset_plans={}, affected_closed_users={}",
            backend, summary.reset_wallets, summary.reset_plans, summary.closed_wallets
        );
    }
}

fn log_v24(backend: &str, report: Option<v24::MigrationReport>) {
    if let Some(report) = report.filter(|r| r.applied) {
        info!(
            "Current31 {} migration committed: version={} converted_requests={}",
            backend,
            v24::VERSION,
            report.converted_requests
        );
    }
}

fn log_provider32(backend: &str, report: Option<provider32::MigrationReport>) {
    if report.is_some_and(|r| r.applied) {
        info!(
            "Current32 {} migration committed: version={}",
            backend,
            provider32::VERSION
        );
    }
}
