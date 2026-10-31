use super::*;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::{SimpleConnection, TransactionManager},
    sql_types::Text,
};

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
pub(crate) fn target_catalog(conn: &mut PgConnection) -> Result<serde_json::Value> {
    super::postgres_catalog::snapshot(conn)
}
pub(crate) fn validate_target(conn: &mut PgConnection) -> Result {
    super::postgres_catalog::validate(conn)?;
    super::super::database_refactor_phase3::postgres::validate_table_properties(conn, 43)
        .map_err(|_| error(MigrationCode::Catalog, None, "PostgreSQL table properties"))?;
    let mut c = apply::Connection::Postgres(conn);
    if c.number("SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()")?!=0 || c.number("SELECT count(*) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND t.tgenabled NOT IN ('O','A')")?!=0 {
        return Err(error(MigrationCode::Catalog,None,"unexpected temp schema or disabled protection"));
    }
    super::super::database_refactor_phase3::postgres::validate_values(conn).map_err(|_| {
        error(
            MigrationCode::InvalidSource,
            None,
            "PostgreSQL constraints/foreign keys",
        )
    })
}
pub(crate) fn apply(
    conn: &mut PgConnection,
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
    if diesel::sql_query("SELECT current_setting('session_replication_role') AS value")
        .get_result::<TextRow>(conn)
        .map_err(|_| db("constraint enforcement"))?
        .value
        != "origin"
        || apply::Connection::Postgres(conn).number(
            "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
        )? != 0
    {
        return Err(error(
            MigrationCode::SourceBoundary,
            None,
            "requires empty temp schema and normal constraint enforcement",
        ));
    }
    conn.transaction(|conn| apply_in_transaction(conn, fault))
}
pub(in crate::bootstrap) fn apply_in_transaction(
    conn: &mut PgConnection,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    conn.batch_execute("SET LOCAL lock_timeout='10s'; SELECT pg_advisory_xact_lock(731702201,31); LOCK TABLE ONLY __diesel_schema_migrations IN ACCESS EXCLUSIVE MODE").map_err(|_|db("migration lock"))?;
    let tables=diesel::sql_query("SELECT string_agg(quote_ident(c.relname),',' ORDER BY c.relname) AS value FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND c.relkind='r' AND c.relname<>'__diesel_schema_migrations'").get_result::<TextRow>(conn).map_err(|_|db("table locks"))?.value;
    conn.batch_execute(&format!("LOCK TABLE {tables} IN ACCESS EXCLUSIVE MODE"))
        .map_err(|_| db("table locks"))?;
    let report = apply::apply(&mut apply::Connection::Postgres(conn), fault)?;
    conn.batch_execute("SET CONSTRAINTS ALL IMMEDIATE")
        .map_err(|_| db("final foreign keys"))?;
    Ok(report)
}
