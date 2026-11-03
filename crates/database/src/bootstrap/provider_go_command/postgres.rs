use super::*;
use diesel::{PgConnection, connection::SimpleConnection};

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
pub(crate) fn apply_in_transaction(
    conn: &mut PgConnection,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    conn.batch_execute("SELECT pg_advisory_xact_lock(731702201,32); LOCK TABLE __diesel_schema_migrations IN ACCESS EXCLUSIVE MODE")?;
    for table in manifest()?.keys() {
        conn.batch_execute(&format!("LOCK TABLE \"{table}\" IN ACCESS EXCLUSIVE MODE"))?;
    }
    let report = super::apply::apply(&mut super::apply::Connection::Postgres(conn), fault)?;
    conn.batch_execute("SET CONSTRAINTS ALL IMMEDIATE")?;
    Ok(report)
}
