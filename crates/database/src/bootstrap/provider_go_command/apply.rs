use super::*;
use diesel::{
    PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
    sql_types::BigInt,
};
#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
pub(super) enum Connection<'a> {
    Sqlite(&'a mut SqliteConnection),
    Postgres(&'a mut PgConnection),
}
impl Connection<'_> {
    fn execute(&mut self, sql: &str) -> Result {
        match self {
            Self::Sqlite(c) => c.batch_execute(sql),
            Self::Postgres(c) => c.batch_execute(sql),
        }
        .map_err(|_| db("migration SQL"))
    }
    pub(super) fn number(&mut self, sql: &str) -> Result<i64> {
        let query = diesel::sql_query(sql);
        Ok(match self {
            Self::Sqlite(c) => query.get_result::<Number>(*c),
            Self::Postgres(c) => query.get_result::<Number>(*c),
        }?
        .value)
    }
    fn versions(&mut self) -> Result<Vec<String>> {
        match self {
            Self::Sqlite(c) => super::super::sqlite_registered_versions(c),
            Self::Postgres(c) => super::super::postgres_registered_versions(c),
        }
        .map_err(|_| db("registration"))
    }
    fn validate(&mut self, source: bool) -> Result {
        if source {
            match self {
                Self::Sqlite(c) => super::super::request_evidence_v24::sqlite::validate_target(c),
                Self::Postgres(c) => {
                    super::super::request_evidence_v24::postgres::validate_target(c)
                }
            }
            .map_err(|_| {
                error(
                    MigrationCode::Catalog,
                    None,
                    "exact source31 catalog and values",
                )
            })
        } else {
            match self {
                Self::Sqlite(c) => sqlite::validate_target(c),
                Self::Postgres(c) => postgres::validate_target(c),
            }
        }
    }
}
pub(super) fn apply(conn: &mut Connection<'_>, fault: FailurePoint) -> Result<MigrationReport> {
    if !source_or_target(&conn.versions()?)? {
        conn.validate(false)?;
        return Ok(MigrationReport { applied: false });
    }
    conn.validate(true)?;
    let manifest = manifest()?;
    let pg = matches!(conn, Connection::Postgres(_));
    for (table, columns) in &manifest {
        let fields = super::super::request_evidence_v24::fields(columns);
        let on_commit = if pg { " ON COMMIT DROP" } else { "" };
        conn.execute(&format!("CREATE TEMP TABLE provider32_keep_{table}{on_commit} AS SELECT {fields} FROM \"{table}\""))?;
    }
    let sql = if pg {
        include_str!(
            "../../../migrations/postgres_r102/2026-11-02-120000_provider_go_command/up.sql"
        )
    } else {
        include_str!("../../../migrations/sqlite_r102/2026-11-02-120000_provider_go_command/up.sql")
    };
    let (copy, replace) = sql
        .split_once("-- PROVIDER32_AFTER_COPY")
        .ok_or_else(|| db("SQL sections"))?;
    conn.execute(copy)?;
    fault.check(FailurePoint::AfterCopy)?;
    conn.execute(replace)?;
    fault.check(FailurePoint::AfterReplaceConstraints)?;
    for (table, columns) in &manifest {
        let fields = super::super::request_evidence_v24::fields(columns);
        let saved = format!("provider32_keep_{table}");
        let same_count = conn.number(&format!("SELECT count(*) AS value FROM \"{table}\""))?
            == conn.number(&format!("SELECT count(*) AS value FROM {saved}"))?;
        for (from, to) in [(&saved, table), (table, &saved)] {
            if !same_count || conn.number(&format!("SELECT count(*) AS value FROM (SELECT {fields} FROM \"{from}\" EXCEPT SELECT {fields} FROM \"{to}\") AS provider32_difference"))? != 0 {
                return Err(error(MigrationCode::Preservation,None,"all native facts and Artifact bytes"));
            }
        }
        conn.execute(&format!("DROP TABLE {saved}"))?;
    }
    conn.validate(false)?;
    fault.check(FailurePoint::BeforeRegistration)?;
    conn.execute(&format!(
        "INSERT INTO __diesel_schema_migrations(version) VALUES('{VERSION}')"
    ))?;
    fault.check(FailurePoint::AfterRegistrationBeforeCommit)?;
    Ok(MigrationReport { applied: true })
}
