//! Transaction-owned Source28→29 migration and Current bootstrap body.
use super::{schema_contract::*, source::db, *};
use cyder_tools::log::{info, warn};
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::{SimpleConnection, TransactionManager},
    sql_types::{BigInt, Text},
};

const SQL: &str = include_str!(
    "../../../migrations/sqlite_r102/2026-10-20-120000_database_refactor_phase2/up.sql"
);
#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
fn pragma(conn: &mut SqliteConnection, name: &'static str) -> Result<i64> {
    diesel::sql_query(format!("SELECT {name} AS value FROM pragma_{name}"))
        .get_result::<Number>(conn)
        .map(|r| r.value)
        .map_err(|_| db("connection"))
}
fn execute(conn: &mut SqliteConnection, sql: &str) -> Result {
    conn.batch_execute(sql).map_err(|_| db("migration"))
}
fn no_staging(conn: &mut SqliteConnection) -> Result {
    let count = diesel::sql_query(
        "SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE name LIKE 'phase2_%'",
    )
    .get_result::<Number>(conn)
    .map_err(|_| db("connection"))?
    .value;
    if count != 0 {
        return Err(PreparationError::new(
            PreparationCode::Catalog,
            "target29",
            None,
            "temporary staging remains",
        ));
    }
    Ok(())
}

pub(crate) fn validate_target(conn: &mut SqliteConnection) -> Result {
    super::sqlite_catalog::validate(conn)?;
    super::super::validate_sqlite_foreign_keys(conn).map_err(|_| {
        PreparationError::new(PreparationCode::Ownership, "target29", None, "foreign key")
    })?;
    no_staging(conn)
}

pub(crate) fn apply(
    conn: &mut SqliteConnection,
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
    let versions =
        super::super::sqlite_registered_versions(conn).map_err(|_| db("registration"))?;
    if versions.len() == 29
        && versions.last().is_some_and(|v| v == VERSION)
        && catalog::is_source28(&versions[..28])
    {
        return conn.transaction(|conn| {
            validate_target(conn)?;
            Ok(MigrationReport {
                applied: false,
                preparation: None,
            })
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
    // temp_store changes delete every existing TEMP object. A bootstrap-owned
    // fresh connection must not silently remove any caller-owned object.
    let temp = diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_temp_master")
        .get_result::<Number>(conn)
        .map_err(|_| db("connection"))?
        .value;
    if temp != 0 {
        return Err(PreparationError::new(
            PreparationCode::SourceBoundary,
            "connection",
            None,
            "requires an empty temporary schema",
        ));
    }
    let foreign_keys = pragma(conn, "foreign_keys")?;
    let legacy_alter_table = pragma(conn, "legacy_alter_table")?;
    let temp_store = pragma(conn, "temp_store")?;
    let mut result = (|| {
        execute(
            conn,
            "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=FILE;",
        )?;
        if pragma(conn, "foreign_keys")? != 0 {
            return Err(PreparationError::new(
                PreparationCode::SourceBoundary,
                "connection",
                None,
                "requires an outer transaction",
            ));
        }
        conn.immediate_transaction(|conn| apply_in_transaction(conn, now, fault))
    })();
    // A failed SQLite COMMIT (for example SQLITE_BUSY) can leave the
    // transaction open. Restore connection PRAGMAs only after rollback.
    if result.is_err() {
        if let Err(rollback_error) = rollback_open_transaction(conn) {
            result = Err(rollback_error);
        }
    }
    let restore = execute(
        conn,
        &format!(
            "PRAGMA legacy_alter_table={legacy_alter_table}; PRAGMA foreign_keys={foreign_keys}; PRAGMA temp_store={temp_store};"
        ),
    );
    let report = match (result, restore) {
        (Err(mut e), Err(_)) => {
            e.field.push_str("; connection PRAGMA restore failed");
            return Err(e);
        }
        (Err(e), Ok(())) => return Err(e),
        (Ok(_), Err(_)) => {
            return Err(PreparationError::new(
                PreparationCode::Database,
                "connection",
                None,
                "committed; PRAGMA restore failed",
            ));
        }
        (Ok(report), Ok(())) => report,
    };
    if let Some(summary) = &report.preparation {
        info!(
            "phase2 SQLite migration committed: version={}, reset_wallets={}, reset_plans={}, affected_closed_users={}",
            VERSION, summary.reset_wallets, summary.reset_plans, summary.closed_wallets
        );
    }
    Ok(report)
}

/// Called only by the bootstrap owner, with PRAGMAs set before its outer transaction.
pub(in crate::bootstrap) fn apply_in_transaction(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    let prepared = prepare(&mut SourceConnection::Sqlite(conn), now)?;
    fault.check(FailurePoint::AfterPreparation)?;
    // Report the original source identities explicitly as pending. The
    // separate success record is emitted only after commit/restore.
    let mut cursor = 0;
    loop {
        let page = closed_users(&mut SourceConnection::Sqlite(conn), cursor)?;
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
    for protection in &prepared.catalog.protections {
        if RESET_TABLES.contains(&protection.table_name.as_str())
            || REMOVED_TABLES.contains(&protection.table_name.as_str())
            || REBUILT_TABLES.contains(&protection.table_name.as_str())
        {
            execute(conn, &format!("DROP TRIGGER \"{}\"", protection.name))?;
        }
    }
    for table in &prepared.catalog.cleanup {
        execute(conn, &format!("DELETE FROM {table}"))?;
    }
    fault.check(FailurePoint::AfterHistoryClear)?;
    let (copy, protection) = SQL
        .split_once("-- PHASE2_RESTORE_CONSTRAINTS")
        .ok_or_else(|| db("migration asset"))?;
    execute(conn, copy)?;
    fault.check(FailurePoint::AfterConfigCopy)?;
    fault.check(FailurePoint::BeforeConstraintsRestore)?;
    execute(conn, protection)?;
    prepared.assert_target(&mut SourceConnection::Sqlite(conn))?;
    prepared.discard_staging(&mut SourceConnection::Sqlite(conn))?;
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

pub(in crate::bootstrap) fn rollback_open_transaction(conn: &mut SqliteConnection) -> Result {
    let depth = diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()
        .map_err(|_| db("transaction state"))?;
    if depth.is_some() {
        diesel::connection::AnsiTransactionManager::rollback_transaction(conn)
            .map_err(|_| db("transaction rollback"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_deferred_commit_is_explicitly_rolled_back_before_connection_restore() {
        let mut c = SqliteConnection::establish(":memory:").unwrap();
        c.batch_execute("PRAGMA foreign_keys=ON; CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED)").unwrap();
        assert!(
            c.transaction::<(), diesel::result::Error, _>(
                |c| c.batch_execute("INSERT INTO child VALUES(73)")
            )
            .is_err()
        );
        rollback_open_transaction(&mut c).unwrap();
        assert_eq!(
            diesel::sql_query("SELECT count(*) AS value FROM child")
                .get_result::<Number>(&mut c)
                .unwrap()
                .value,
            0
        );
        assert!(
            diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(&mut c)
                .transaction_depth()
                .unwrap()
                .is_none()
        );
        assert_eq!(pragma(&mut c, "foreign_keys").unwrap(), 1);
    }
}
