//! SQLite 28 owns one outer transaction and restores connection PRAGMAs on every exit.
use super::{
    super::MigrationBootstrapResult,
    prepare::{self, FailurePoint, PreparedMigration},
    source::SourceConnection,
};
use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

pub(crate) const VERSION: &str = "20261014120000";
#[derive(QueryableByName)]
struct PragmaRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
fn pragma(conn: &mut SqliteConnection, name: &str) -> MigrationBootstrapResult<i64> {
    Ok(
        diesel::sql_query(format!("SELECT {name} AS value FROM pragma_{name}"))
            .get_result::<PragmaRow>(conn)?
            .value,
    )
}

pub(crate) fn apply(
    conn: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    now_ms: i64,
    fault: FailurePoint,
) -> MigrationBootstrapResult<bool> {
    let versions = super::super::sqlite_registered_versions(conn)?;
    super::super::classify_versions("sqlite", versions.clone())?;
    if versions.last().is_some_and(|v| v == VERSION) {
        let prefix = versions[..versions.len() - 1].to_vec();
        if super::super::classify_versions("sqlite", prefix)?
            != super::super::MigrationState::FactsOnly27
        {
            return Err("phase1 restart requires the exact source27 plus step28 prefix".into());
        }
        validate_catalog(conn)?;
        super::super::validate_sqlite_foreign_keys(conn)?;
        return Ok(false);
    }
    let foreign_keys = pragma(conn, "foreign_keys")?;
    let legacy_alter_table = pragma(conn, "legacy_alter_table")?;
    let temp_store = pragma(conn, "temp_store")?;
    conn.batch_execute(
        "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=FILE;",
    )?;
    let result = conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
        super::super::run_sqlite_migrations_to_target(
            conn,
            generator,
            currency,
            super::super::MigrationTarget::FactsOnly27,
        )?;
        conn.batch_execute("PRAGMA legacy_alter_table=ON;")?;
        let mut ids = || generator.generate_id();
        let prepared =
            prepare::prepare(&mut SourceConnection::Sqlite(conn), now_ms, &mut ids, fault)?;
        clear_history(conn, &prepared)?;
        fault.check(FailurePoint::AfterHistoryClear)?;
        let (copy, protection) = SQLITE_SQL
            .split_once("-- PHASE1_RESTORE_CONSTRAINTS")
            .ok_or("phase1 SQLite SQL boundary is missing")?;
        conn.batch_execute(copy)?;
        fault.check(FailurePoint::AfterConfigCopy)?;
        fault.check(FailurePoint::BeforeConstraintsRestore)?;
        conn.batch_execute(protection)?;
        prepared.assert_target(&mut SourceConnection::Sqlite(conn))?;
        prepared.discard_staging(&mut SourceConnection::Sqlite(conn))?;
        validate_catalog(conn)?;
        super::super::validate_sqlite_foreign_keys(conn)?;
        fault.check(FailurePoint::BeforeRegistration)?;
        diesel::sql_query("INSERT INTO __diesel_schema_migrations(version) VALUES($1)")
            .bind::<Text, _>(VERSION)
            .execute(conn)?;
        Ok(true)
    });
    let restore=conn.batch_execute(&format!("PRAGMA legacy_alter_table={legacy_alter_table}; PRAGMA foreign_keys={foreign_keys}; PRAGMA temp_store={temp_store};"));
    result?;
    restore?;
    Ok(true)
}

fn clear_history(
    conn: &mut SqliteConnection,
    prepared: &PreparedMigration,
) -> MigrationBootstrapResult {
    // Protection DDL was captured before any mutation. Transaction rollback
    // restores every original trigger; success installs the reviewed target.
    for protection in &prepared.catalog.protections {
        if super::schema_contract::REBUILT_TABLES.contains(&protection.table_name.as_str())
            || prepare::RESET_TABLES.contains(&protection.table_name.as_str())
            || super::schema_contract::REMOVED_TABLES.contains(&protection.table_name.as_str())
        {
            conn.batch_execute(&format!("DROP TRIGGER \"{}\";", protection.name))?;
        }
    }
    for table in &prepared.catalog.cleanup {
        conn.batch_execute(&format!("DELETE FROM {table};"))?;
    }
    Ok(())
}

const SQLITE_SQL: &str = include_str!(
    "../../../migrations/sqlite_r102/2026-10-14-120000_database_refactor_phase1/up.sql"
);

pub(crate) fn validate_catalog(conn: &mut SqliteConnection) -> MigrationBootstrapResult {
    #[derive(QueryableByName)]
    struct Column {
        #[diesel(sql_type=Text)]
        table_name: String,
        #[diesel(sql_type=Text)]
        column_name: String,
    }
    let mut actual = std::collections::BTreeMap::<String, Vec<String>>::new();
    for row in diesel::sql_query("SELECT m.name AS table_name,p.name AS column_name FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' AND m.name<>'__diesel_schema_migrations' ORDER BY m.name,p.cid").load::<Column>(conn)? {actual.entry(row.table_name).or_default().push(row.column_name);}
    let expected = super::schema_contract::TARGET_COLUMNS
        .iter()
        .map(|(t, c)| {
            (
                t.to_string(),
                c.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    if actual != expected {
        return Err("phase1 target requires the exact 73-table/667-column inventory".into());
    }
    super::sqlite_catalog::validate_target(conn)?;
    let temp = diesel::sql_query(
        "SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE name LIKE 'phase1_%'",
    )
    .get_result::<PragmaRow>(conn)?
    .value;
    if temp != 0 {
        return Err("phase1 temporary staging objects remain".into());
    }
    Ok(())
}
