//! Source28→29, including native locks, all DDL and registration, in one transaction.
use super::{schema_contract::*, source::db, *};
use cyder_tools::log::{info, warn};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::{SimpleConnection, TransactionManager},
    sql_types::{BigInt, Text},
};
use std::collections::BTreeSet;
const SQL: &str = include_str!(
    "../../../migrations/postgres_r102/2026-10-20-120000_database_refactor_phase2/up.sql"
);
#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
fn execute(conn: &mut PgConnection, table: &'static str, sql: &str) -> Result {
    conn.batch_execute(sql).map_err(|_| db(table))
}
pub(crate) fn validate_target(conn: &mut PgConnection) -> Result {
    super::postgres_catalog::validate(conn)?;
    for (sql, field) in [
        (
            "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema() AND relname LIKE 'phase2_%'",
            "temporary staging remains",
        ),
        (
            "SELECT count(*) AS value FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND f.contype='f' AND NOT f.convalidated",
            "unvalidated foreign key",
        ),
        (
            "SELECT count(*) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND t.tgenabled NOT IN ('O','A')",
            "disabled protection",
        ),
    ] {
        if diesel::sql_query(sql)
            .get_result::<Count>(conn)
            .map_err(|_| db("target29"))?
            .value
            != 0
        {
            return Err(PreparationError::new(
                PreparationCode::Catalog,
                "target29",
                None,
                field,
            ));
        }
    }
    Ok(())
}
pub(crate) fn apply(
    conn: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()
        .map_err(|_| db("connection"))?
        .is_some()
    {
        return Err(PreparationError::new(
            PreparationCode::SourceBoundary,
            "connection",
            None,
            "requires an outer transaction",
        ));
    }
    if diesel::sql_query(
        "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
    )
    .get_result::<Count>(conn)
    .map_err(|_| db("connection"))?
    .value
        != 0
    {
        return Err(PreparationError::new(
            PreparationCode::SourceBoundary,
            "connection",
            None,
            "requires an empty temporary schema",
        ));
    }
    let report = conn.transaction(|conn| apply_in_transaction(conn, now, fault))?;
    if let Some(s) = &report.preparation {
        info!(
            "phase2 PostgreSQL migration committed: version={}, reset_wallets={}, reset_plans={}, affected_closed_users={}",
            VERSION, s.reset_wallets, s.reset_plans, s.closed_wallets
        );
    }
    Ok(report)
}
/// Registration locking and validation also protect a bootstrap-owned transaction.
pub(in crate::bootstrap) fn apply_in_transaction(
    conn: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    execute(conn, "migration lock", "SET LOCAL lock_timeout='10s'")?;
    let schema = diesel::sql_query("SELECT quote_ident(current_schema()) AS value")
        .get_result::<TextRow>(conn)
        .map_err(|_| db("migration lock"))?
        .value;
    // Serialize competing startup runners before reading the registration.
    execute(
        conn,
        "migration lock",
        &format!("LOCK TABLE ONLY {schema}.__diesel_schema_migrations IN ACCESS EXCLUSIVE MODE"),
    )?;
    let versions =
        super::super::postgres_registered_versions(conn).map_err(|_| db("registration"))?;
    if versions.len() == 29
        && versions.last().is_some_and(|v| v == VERSION)
        && catalog::is_source28(&versions[..28])
    {
        validate_target(conn)?;
        return Ok(MigrationReport {
            applied: false,
            preparation: None,
        });
    }
    if !catalog::is_source28(&versions) {
        return Err(PreparationError::new(
            PreparationCode::SourceBoundary,
            "source28",
            None,
            "exact contiguous step28 or step29 restart",
        ));
    }
    catalog::inspect(&mut SourceConnection::Postgres(conn))?;
    let source_tables = TARGET_COLUMNS
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| !ADDED_TABLES.contains(t))
        .chain(REMOVED_TABLES.iter().copied())
        .collect::<BTreeSet<_>>();
    let locks = source_tables
        .iter()
        .map(|t| format!("{schema}.\"{t}\""))
        .collect::<Vec<_>>()
        .join(",");
    execute(
        conn,
        "migration lock",
        &format!("LOCK TABLE {locks} IN ACCESS EXCLUSIVE MODE"),
    )?;
    let prepared = prepare(&mut SourceConnection::Postgres(conn), now)?;
    fault.check(FailurePoint::AfterPreparation)?;
    let mut cursor = 0;
    loop {
        let page = closed_users(&mut SourceConnection::Postgres(conn), cursor)?;
        if page.is_empty() {
            break;
        }
        for user_id in page {
            cursor = user_id;
            warn!(
                "phase2 migration source CLOSED wallet: user_id={}, status=migration_pending",
                user_id
            );
        }
    }
    clear_history(conn, &prepared)?;
    fault.check(FailurePoint::AfterHistoryClear)?;
    let (copy, protection) = SQL
        .split_once("-- PHASE2_RESTORE_CONSTRAINTS")
        .ok_or_else(|| db("migration asset"))?;
    execute(conn, "migration", copy)?;
    fault.check(FailurePoint::AfterConfigCopy)?;
    fault.check(FailurePoint::BeforeConstraintsRestore)?;
    execute(conn, "migration", protection)?;
    prepared.assert_target(&mut SourceConnection::Postgres(conn))?;
    prepared.discard_staging(&mut SourceConnection::Postgres(conn))?;
    validate_target(conn)?;
    fault.check(FailurePoint::BeforeRegistration)?;
    diesel::sql_query("INSERT INTO __diesel_schema_migrations(version) VALUES($1)")
        .bind::<Text, _>(VERSION)
        .execute(conn)
        .map_err(|_| db("registration"))?;
    Ok(MigrationReport {
        applied: true,
        preparation: Some(prepared.summary),
    })
}

fn clear_history(conn: &mut PgConnection, prepared: &PreparedMigration) -> Result {
    execute(conn, "source28", "SET CONSTRAINTS ALL IMMEDIATE")?;
    for p in &prepared.catalog.protections {
        if RESET_TABLES.contains(&p.table_name.as_str())
            || REMOVED_TABLES.contains(&p.table_name.as_str())
            || REBUILT_TABLES.contains(&p.table_name.as_str())
        {
            execute(
                conn,
                "source28",
                &format!("DROP TRIGGER \"{}\" ON \"{}\"", p.name, p.table_name),
            )?;
        }
    }
    for table in &prepared.catalog.cleanup {
        execute(conn, "source28", &format!("DELETE FROM {table}"))?;
    }
    Ok(())
}
