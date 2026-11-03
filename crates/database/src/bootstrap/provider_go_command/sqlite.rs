use super::*;
use diesel::{QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text};

#[derive(QueryableByName, serde::Deserialize, PartialEq, Eq)]
struct Object {
    #[serde(rename = "type")]
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=Text)]
    name: String,
    #[serde(rename = "table")]
    #[diesel(sql_type=Text)]
    owner: String,
    #[diesel(sql_type=Text)]
    sql: String,
}
pub(crate) fn validate_target(conn: &mut SqliteConnection) -> Result {
    let expected: Vec<Object> = serde_json::from_str(include_str!("sqlite-target-catalog.json"))
        .map_err(|_| db("SQLite catalog asset"))?;
    let actual=diesel::sql_query("SELECT type AS kind,name,tbl_name AS owner,sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND tbl_name<>'__diesel_schema_migrations' ORDER BY type,name").load::<Object>(conn).map_err(|_|db("SQLite catalog"))?;
    if actual.len() != expected.len()
        || actual.iter().zip(&expected).any(|(a, b)| {
            a.kind != b.kind
                || a.name != b.name
                || a.owner != b.owner
                || super::sqlite_tokens::tokens(&a.sql) != super::sqlite_tokens::tokens(&b.sql)
        })
    {
        return Err(error(
            MigrationCode::Catalog,
            None,
            "SQLite exact target32 definitions",
        ));
    }
    super::super::database_refactor_phase3::sqlite::validate_values(conn).map_err(|_| {
        error(
            MigrationCode::InvalidSource,
            None,
            "SQLite constraints/foreign keys",
        )
    })?;
    if apply::Connection::Sqlite(conn).number("SELECT count(*) AS value FROM sqlite_temp_master")?
        != 0
    {
        return Err(error(
            MigrationCode::Catalog,
            None,
            "unexpected temporary schema",
        ));
    }
    Ok(())
}
pub(crate) fn apply_in_transaction(
    conn: &mut SqliteConnection,
    fault: FailurePoint,
) -> Result<MigrationReport> {
    super::apply::apply(&mut super::apply::Connection::Sqlite(conn), fault)
}
