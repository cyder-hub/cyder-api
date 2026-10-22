use super::{schema_contract::RESET_TABLES, *};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use std::collections::BTreeSet;

#[derive(QueryableByName)]
pub(crate) struct Protection {
    #[diesel(sql_type=Text)]
    pub name: String,
    #[diesel(sql_type=Text)]
    pub table_name: String,
}
#[derive(QueryableByName)]
struct Edge {
    #[diesel(sql_type=Text)]
    child: String,
    #[diesel(sql_type=Text)]
    parent: String,
}
pub(crate) struct SourceCatalog {
    pub cleanup: Vec<&'static str>,
    pub protections: Vec<Protection>,
}

pub(crate) fn is_source28(versions: &[String]) -> bool {
    versions.len() == 28
        && versions.last().map(String::as_str)
            == Some(super::super::database_refactor_phase1::sqlite::VERSION)
        && super::super::classify_versions("phase2 source", versions[..27].to_vec()).ok()
            == Some(super::super::MigrationState::FactsOnly27)
}

pub(crate) fn inspect(source: &mut SourceConnection<'_>) -> Result<SourceCatalog> {
    let invalid = || {
        PreparationError::new(
            PreparationCode::SourceBoundary,
            "source28",
            None,
            "exact contiguous step28",
        )
    };
    let versions = match source {
        SourceConnection::Sqlite(c) => super::super::sqlite_registered_versions(c),
        SourceConnection::Postgres(c) => super::super::postgres_registered_versions(c),
    }
    .map_err(|_| invalid())?;
    if !is_source28(&versions) {
        return Err(invalid());
    }
    let catalog_error = || {
        PreparationError::new(
            PreparationCode::Catalog,
            "source28",
            None,
            "frozen catalog, constraints and protections",
        )
    };
    match source {
        SourceConnection::Sqlite(c) => {
            super::super::database_refactor_phase1::sqlite::validate_catalog(c)
        }
        SourceConnection::Postgres(c) => {
            super::super::database_refactor_phase1::postgres::validate_catalog(c)
        }
    }
    .map_err(|error| {
        let message = error.to_string();
        let mut safe = catalog_error();
        if let Some(name) = schema_contract::SOURCE_OBJECT_NAMES
            .iter()
            .find(|name| message.contains(**name))
        {
            safe.field = format!("catalog object {name}");
        } else if let Some(category) = [
            "columns",
            "constraints",
            "indexes",
            "protections",
            "functions",
        ]
        .into_iter()
        .find(|category| message.contains(category))
        {
            safe.field = format!("catalog {category}");
        }
        safe
    })?;
    let (edges, protections, temp) = match source {
        SourceConnection::Sqlite(_) => (
            "SELECT DISTINCT m.name AS child,p.\"table\" AS parent FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) p WHERE m.type='table' ORDER BY child,parent",
            "SELECT name,tbl_name AS table_name FROM sqlite_master WHERE type='trigger' ORDER BY name",
            "SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE name LIKE 'phase2_%'",
        ),
        SourceConnection::Postgres(_) => (
            "SELECT DISTINCT c.relname AS child,p.relname AS parent FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_class p ON p.oid=f.confrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND f.contype='f' ORDER BY child,parent",
            "SELECT t.tgname AS name,c.relname AS table_name FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema() AND NOT t.tgisinternal ORDER BY name",
            "SELECT COUNT(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema() AND relname LIKE 'phase2_%'",
        ),
    };
    if source.count("source28", temp)? != 0 {
        return Err(catalog_error());
    }
    if matches!(source, SourceConnection::Sqlite(_)) {
        #[derive(QueryableByName)]
        struct Violation {
            #[diesel(sql_type=Text)]
            child: String,
            #[diesel(sql_type=diesel::sql_types::Nullable<BigInt>)]
            id: Option<i64>,
        }
        if let Some(row) = source
            .query::<Violation>(
                "source28",
                "SELECT \"table\" AS child,rowid AS id FROM pragma_foreign_key_check LIMIT 1",
            )?
            .first()
        {
            let table = schema_contract::SOURCE_OBJECT_NAMES
                .iter()
                .copied()
                .find(|name| *name == row.child)
                .unwrap_or("source28");
            return Err(PreparationError::new(
                PreparationCode::Ownership,
                table,
                row.id,
                "foreign key",
            ));
        }
    }
    let edges = source.query::<Edge>("source28", edges)?;
    let cleanup = cleanup_order(edges.into_iter().map(|e| (e.child, e.parent)).collect())?;
    let protections = source.query::<Protection>("source28", protections)?;
    if protections
        .iter()
        .any(|p| !identifier(&p.name) || !identifier(&p.table_name))
    {
        return Err(catalog_error());
    }
    validate_sqlite_numbers(source)?;
    Ok(SourceCatalog {
        cleanup,
        protections,
    })
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub(crate) fn cleanup_order(edges: Vec<(String, String)>) -> Result<Vec<&'static str>> {
    let mut pending = RESET_TABLES.iter().copied().collect::<BTreeSet<_>>();
    if edges
        .iter()
        .any(|(c, p)| pending.contains(p.as_str()) && !pending.contains(c.as_str()))
    {
        return Err(PreparationError::new(
            PreparationCode::UnapprovedReference,
            "source28",
            None,
            "outside reset whitelist",
        ));
    }
    let mut ordered = Vec::new();
    while !pending.is_empty() {
        let ready = pending
            .iter()
            .copied()
            .filter(|p| {
                !edges
                    .iter()
                    .any(|(c, parent)| parent == p && pending.contains(c.as_str()))
            })
            .collect::<Vec<_>>();
        if ready.is_empty() {
            return Err(PreparationError::new(
                PreparationCode::DependencyCycle,
                "source28",
                None,
                "reset foreign keys",
            ));
        }
        for table in ready {
            pending.remove(table);
            ordered.push(table);
        }
    }
    Ok(ordered)
}
fn validate_sqlite_numbers(source: &mut SourceConnection<'_>) -> Result {
    if !matches!(source, SourceConnection::Sqlite(_)) {
        return Ok(());
    }
    #[derive(QueryableByName)]
    struct Bad {
        #[diesel(sql_type=diesel::sql_types::Nullable<BigInt>)]
        id: Option<i64>,
        #[diesel(sql_type=BigInt)]
        field_no: i64,
    }
    for &(table, columns) in schema_contract::SQLITE_NUMBER_COLUMNS {
        let identity = schema_contract::SOURCE_NUMERIC_ROW_IDS
            .iter()
            .find(|(name, _)| *name == table)
            .map(|(_, column)| *column);
        let predicates = columns
            .iter()
            .map(|(c, b)| {
                format!(
                    "(\"{c}\" IS NOT NULL AND (typeof(\"{c}\")<>'integer'{}))",
                    if *b {
                        format!(" OR \"{c}\" NOT IN (0,1)")
                    } else if identity == Some(*c) {
                        // Every paged configuration identity must be positive;
                        // otherwise an id>cursor scan would silently skip it.
                        format!(" OR \"{c}\"<=0")
                    } else {
                        String::new()
                    }
                )
            })
            .collect::<Vec<_>>();
        let id = if let Some(column) = identity {
            format!("CASE WHEN typeof(\"{column}\")='integer' THEN \"{column}\" ELSE NULL END")
        } else {
            "NULL".into()
        };
        let cases = predicates
            .iter()
            .enumerate()
            .map(|(i, p)| format!("WHEN {p} THEN {i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let sql = format!(
            "SELECT {id} AS id,CASE {cases} ELSE -1 END AS field_no FROM \"{table}\" WHERE {} LIMIT 1",
            predicates.join(" OR ")
        );
        if let Some(b) = source.query::<Bad>(table, &sql)?.first() {
            let col = columns
                .get(b.field_no as usize)
                .map(|(c, _)| *c)
                .unwrap_or("integer field");
            return Err(PreparationError::new(
                if identity == Some(col) {
                    PreparationCode::InvalidValue
                } else {
                    PreparationCode::InvalidInteger
                },
                table,
                b.id,
                col,
            ));
        }
    }
    Ok(())
}
