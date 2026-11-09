//! Complete physical catalog checks. These queries never inspect retained request rows.
use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{BASE_VERSION, BootstrapError, Result, connection::Connection, sql_tokens};

const MARKER: &str = "__diesel_schema_migrations";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Empty,
    Installed,
}

fn json(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|_| BootstrapError::Catalog("invalid catalog JSON"))
}

/// Initial inspection and the locked recheck both use only SELECTs.
pub(super) fn inspect(conn: &mut Connection<'_>) -> Result<State> {
    connection_settings(conn)?;
    let marker_exists = if conn.is_postgres() {
        conn.number("SELECT count(*) AS value FROM pg_class WHERE relnamespace='public'::regnamespace AND relname='__diesel_schema_migrations' AND relkind='r'")?
    } else {
        conn.number("SELECT count(*) AS value FROM main.sqlite_schema WHERE name='__diesel_schema_migrations' AND type='table'")?
    };
    if marker_exists == 0 {
        require_empty(conn)?;
        return Ok(State::Empty);
    }
    validate_marker(conn)?;
    let versions = conn.texts(
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version LIMIT 2",
    )?;
    match versions.as_slice() {
        [] => {
            require_empty(conn)?;
            Ok(State::Empty)
        }
        [version] if version == BASE_VERSION => {
            validate_business(conn)?;
            Ok(State::Installed)
        }
        _ => Err(BootstrapError::Registration),
    }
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
    if conn.is_postgres() {
        if conn.number("SELECT count(*) AS value FROM pg_class c LEFT JOIN pg_index i ON i.indexrelid=c.oid LEFT JOIN pg_class owner ON owner.oid=i.indrelid WHERE c.relnamespace='public'::regnamespace AND NOT (c.relname='__diesel_schema_migrations' AND c.relkind='r') AND NOT (owner.relname='__diesel_schema_migrations' AND c.relkind='i')")? != 0
            || conn.number("SELECT count(*) AS value FROM pg_proc WHERE pronamespace='public'::regnamespace")? != 0
        {
            return Err(BootstrapError::Nonempty);
        }
        validate_pg_types(conn, &BTreeSet::new())?;
        validate_pg_other_objects(conn)?;
    } else if conn.number("SELECT count(*) AS value FROM main.sqlite_schema WHERE name NOT LIKE 'sqlite_%' AND NOT (type='table' AND name='__diesel_schema_migrations')")? != 0 {
        return Err(BootstrapError::Nonempty);
    }
    Ok(())
}

pub(super) fn validate_marker(conn: &mut Connection<'_>) -> Result<()> {
    if conn.is_postgres() {
        let columns = json(&conn.text("SELECT jsonb_agg(jsonb_build_object('name',a.attname,'type',format_type(a.atttypid,a.atttypmod),'not_null',a.attnotnull,'default',pg_get_expr(d.adbin,d.adrelid)) ORDER BY a.attnum)::text AS value FROM pg_class c JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped LEFT JOIN pg_attrdef d ON d.adrelid=c.oid AND d.adnum=a.attnum WHERE c.relnamespace='public'::regnamespace AND c.relname='__diesel_schema_migrations'")?)?;
        if columns != json!([
            {"name":"version","type":"character varying(50)","not_null":true,"default":null},
            {"name":"run_on","type":"timestamp without time zone","not_null":true,"default":"CURRENT_TIMESTAMP"}
        ])
            || conn.number("SELECT count(*) AS value FROM pg_class WHERE relnamespace='public'::regnamespace AND relname='__diesel_schema_migrations' AND relkind='r' AND relpersistence='p' AND NOT relrowsecurity AND NOT relforcerowsecurity AND NOT relispartition")? != 1
            || conn.number("SELECT count(*) AS value FROM pg_attribute a JOIN pg_type t ON t.oid=a.atttypid WHERE a.attrelid='public.__diesel_schema_migrations'::regclass AND a.attnum>0 AND (a.attisdropped OR a.attidentity<>'' OR a.attgenerated<>'' OR a.attcollation<>t.typcollation)")? != 0
            || conn.number("SELECT count(*) AS value FROM pg_constraint WHERE conrelid='public.__diesel_schema_migrations'::regclass")? != 1
            || conn.number("SELECT count(*) AS value FROM pg_constraint WHERE conrelid='public.__diesel_schema_migrations'::regclass AND contype='p' AND conkey=ARRAY[1]::smallint[] AND NOT condeferrable AND convalidated")? != 1
            || conn.number("SELECT count(*) AS value FROM pg_index WHERE indrelid='public.__diesel_schema_migrations'::regclass")? != 1
            || conn.number("SELECT count(*) AS value FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid JOIN pg_am am ON am.oid=c.relam WHERE i.indrelid='public.__diesel_schema_migrations'::regclass AND i.indisprimary AND i.indisunique AND i.indimmediate AND i.indisvalid AND i.indisready AND i.indnatts=1 AND i.indnkeyatts=1 AND i.indkey[0]=1 AND i.indoption[0]=0 AND i.indexprs IS NULL AND i.indpred IS NULL AND am.amname='btree'")? != 1
            || conn.number("SELECT count(*) AS value FROM pg_trigger WHERE tgrelid='public.__diesel_schema_migrations'::regclass")? != 0
        {
            return Err(BootstrapError::Catalog("Diesel registration table"));
        }
    } else {
        let columns = json(&conn.text("SELECT json_group_array(json_object('name',name,'type',upper(type),'not_null',\"notnull\",'default',dflt_value,'pk',pk,'hidden',hidden)) AS value FROM pragma_table_xinfo('__diesel_schema_migrations')")?)?;
        if columns != json!([
            {"name":"version","type":"VARCHAR(50)","not_null":1,"default":null,"pk":1,"hidden":0},
            {"name":"run_on","type":"TIMESTAMP","not_null":1,"default":"CURRENT_TIMESTAMP","pk":0,"hidden":0}
        ])
            || conn.number("SELECT count(*) AS value FROM pragma_foreign_key_list('__diesel_schema_migrations')")? != 0
            || conn.number("SELECT count(*) AS value FROM pragma_index_list('__diesel_schema_migrations')")? != 1
            || conn.number("SELECT count(*) AS value FROM pragma_index_list('__diesel_schema_migrations') WHERE origin='pk' AND \"unique\"=1 AND partial=0")? != 1
            || conn.number("SELECT count(*) AS value FROM pragma_index_xinfo((SELECT name FROM pragma_index_list('__diesel_schema_migrations') WHERE origin='pk')) WHERE key=1 AND (seqno<>0 OR cid<>0 OR \"desc\"<>0 OR coll<>'BINARY')")? != 0
        {
            return Err(BootstrapError::Catalog("Diesel registration table"));
        }
        let sql = conn.text("SELECT sql AS value FROM main.sqlite_schema WHERE type='table' AND name='__diesel_schema_migrations'")?;
        if sql_tokens::tokens(&sql)
            .iter()
            .any(|token| matches!(token.as_str(), "check" | "collate" | "without" | "strict"))
        {
            return Err(BootstrapError::Catalog(
                "Diesel registration table constraints",
            ));
        }
        if conn.number("SELECT count(*) AS value FROM main.sqlite_schema WHERE type='trigger' AND tbl_name='__diesel_schema_migrations'")? != 0 {
            return Err(BootstrapError::Catalog("Diesel registration table trigger"));
        }
    }
    Ok(())
}

pub(super) fn validate_business(conn: &mut Connection<'_>) -> Result<()> {
    if conn.is_postgres() {
        let actual = json(&conn.text(include_str!("catalog/postgres.sql"))?)?;
        let expected = json(include_str!("catalog/postgres.json"))?;
        for field in ["columns", "constraints", "indexes", "triggers", "functions"] {
            if actual[field] != expected[field] {
                return Err(BootstrapError::Catalog(field));
            }
        }
        let tables = expected["columns"]
            .as_array()
            .ok_or(BootstrapError::Catalog("catalog asset"))?
            .iter()
            .filter_map(|column| column["table"].as_str())
            .map(str::to_owned)
            .collect();
        validate_pg_types(conn, &tables)?;
        validate_pg_other_objects(conn)?;
        if conn.number("SELECT count(*) AS value FROM pg_class WHERE relnamespace='public'::regnamespace AND (relkind NOT IN ('r','i') OR relpersistence<>'p' OR relrowsecurity OR relforcerowsecurity OR relispartition)")? != 0 {
            return Err(BootstrapError::Catalog("unexpected public relation"));
        }
        if conn.number("SELECT count(*) AS value FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid WHERE c.relnamespace='public'::regnamespace AND c.relkind='r' AND a.attnum>0 AND (a.attisdropped OR a.attidentity<>'' OR a.attgenerated<>'')")? != 0
            || conn.number("SELECT count(*) AS value FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid WHERE c.relnamespace='public'::regnamespace AND (NOT i.indisvalid OR NOT i.indisready OR NOT i.indislive)")? != 0
            || conn.number("SELECT count(*) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid WHERE c.relnamespace='public'::regnamespace AND t.tgisinternal AND t.tgenabled<>'O'")? != 0
        {
            return Err(BootstrapError::Catalog("inactive or unexpected physical metadata"));
        }
    } else {
        let actual = json(&conn.text(include_str!("catalog/sqlite.sql"))?)?;
        let expected = json(include_str!("catalog/sqlite.json"))?;
        let actual = actual
            .as_array()
            .ok_or(BootstrapError::Catalog("SQLite definitions"))?;
        let expected = expected
            .as_array()
            .ok_or(BootstrapError::Catalog("catalog asset"))?;
        if actual.len() != expected.len()
            || actual.iter().zip(expected).any(|(actual, expected)| {
                ["kind", "name", "table"]
                    .iter()
                    .any(|field| actual[field] != expected[field])
                    || actual["sql"]
                        .as_str()
                        .zip(expected["sql"].as_str())
                        .is_none_or(|(a, b)| sql_tokens::tokens(a) != sql_tokens::tokens(b))
            })
        {
            return Err(BootstrapError::Catalog("SQLite definitions"));
        }
    }
    Ok(())
}

fn validate_pg_types(conn: &mut Connection<'_>, business_tables: &BTreeSet<String>) -> Result<()> {
    let mut tables = business_tables.clone();
    if conn.number("SELECT count(*) AS value FROM pg_class WHERE relnamespace='public'::regnamespace AND relname='__diesel_schema_migrations' AND relkind='r'")? == 1 {
        tables.insert(MARKER.into());
    }
    let expected: BTreeSet<_> = tables
        .iter()
        .flat_map(|table| [table.clone(), format!("_{table}")])
        .collect();
    let actual = conn.texts("SELECT typname AS value FROM pg_type WHERE typnamespace='public'::regnamespace ORDER BY typname")?;
    if actual.into_iter().collect::<BTreeSet<_>>() != expected {
        return Err(BootstrapError::Catalog("unexpected public type"));
    }
    Ok(())
}

fn validate_pg_other_objects(conn: &mut Connection<'_>) -> Result<()> {
    if conn.number("SELECT (SELECT count(*) FROM pg_collation WHERE collnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_conversion WHERE connamespace='public'::regnamespace) + (SELECT count(*) FROM pg_operator WHERE oprnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_opclass WHERE opcnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_opfamily WHERE opfnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_ts_config WHERE cfgnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_ts_dict WHERE dictnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_ts_parser WHERE prsnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_ts_template WHERE tmplnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_statistic_ext WHERE stxnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_policy p JOIN pg_class c ON c.oid=p.polrelid WHERE c.relnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_rewrite r JOIN pg_class c ON c.oid=r.ev_class WHERE c.relnamespace='public'::regnamespace) AS value")? != 0 {
        return Err(BootstrapError::Catalog("unexpected public object"));
    }
    Ok(())
}
