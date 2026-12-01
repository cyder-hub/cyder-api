use super::{BootstrapError, Result, connection::Connection};

/// Only unregistered databases need inspection of the installation namespace.
pub(super) fn applied_versions(conn: &mut Connection<'_>, limit: usize) -> Result<Vec<String>> {
    connection_settings(conn)?;
    let marker_exists = if conn.is_postgres() {
        conn.number("SELECT count(*) AS value FROM pg_class WHERE relnamespace='public'::regnamespace AND relname='__diesel_schema_migrations' AND relkind='r'")?
    } else {
        conn.number("SELECT count(*) AS value FROM main.sqlite_schema WHERE name='__diesel_schema_migrations' AND type='table'")?
    };
    if marker_exists == 0 {
        require_empty(conn)?;
        return Ok(Vec::new());
    }
    let versions = conn.texts(&format!(
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version LIMIT {limit}"
    ))?;
    if versions.is_empty() {
        return Err(BootstrapError::NoHistory);
    }
    Ok(versions)
}

fn connection_settings(conn: &mut Connection<'_>) -> Result<()> {
    if conn.is_postgres() {
        if conn.text("SELECT current_schema() AS value")? != "public"
            || conn.text("SELECT current_setting('session_replication_role') AS value")? != "origin"
            || conn.number(
                "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
            )? != 0
        {
            return Err(BootstrapError::ConnectionSettings);
        }
    } else if conn.number("SELECT count(*) AS value FROM sqlite_temp_schema")? != 0
        || conn.number(
            "SELECT ignore_check_constraints AS value FROM pragma_ignore_check_constraints",
        )? != 0
    {
        return Err(BootstrapError::ConnectionSettings);
    }
    Ok(())
}

fn require_empty(conn: &mut Connection<'_>) -> Result<()> {
    // PostgreSQL records schema membership as a dependency on the namespace.
    let sql = if conn.is_postgres() {
        "SELECT count(*) AS value FROM pg_depend WHERE refclassid='pg_namespace'::regclass AND refobjid='public'::regnamespace"
    } else {
        "SELECT count(*) AS value FROM main.sqlite_schema WHERE name NOT GLOB 'sqlite_*'"
    };
    if conn.number(sql)? != 0 {
        return Err(BootstrapError::Nonempty);
    }
    Ok(())
}
