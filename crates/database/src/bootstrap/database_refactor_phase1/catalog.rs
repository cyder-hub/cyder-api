use super::{
    super::MigrationBootstrapResult,
    prepare::{ForeignKeyEdge, cleanup_order},
    schema_contract::SOURCE_COLUMNS_27,
    source::SourceConnection,
};
use diesel::{QueryableByName, sql_types::Text};
use std::collections::BTreeMap;

#[derive(QueryableByName)]
struct ColumnRow {
    #[diesel(sql_type=Text)]
    table_name: String,
    #[diesel(sql_type=Text)]
    column_name: String,
}
#[derive(QueryableByName)]
struct EdgeRow {
    #[diesel(sql_type=Text)]
    child: String,
    #[diesel(sql_type=Text)]
    parent: String,
}
#[derive(QueryableByName)]
pub(crate) struct Protection {
    #[diesel(sql_type=Text)]
    pub name: String,
    #[diesel(sql_type=Text)]
    pub table_name: String,
    #[diesel(sql_type=Text)]
    pub definition: String,
}
pub(crate) struct SourceCatalog {
    pub cleanup: Vec<&'static str>,
    pub protections: Vec<Protection>,
}

pub(crate) fn inspect(
    source: &mut SourceConnection<'_>,
) -> MigrationBootstrapResult<SourceCatalog> {
    match source {
        SourceConnection::Sqlite(_) => {
            if source.count("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")? != 0 {
                return Err(
                    std::io::Error::other("phase1 source has foreign key violations").into(),
                );
            }
        }
        SourceConnection::Postgres(_) => {
            if source.count("SELECT COUNT(*) AS value FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_class p ON p.oid=f.confrelid JOIN pg_namespace pn ON pn.oid=p.relnamespace WHERE n.nspname=current_schema() AND f.contype='f' AND (pn.nspname<>current_schema() OR NOT f.convalidated)")?!=0 {return Err(std::io::Error::other("phase1 source has an unvalidated or external foreign key").into());}
            if source.count("SELECT COUNT(*) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND t.tgenabled NOT IN ('O','A')")?!=0 {return Err("phase1 source has disabled protections".into());}
        }
    }
    let (columns, edges, protections) = match source {
        SourceConnection::Sqlite(_) => (
            "SELECT m.name AS table_name,p.name AS column_name FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' AND m.name<>'__diesel_schema_migrations' ORDER BY m.name,p.cid",
            "SELECT DISTINCT m.name AS child,p.\"table\" AS parent FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) p WHERE m.type='table' ORDER BY child,parent",
            "SELECT name,tbl_name AS table_name,sql AS definition FROM sqlite_master WHERE type='trigger' ORDER BY tbl_name,name",
        ),
        SourceConnection::Postgres(_) => (
            "SELECT table_name,column_name FROM information_schema.columns WHERE table_schema=current_schema() AND table_name<>'__diesel_schema_migrations' ORDER BY table_name,ordinal_position",
            "SELECT DISTINCT c.relname AS child,p.relname AS parent FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_class p ON p.oid=f.confrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND f.contype='f' ORDER BY child,parent",
            "SELECT t.tgname AS name,c.relname AS table_name,pg_get_triggerdef(t.oid) AS definition FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND NOT t.tgisinternal ORDER BY c.relname,t.tgname",
        ),
    };
    let mut actual = BTreeMap::<String, Vec<String>>::new();
    for row in source.query::<ColumnRow>(columns)? {
        actual
            .entry(row.table_name)
            .or_default()
            .push(row.column_name);
    }
    let mut expected = SOURCE_COLUMNS_27
        .iter()
        .map(|(t, c)| {
            (
                t.to_string(),
                c.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    if matches!(source, SourceConnection::Postgres(_)) {
        for (table, columns) in super::schema_contract::SOURCE_POSTGRES_COLUMN_OVERRIDES {
            expected.insert(
                table.to_string(),
                columns.iter().map(|c| c.to_string()).collect(),
            );
        }
    }
    if actual != expected {
        return Err(std::io::Error::other(
            "phase1 requires the exact 85-table/766-column source27 inventory",
        )
        .into());
    }
    let edges = source
        .query::<EdgeRow>(edges)?
        .into_iter()
        .map(|r| ForeignKeyEdge {
            child: r.child,
            parent: r.parent,
        })
        .collect::<Vec<_>>();
    let cleanup = cleanup_order(&edges)?;
    let protections = source.query::<Protection>(protections)?;
    for p in &protections {
        if !identifier(&p.name) || !expected.contains_key(&p.table_name) {
            return Err(
                std::io::Error::other("phase1 unrecognized trigger owner or identifier").into(),
            );
        }
    }
    if let SourceConnection::Sqlite(conn) = source {
        super::sqlite_catalog::validate_source(conn)?;
    }
    if let SourceConnection::Postgres(conn) = source {
        super::postgres_catalog::validate_source(conn)?;
    }
    Ok(SourceCatalog {
        cleanup,
        protections,
    })
}
pub(crate) fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
