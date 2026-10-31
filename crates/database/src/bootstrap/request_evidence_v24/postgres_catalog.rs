//! Independent native PostgreSQL17 target31 catalog validation.
use super::*;
use diesel::{PgConnection, QueryableByName, RunQueryDsl, sql_types::Text};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(QueryableByName)]
struct JsonRow {
    #[diesel(sql_type=Text)]
    value: String,
}
const QUERIES: &[(&str, &str)] = &[
    (
        "columns",
        "SELECT COALESCE(json_agg(row_to_json(x) ORDER BY table_name,ordinal_position),'[]')::text AS value FROM (SELECT table_name,column_name,ordinal_position,is_nullable,data_type,column_default FROM information_schema.columns WHERE table_schema=current_schema() AND table_name<>'__diesel_schema_migrations') x",
    ),
    (
        "constraints",
        "SELECT COALESCE(json_agg(row_to_json(x) ORDER BY table_name,name),'[]')::text AS value FROM (SELECT c.relname AS table_name,f.conname AS name,f.contype AS kind,pg_get_constraintdef(f.oid) AS definition,f.convalidated AS validated,f.condeferrable AS deferrable,f.condeferred AS initially_deferred FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND c.relname<>'__diesel_schema_migrations') x",
    ),
    (
        "indexes",
        "SELECT COALESCE(json_agg(row_to_json(x) ORDER BY table_name,name),'[]')::text AS value FROM (SELECT tablename AS table_name,indexname AS name,indexdef AS definition FROM pg_indexes WHERE schemaname=current_schema() AND tablename<>'__diesel_schema_migrations') x",
    ),
    (
        "protections",
        "SELECT COALESCE(json_agg(row_to_json(x) ORDER BY table_name,name),'[]')::text AS value FROM (SELECT c.relname AS table_name,t.tgname AS name,pg_get_triggerdef(t.oid) AS definition,p.proname AS function_name FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_proc p ON p.oid=t.tgfoid WHERE n.nspname=current_schema() AND NOT t.tgisinternal) x",
    ),
    (
        "functions",
        "SELECT COALESCE(json_agg(row_to_json(x) ORDER BY name),'[]')::text AS value FROM (SELECT p.proname AS name,pg_get_functiondef(p.oid) AS definition FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=current_schema()) x",
    ),
];

pub(crate) fn snapshot(conn: &mut PgConnection) -> Result<Value> {
    let mut result = BTreeMap::<String, Value>::new();
    for (key, sql) in QUERIES {
        let row = diesel::sql_query(*sql)
            .get_result::<JsonRow>(conn)
            .map_err(|_| db("target31 catalog"))?;
        result.insert(
            (*key).to_owned(),
            serde_json::from_str(&row.value).map_err(|_| db("catalog result"))?,
        );
    }
    serde_json::to_value(result).map_err(|_| db("catalog result"))
}
pub(crate) fn validate(conn: &mut PgConnection) -> Result {
    // Untouched Source30 definitions stay verbatim; re-parsing CHECK SQL can flatten its AST.
    let expected: Value = serde_json::from_str(include_str!("postgres-target-catalog.json"))
        .map_err(|_| db("catalog asset"))?;
    let actual = snapshot(conn)?;
    for (key, _) in QUERIES {
        if actual[*key] != expected[*key] {
            return Err(error(
                MigrationCode::Catalog,
                None,
                match *key {
                    "columns" => "PostgreSQL columns",
                    "constraints" => "PostgreSQL constraints",
                    "indexes" => "PostgreSQL indexes",
                    "protections" => "PostgreSQL protections",
                    _ => "PostgreSQL functions",
                },
            ));
        }
    }
    Ok(())
}
