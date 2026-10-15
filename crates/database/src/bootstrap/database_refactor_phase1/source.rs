use super::super::MigrationBootstrapResult;
use diesel::{
    PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
    sql_types::BigInt,
};

pub(crate) enum SourceConnection<'a> {
    Sqlite(&'a mut SqliteConnection),
    Postgres(&'a mut PgConnection),
}
impl SourceConnection<'_> {
    pub(crate) fn execute(&mut self, sql: &str) -> MigrationBootstrapResult {
        match self {
            Self::Sqlite(conn) => conn.batch_execute(sql)?,
            Self::Postgres(conn) => conn.batch_execute(sql)?,
        };
        Ok(())
    }
    pub(crate) fn query<T>(&mut self, sql: &str) -> MigrationBootstrapResult<Vec<T>>
    where
        T: QueryableByName<diesel::sqlite::Sqlite> + QueryableByName<diesel::pg::Pg> + 'static,
    {
        Ok(match self {
            Self::Sqlite(conn) => diesel::sql_query(sql).load::<T>(*conn)?,
            Self::Postgres(conn) => diesel::sql_query(sql).load::<T>(*conn)?,
        })
    }
    pub(crate) fn count(&mut self, sql: &str) -> MigrationBootstrapResult<i64> {
        #[derive(QueryableByName)]
        struct Count {
            #[diesel(sql_type=BigInt)]
            value: i64,
        }
        let rows = self.query::<Count>(sql)?;
        match rows.as_slice() {
            [row] => Ok(row.value),
            _ => Err(std::io::Error::other("phase1 count must return one row").into()),
        }
    }
    pub(crate) fn distinct(&self, left: &str, right: &str) -> String {
        match self {
            Self::Sqlite(_) => format!("{left} IS NOT {right}"),
            Self::Postgres(_) => format!("{left} IS DISTINCT FROM {right}"),
        }
    }
    pub(crate) fn bytes_expression(&self, column: &str) -> String {
        match self {
            Self::Sqlite(_) => format!("length(CAST({column} AS BLOB))"),
            Self::Postgres(_) => format!("octet_length({column})"),
        }
    }
    pub(crate) fn load<T>(&mut self, sql: &str, id: i64) -> MigrationBootstrapResult<Vec<T>>
    where
        T: QueryableByName<diesel::sqlite::Sqlite> + QueryableByName<diesel::pg::Pg> + 'static,
    {
        Ok(match self {
            Self::Sqlite(conn) => diesel::sql_query(sql)
                .bind::<BigInt, _>(id)
                .load::<T>(*conn)?,
            Self::Postgres(conn) => diesel::sql_query(sql)
                .bind::<BigInt, _>(id)
                .load::<T>(*conn)?,
        })
    }
}

macro_rules! on_source {
    ($source:expr,$conn:ident,$body:block) => {
        match $source {
            SourceConnection::Sqlite($conn) => $body,
            SourceConnection::Postgres($conn) => $body,
        }
    };
}
pub(crate) use on_source;
