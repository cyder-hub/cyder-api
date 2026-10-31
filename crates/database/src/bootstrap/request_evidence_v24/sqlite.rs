use super::*;
use diesel::{
    QueryableByName, RunQueryDsl, SqliteConnection,
    connection::{SimpleConnection, TransactionManager},
    sql_types::Text,
};

#[derive(QueryableByName, serde::Deserialize, PartialEq, Eq)]
struct Object {
    #[serde(rename = "type")]
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=Text)]
    name: String,
    #[serde(rename = "table")]
    #[diesel(sql_type=Text)]
    owner: String,
    #[diesel(sql_type=Text)]
    sql: String,
}
pub(crate) fn validate_target(conn: &mut SqliteConnection) -> Result {
    let expected: Vec<Object> = serde_json::from_str(include_str!("sqlite-target-catalog.json"))
        .map_err(|_| db("SQLite catalog asset"))?;
    let actual=diesel::sql_query("SELECT type AS kind,name,tbl_name AS owner,sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND tbl_name<>'__diesel_schema_migrations' ORDER BY type,name").load::<Object>(conn).map_err(|_|db("SQLite catalog"))?;
    if actual.len() != expected.len()
        || actual.iter().zip(&expected).any(|(a, b)| {
            a.kind != b.kind
                || a.name != b.name
                || a.owner != b.owner
                || super::sqlite_tokens::tokens(&a.sql) != super::sqlite_tokens::tokens(&b.sql)
        })
    {
        return Err(error(
            MigrationCode::Catalog,
            None,
            "SQLite exact target31 definitions",
        ));
    }
    super::super::database_refactor_phase3::sqlite::validate_values(conn).map_err(|_| {
        error(
            MigrationCode::InvalidSource,
            None,
            "SQLite constraints/foreign keys",
        )
    })?;
    if apply::Connection::Sqlite(conn).number("SELECT count(*) AS value FROM sqlite_temp_master")?
        != 0
    {
        return Err(error(
            MigrationCode::Catalog,
            None,
            "unexpected temporary schema",
        ));
    }
    Ok(())
}
pub(crate) fn apply(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()
        .map_err(|_| db("transaction state"))?
        .is_some()
    {
        return Err(error(
            MigrationCode::SourceBoundary,
            None,
            "requires bootstrap-owned outer transaction",
        ));
    }
    if !(0..=9_007_199_254_740_991).contains(&now) {
        return Err(error(MigrationCode::SourceBoundary, None, "timestamp"));
    }
    let mut c = apply::Connection::Sqlite(conn);
    if c.number("SELECT count(*) AS value FROM sqlite_temp_master")? != 0
        || c.number(
            "SELECT ignore_check_constraints AS value FROM pragma_ignore_check_constraints",
        )? != 0
    {
        return Err(error(
            MigrationCode::SourceBoundary,
            None,
            "requires empty temp schema and CHECK enforcement",
        ));
    }
    let fk = c.number("SELECT foreign_keys AS value FROM pragma_foreign_keys")?;
    let alter = c.number("SELECT legacy_alter_table AS value FROM pragma_legacy_alter_table")?;
    let temp = c.number("SELECT temp_store AS value FROM pragma_temp_store")?;
    c.execute("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=FILE")?;
    drop(c);
    let result = conn.immediate_transaction(|conn| apply_in_transaction(conn, fault));
    if result.is_err() {
        super::super::database_refactor_phase2::sqlite::rollback_open_transaction(conn)
            .map_err(|_| db("rollback"))?;
    }
    let restored = conn.batch_execute(&format!(
        "PRAGMA foreign_keys={fk}; PRAGMA legacy_alter_table={alter}; PRAGMA temp_store={temp}"
    ));
    match (result, restored) {
        (Err(e), _) => Err(e),
        (Ok(_), Err(_)) => Err(db("committed; connection restore")),
        (Ok(r), Ok(())) => Ok(r),
    }
}
pub(in crate::bootstrap) fn apply_in_transaction(
    conn: &mut SqliteConnection,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    apply::apply(&mut apply::Connection::Sqlite(conn), fault)
}
