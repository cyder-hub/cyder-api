use super::*;
use diesel::{
    QueryableByName, RunQueryDsl, SqliteConnection,
    connection::{SimpleConnection, TransactionManager},
    sql_types::{BigInt, Text},
};

const SQL: &str = include_str!(
    "../../../migrations/sqlite_r102/2026-10-22-120000_database_refactor_phase3/up.sql"
);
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
#[derive(QueryableByName)]
struct Object {
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=Text)]
    name: String,
    #[diesel(sql_type=Text)]
    owner: String,
    #[diesel(sql_type=Text)]
    sql: String,
}
fn execute(conn: &mut SqliteConnection, sql: &str) -> Result {
    conn.batch_execute(sql).map_err(|_| db("migration"))
}
fn number(conn: &mut SqliteConnection, sql: &str) -> Result<i64> {
    diesel::sql_query(sql)
        .get_result::<Number>(conn)
        .map(|r| r.value)
        .map_err(|_| db("validation"))
}
fn pragma(conn: &mut SqliteConnection, name: &str) -> Result<i64> {
    number(conn, &format!("SELECT {name} AS value FROM pragma_{name}"))
}
fn versions(conn: &mut SqliteConnection) -> Result<Vec<String>> {
    super::super::sqlite_registered_versions(conn).map_err(|_| db("registration"))
}
fn no_temporary_objects(conn: &mut SqliteConnection) -> Result {
    if number(conn, "SELECT count(*) AS value FROM sqlite_temp_master")? != 0 {
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "connection",
            "requires empty temporary schema",
        ));
    }
    Ok(())
}
pub(in crate::bootstrap) fn validate_values(conn: &mut SqliteConnection) -> Result {
    let rows = diesel::sql_query("SELECT integrity_check AS value FROM pragma_integrity_check")
        .load::<TextRow>(conn)
        .map_err(|_| db("integrity check"))?;
    if rows.len() != 1
        || rows[0].value != "ok"
        || number(
            conn,
            "SELECT count(*) AS value FROM pragma_foreign_key_check",
        )? != 0
    {
        return Err(MigrationError::new(
            MigrationCode::InvalidSource,
            "database",
            "constraint or foreign key",
        ));
    }
    Ok(())
}

pub(crate) fn validate_target(conn: &mut SqliteConnection) -> Result {
    let expected: Vec<CatalogObject> =
        serde_json::from_str(include_str!("sqlite-target-catalog.json"))
            .map_err(|_| db("catalog asset"))?;
    let actual = diesel::sql_query("SELECT type AS kind,name,tbl_name AS owner,sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND tbl_name<>'__diesel_schema_migrations' ORDER BY type,name")
        .load::<Object>(conn).map_err(|_| db("catalog"))?;
    let actual = actual
        .into_iter()
        .map(|o| CatalogObject {
            kind: o.kind,
            name: o.name,
            owner: o.owner,
            sql: o.sql,
        })
        .collect::<Vec<_>>();
    // ALTER quote rendering differs by SQLite version; every SQL token/literal still matches.
    if actual.len() != expected.len()
        || actual.iter().zip(&expected).any(|(a, e)| {
            a.kind != e.kind
                || a.name != e.name
                || a.owner != e.owner
                || super::sqlite_tokens::tokens(&a.sql) != super::sqlite_tokens::tokens(&e.sql)
        })
    {
        return Err(MigrationError::new(
            MigrationCode::Catalog,
            "target30",
            "exact catalog definitions",
        ));
    }
    validate_values(conn)?;
    no_temporary_objects(conn)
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
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "connection",
            "requires bootstrap-owned outer transaction",
        ));
    }
    if !(0..=9_007_199_254_740_991).contains(&now) {
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "migration",
            "timestamp",
        ));
    }
    no_temporary_objects(conn)?;
    if pragma(conn, "ignore_check_constraints")? != 0 {
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "connection",
            "CHECK validation must be enabled",
        ));
    }
    let fk = pragma(conn, "foreign_keys")?;
    let alter = pragma(conn, "legacy_alter_table")?;
    let temp = pragma(conn, "temp_store")?;
    let mut result = (|| {
        execute(
            conn,
            "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=FILE",
        )?;
        if pragma(conn, "foreign_keys")? != 0 {
            return Err(db("connection pragmas"));
        }
        conn.immediate_transaction(|conn| apply_in_transaction(conn, now, fault))
    })();
    if result.is_err() {
        if super::super::database_refactor_phase2::sqlite::rollback_open_transaction(conn).is_err()
        {
            result = Err(db("transaction rollback"));
        }
    }
    let restored = execute(
        conn,
        &format!(
            "PRAGMA legacy_alter_table={alter}; PRAGMA foreign_keys={fk}; PRAGMA temp_store={temp}"
        ),
    );
    match (result, restored) {
        (Err(error), Ok(())) => Err(error),
        (Err(_), Err(_)) => Err(db("failed migration and connection restore")),
        (Ok(_), Err(_)) => Err(db("committed; connection restore")),
        (Ok(report), Ok(())) => Ok(report),
    }
}

/// The bootstrap owner sets FK/ALTER/TEMP modes before acquiring its write transaction.
pub(in crate::bootstrap) fn apply_in_transaction(
    conn: &mut SqliteConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    let registered = versions(conn)?;
    if is_target30(&registered) {
        validate_target(conn)?;
        return Ok(MigrationReport { applied: false });
    }
    if !is_source29(&registered) {
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "source29",
            "exact contiguous 29 steps or 30 restart",
        ));
    }
    super::super::database_refactor_phase2::sqlite::validate_target(conn).map_err(|_| {
        MigrationError::new(
            MigrationCode::Catalog,
            "source29",
            "frozen catalog and foreign keys",
        )
    })?;
    validate_values(conn)?;
    snapshot(conn, now)?;
    fault.check(FailurePoint::AfterSnapshot)?;
    let (create, after_create) = SQL
        .split_once("-- PHASE3_COPY_RETAINED")
        .ok_or_else(|| db("SQL sections"))?;
    let (copy, after_copy) = after_create
        .split_once("-- PHASE3_REPLACE_TABLES")
        .ok_or_else(|| db("SQL sections"))?;
    let (replace, constraints) = after_copy
        .split_once("-- PHASE3_RESTORE_CONSTRAINTS")
        .ok_or_else(|| db("SQL sections"))?;
    execute(conn, create)?;
    execute(conn, copy)?;
    fault.check(FailurePoint::AfterCopy)?;
    if fault == FailurePoint::CorruptRetainedJson {
        execute(
            conn,
            "UPDATE phase3_new_request_record_data SET billing_json='{}'",
        )?;
    }
    execute(conn, replace)?;
    fault.check(FailurePoint::AfterRetirement)?;
    verify_preservation(conn)?;
    fault.check(FailurePoint::BeforeConstraintsRestore)?;
    execute(conn, constraints)?;
    discard_snapshots(conn)?;
    validate_target(conn)?;
    fault.check(FailurePoint::BeforeRegistration)?;
    diesel::sql_query("INSERT INTO __diesel_schema_migrations(version) VALUES($1)")
        .bind::<Text, _>(VERSION)
        .execute(conn)
        .map_err(|_| db("registration"))?;
    Ok(MigrationReport { applied: true })
}

fn snapshot(conn: &mut SqliteConnection, now: i64) -> Result {
    for (table, columns) in manifest()? {
        if table == "operation_audit" {
            continue;
        }
        let projection = retained_projection(&table, &columns);
        execute(
            conn,
            &format!("CREATE TEMP TABLE phase3_keep_{table} AS {projection}"),
        )?;
    }
    diesel::sql_query("INSERT INTO phase3_keep_system_setting(setting_key,value_json,schema_version,revision,updated_at) VALUES('diagnostic.consumer_key_id','null',1,0,$1)")
        .bind::<BigInt,_>(now).execute(conn).map_err(|_| db("system_setting"))?;
    Ok(())
}
fn verify_preservation(conn: &mut SqliteConnection) -> Result {
    for (table, columns) in manifest()? {
        let count = number(conn, &format!("SELECT count(*) AS value FROM \"{table}\""))?;
        if table == "operation_audit" {
            if count != 0 {
                return Err(MigrationError::new(
                    MigrationCode::Preservation,
                    &table,
                    "cleared log is not empty",
                ));
            }
            continue;
        }
        let expected = format!("phase3_keep_{table}");
        let fields = fields(&columns);
        let expected_count = number(conn, &format!("SELECT count(*) AS value FROM {expected}"))?;
        let missing = number(
            conn,
            &format!(
                "SELECT count(*) AS value FROM (SELECT {fields} FROM {expected} EXCEPT SELECT {fields} FROM \"{table}\")"
            ),
        )?;
        let extra = number(
            conn,
            &format!(
                "SELECT count(*) AS value FROM (SELECT {fields} FROM \"{table}\" EXCEPT SELECT {fields} FROM {expected})"
            ),
        )?;
        if count != expected_count || missing != 0 || extra != 0 {
            return Err(MigrationError::new(
                MigrationCode::Preservation,
                &table,
                "exact retained values and JSON bytes",
            ));
        }
    }
    Ok(())
}
fn discard_snapshots(conn: &mut SqliteConnection) -> Result {
    for table in manifest()?
        .keys()
        .filter(|t| t.as_str() != "operation_audit")
    {
        execute(conn, &format!("DROP TABLE phase3_keep_{table}"))?;
    }
    Ok(())
}
