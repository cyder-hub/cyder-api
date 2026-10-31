use super::*;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::{SimpleConnection, TransactionManager},
    sql_types::{BigInt, Text},
};
use serde_json::Value;

const SQL: &str = include_str!(
    "../../../migrations/postgres_r102/2026-10-22-120000_database_refactor_phase3/up.sql"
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
fn execute(conn: &mut PgConnection, sql: &str) -> Result {
    if sql.trim().is_empty() {
        return Ok(());
    }
    conn.batch_execute(sql).map_err(|_| db("migration"))
}
fn number(conn: &mut PgConnection, sql: &str) -> Result<i64> {
    diesel::sql_query(sql)
        .get_result::<Number>(conn)
        .map(|r| r.value)
        .map_err(|_| db("validation"))
}
fn text(conn: &mut PgConnection, sql: &str) -> Result<String> {
    diesel::sql_query(sql)
        .get_result::<TextRow>(conn)
        .map(|r| r.value)
        .map_err(|_| db("validation"))
}
fn no_temporary_objects(conn: &mut PgConnection) -> Result {
    if number(
        conn,
        "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
    )? != 0
    {
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "connection",
            "requires empty temporary schema",
        ));
    }
    Ok(())
}
pub(in crate::bootstrap) fn validate_table_properties(
    conn: &mut PgConnection,
    expected: usize,
) -> Result {
    if number(
        conn,
        "SELECT count(*) AS value FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND c.relkind IN ('r','p','v','m','f','S')",
    )? != expected as i64 + 1
        || number(
            conn,
            "SELECT count(*) AS value FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND (c.relrowsecurity OR c.relforcerowsecurity OR c.relispartition OR (c.relkind IN ('r','p') AND c.relpersistence<>'p'))",
        )? != 0
        || number(
            conn,
            "SELECT count(*) AS value FROM pg_inherits i JOIN pg_class c ON c.oid=i.inhrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema()",
        )? != 0
    {
        return Err(MigrationError::new(
            MigrationCode::Catalog,
            "database",
            "unexpected table, RLS, partition or inheritance",
        ));
    }
    Ok(())
}

/// Re-evaluate actual values too: VALIDATED metadata alone cannot detect a past FK bypass.
pub(in crate::bootstrap) fn validate_values(conn: &mut PgConnection) -> Result {
    let checks = text(
        conn,
        "SELECT COALESCE(json_agg(json_build_object('table',c.relname,'definition',pg_get_constraintdef(f.oid))),'[]')::text AS value FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND f.contype='c'",
    )?;
    let checks: Vec<Value> =
        serde_json::from_str(&checks).map_err(|_| db("constraint metadata"))?;
    for check in checks {
        let table = check["table"]
            .as_str()
            .ok_or_else(|| db("constraint metadata"))?;
        let predicate = check["definition"]
            .as_str()
            .and_then(|s| s.strip_prefix("CHECK "))
            .ok_or_else(|| db("constraint metadata"))?;
        if number(
            conn,
            &format!("SELECT count(*) AS value FROM \"{table}\" WHERE ({predicate}) IS FALSE"),
        )? != 0
        {
            return Err(MigrationError::new(
                MigrationCode::InvalidSource,
                table,
                "CHECK values",
            ));
        }
    }
    let foreign_keys = text(
        conn,
        "SELECT COALESCE(json_agg(row_to_json(x)),'[]')::text AS value FROM (SELECT c.relname AS child,p.relname AS parent,array_agg(ca.attname ORDER BY k.ordinality) AS child_columns,array_agg(pa.attname ORDER BY k.ordinality) AS parent_columns FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_class p ON p.oid=f.confrelid JOIN pg_namespace n ON n.oid=c.relnamespace CROSS JOIN LATERAL unnest(f.conkey,f.confkey) WITH ORDINALITY k(child_number,parent_number,ordinality) JOIN pg_attribute ca ON ca.attrelid=c.oid AND ca.attnum=k.child_number JOIN pg_attribute pa ON pa.attrelid=p.oid AND pa.attnum=k.parent_number WHERE n.nspname=current_schema() AND f.contype='f' GROUP BY f.oid,c.relname,p.relname) x",
    )?;
    #[derive(Deserialize)]
    struct Fk {
        child: String,
        parent: String,
        child_columns: Vec<String>,
        parent_columns: Vec<String>,
    }
    let foreign_keys: Vec<Fk> =
        serde_json::from_str(&foreign_keys).map_err(|_| db("foreign key metadata"))?;
    for fk in foreign_keys {
        let populated = fk
            .child_columns
            .iter()
            .map(|c| format!("c.\"{c}\" IS NOT NULL"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let relation = fk
            .child_columns
            .iter()
            .zip(&fk.parent_columns)
            .map(|(c, p)| format!("c.\"{c}\"=p.\"{p}\""))
            .collect::<Vec<_>>()
            .join(" AND ");
        if number(
            conn,
            &format!(
                "SELECT count(*) AS value FROM \"{}\" c WHERE {populated} AND NOT EXISTS (SELECT 1 FROM \"{}\" p WHERE {relation})",
                fk.child, fk.parent
            ),
        )? != 0
        {
            return Err(MigrationError::new(
                MigrationCode::InvalidSource,
                &fk.child,
                "foreign key values",
            ));
        }
    }
    Ok(())
}

pub(crate) fn target_catalog(conn: &mut PgConnection) -> Result<Value> {
    super::postgres_catalog::snapshot(conn)
}
pub(crate) fn validate_target(conn: &mut PgConnection) -> Result {
    super::postgres_catalog::validate(conn)?;
    validate_table_properties(conn, 43)?;
    if number(
        conn,
        "SELECT count(*) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND t.tgenabled NOT IN ('O','A')",
    )? != 0
    {
        return Err(MigrationError::new(
            MigrationCode::Catalog,
            "target30",
            "disabled protection",
        ));
    }
    validate_values(conn)?;
    no_temporary_objects(conn)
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
    if text(
        conn,
        "SELECT current_setting('session_replication_role') AS value",
    )? != "origin"
    {
        return Err(MigrationError::new(
            MigrationCode::SourceBoundary,
            "connection",
            "requires normal constraint enforcement",
        ));
    }
    conn.transaction(|conn| apply_in_transaction(conn, now, fault))
}

pub(in crate::bootstrap) fn apply_in_transaction(
    conn: &mut PgConnection,
    now: i64,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    execute(conn, "SET LOCAL lock_timeout='10s'")?;
    execute(
        conn,
        "LOCK TABLE ONLY __diesel_schema_migrations IN ACCESS EXCLUSIVE MODE",
    )?;
    let registered =
        super::super::postgres_registered_versions(conn).map_err(|_| db("registration"))?;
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
    super::super::database_refactor_phase2::postgres::validate_target(conn).map_err(|_| {
        MigrationError::new(
            MigrationCode::Catalog,
            "source29",
            "frozen PostgreSQL catalog",
        )
    })?;
    validate_table_properties(conn, 55)?;
    let tables = text(
        conn,
        "SELECT string_agg(quote_ident(c.relname),',' ORDER BY c.relname) AS value FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND c.relkind='r' AND c.relname<>'__diesel_schema_migrations'",
    )?;
    execute(
        conn,
        &format!("LOCK TABLE {tables} IN ACCESS EXCLUSIVE MODE"),
    )?;
    // Revalidate after native locks; no managed row is read before the stable boundary.
    validate_table_properties(conn, 55)?;
    super::super::database_refactor_phase2::postgres::validate_target(conn).map_err(|_| {
        MigrationError::new(
            MigrationCode::Catalog,
            "source29",
            "locked frozen PostgreSQL catalog",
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
    execute(conn, create).map_err(|_| db("create targets"))?;
    execute(conn, copy).map_err(|_| db("copy retained facts"))?;
    fault.check(FailurePoint::AfterCopy)?;
    if fault == FailurePoint::CorruptRetainedJson {
        execute(conn, "UPDATE request_record_data SET billing_json='{}'")?;
    }
    execute(conn, replace)?;
    fault.check(FailurePoint::AfterRetirement)?;
    verify_preservation(conn)?;
    fault.check(FailurePoint::BeforeConstraintsRestore)?;
    execute(conn, constraints).map_err(|_| db("restore constraints"))?;
    discard_snapshots(conn)?;
    validate_target(conn)?;
    fault.check(FailurePoint::BeforeRegistration)?;
    diesel::sql_query("INSERT INTO __diesel_schema_migrations(version) VALUES($1)")
        .bind::<Text, _>(VERSION)
        .execute(conn)
        .map_err(|_| db("registration"))?;
    execute(conn, "SET CONSTRAINTS ALL IMMEDIATE")?;
    Ok(MigrationReport { applied: true })
}

fn snapshot(conn: &mut PgConnection, now: i64) -> Result {
    for (table, columns) in manifest()? {
        if table == "operation_audit" {
            continue;
        }
        execute(
            conn,
            &format!(
                "CREATE TEMP TABLE phase3_keep_{table} ON COMMIT DROP AS {}",
                retained_projection(&table, &columns)
            ),
        )?;
    }
    diesel::sql_query("INSERT INTO phase3_keep_system_setting(setting_key,value_json,schema_version,revision,updated_at) VALUES('diagnostic.consumer_key_id','null',1,0,$1)").bind::<BigInt,_>(now).execute(conn).map_err(|_|db("system_setting"))?;
    Ok(())
}
fn verify_preservation(conn: &mut PgConnection) -> Result {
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
                "SELECT count(*) AS value FROM (SELECT {fields} FROM {expected} EXCEPT SELECT {fields} FROM \"{table}\") AS phase3_missing"
            ),
        )?;
        let extra = number(
            conn,
            &format!(
                "SELECT count(*) AS value FROM (SELECT {fields} FROM \"{table}\" EXCEPT SELECT {fields} FROM {expected}) AS phase3_extra"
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
fn discard_snapshots(conn: &mut PgConnection) -> Result {
    for table in manifest()?
        .keys()
        .filter(|t| t.as_str() != "operation_audit")
    {
        execute(conn, &format!("DROP TABLE phase3_keep_{table}"))?;
    }
    Ok(())
}
