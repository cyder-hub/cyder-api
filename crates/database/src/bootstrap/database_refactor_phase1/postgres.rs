//! Source27 -> target28, including registration, in one PostgreSQL transaction.
use super::{
    super::MigrationBootstrapResult,
    prepare::{self, FailurePoint},
    source::SourceConnection,
};
use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

pub(crate) const VERSION: &str = super::sqlite::VERSION;
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn catalog_for_test(
    conn: &mut PgConnection,
) -> MigrationBootstrapResult<serde_json::Value> {
    super::postgres_catalog::snapshot(conn)
}
const SQL: &str = include_str!(
    "../../../migrations/postgres_r102/2026-10-14-120000_database_refactor_phase1/up.sql"
);

pub(crate) fn apply(
    conn: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now_ms: i64,
    fault: FailurePoint,
) -> MigrationBootstrapResult<bool> {
    let versions = super::super::postgres_registered_versions(conn)?;
    super::super::classify_versions("postgres", versions.clone())?;
    if versions.last().is_some_and(|v| v == VERSION) {
        if super::super::classify_versions("postgres", versions[..versions.len() - 1].to_vec())?
            != super::super::MigrationState::FactsOnly27
        {
            return Err("phase1 restart requires the exact source27 plus step28 prefix".into());
        }
        validate_catalog(conn)?;
        return Ok(false);
    }
    conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
        super::super::run_postgres_migrations_to_target(
            conn,
            generator,
            currency,
            super::super::MigrationTarget::FactsOnly27,
        )?;
        let mut ids = || generator.generate_id();
        let prepared = prepare::prepare(
            &mut SourceConnection::Postgres(conn),
            now_ms,
            &mut ids,
            fault,
        )?;
        conn.batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")?;
        for p in &prepared.catalog.protections {
            if super::schema_contract::REBUILT_TABLES.contains(&p.table_name.as_str())
                || prepare::RESET_TABLES.contains(&p.table_name.as_str())
                || super::schema_contract::REMOVED_TABLES.contains(&p.table_name.as_str())
            {
                conn.batch_execute(&format!(
                    "DROP TRIGGER \"{}\" ON \"{}\";",
                    p.name, p.table_name
                ))?;
            }
        }
        for table in &prepared.catalog.cleanup {
            conn.batch_execute(&format!("DELETE FROM {table};"))?;
        }
        fault.check(FailurePoint::AfterHistoryClear)?;
        let (copy, protection) = SQL
            .split_once("-- PHASE1_RESTORE_CONSTRAINTS")
            .ok_or("phase1 PostgreSQL SQL boundary is missing")?;
        conn.batch_execute(copy)?;
        fault.check(FailurePoint::AfterConfigCopy)?;
        fault.check(FailurePoint::BeforeConstraintsRestore)?;
        conn.batch_execute(protection)?;
        prepared.assert_target(&mut SourceConnection::Postgres(conn))?;
        prepared.discard_staging(&mut SourceConnection::Postgres(conn))?;
        validate_catalog(conn)?;
        fault.check(FailurePoint::BeforeRegistration)?;
        diesel::sql_query("INSERT INTO __diesel_schema_migrations(version) VALUES($1)")
            .bind::<Text, _>(VERSION)
            .execute(conn)?;
        Ok(true)
    })
}

pub(crate) fn validate_catalog(conn: &mut PgConnection) -> MigrationBootstrapResult {
    #[derive(QueryableByName)]
    struct Column {
        #[diesel(sql_type=Text)]
        table_name: String,
        #[diesel(sql_type=Text)]
        column_name: String,
    }
    let mut actual = std::collections::BTreeMap::<String, Vec<String>>::new();
    for c in diesel::sql_query("SELECT table_name,column_name FROM information_schema.columns WHERE table_schema=current_schema() AND table_name<>'__diesel_schema_migrations' ORDER BY table_name,ordinal_position").load::<Column>(conn)? {actual.entry(c.table_name).or_default().push(c.column_name);}
    let mut expected = super::schema_contract::TARGET_COLUMNS
        .iter()
        .map(|(t, c)| {
            (
                t.to_string(),
                c.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let (_, columns) = super::schema_contract::SOURCE_POSTGRES_COLUMN_OVERRIDES
        .iter()
        .find(|(t, _)| *t == "credit_account")
        .expect("reviewed PostgreSQL credit account order");
    expected.insert(
        "credit_account".into(),
        columns.iter().map(|c| c.to_string()).collect(),
    );
    if actual != expected {
        return Err("phase1 PostgreSQL requires exact 73-table/667-column inventory".into());
    }
    super::postgres_catalog::validate_target(conn)?;
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    for (sql, error) in [
        (
            "SELECT COUNT(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema() AND relname LIKE 'phase1_%'",
            "phase1 temporary staging objects remain",
        ),
        (
            "SELECT COUNT(*) AS value FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND f.contype='f' AND NOT f.convalidated",
            "phase1 unvalidated foreign key remains",
        ),
        (
            "SELECT COUNT(*) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND t.tgenabled NOT IN ('O','A')",
            "phase1 disabled protection remains",
        ),
    ] {
        if diesel::sql_query(sql).get_result::<Count>(conn)?.value != 0 {
            return Err(error.into());
        }
    }
    Ok(())
}
