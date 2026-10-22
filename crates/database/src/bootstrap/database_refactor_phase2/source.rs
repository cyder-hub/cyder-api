use super::{PreparationCode, PreparationError, Result};
use diesel::{
    PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
    sql_types::BigInt,
};

pub(crate) enum SourceConnection<'a> {
    Sqlite(&'a mut SqliteConnection),
    Postgres(&'a mut PgConnection),
}
impl SourceConnection<'_> {
    pub(crate) fn query<T>(&mut self, table: &'static str, sql: &str) -> Result<Vec<T>>
    where
        T: QueryableByName<diesel::sqlite::Sqlite> + QueryableByName<diesel::pg::Pg> + 'static,
    {
        match self {
            Self::Sqlite(c) => diesel::sql_query(sql).load::<T>(*c),
            Self::Postgres(c) => diesel::sql_query(sql).load::<T>(*c),
        }
        .map_err(|_| db(table))
    }
    pub(crate) fn load<T>(&mut self, table: &'static str, sql: &str, id: i64) -> Result<Vec<T>>
    where
        T: QueryableByName<diesel::sqlite::Sqlite> + QueryableByName<diesel::pg::Pg> + 'static,
    {
        match self {
            Self::Sqlite(c) => diesel::sql_query(sql).bind::<BigInt, _>(id).load::<T>(*c),
            Self::Postgres(c) => diesel::sql_query(sql).bind::<BigInt, _>(id).load::<T>(*c),
        }
        .map_err(|_| db(table))
    }
    pub(crate) fn execute(&mut self, table: &'static str, sql: &str) -> Result {
        match self {
            Self::Sqlite(c) => c.batch_execute(sql),
            Self::Postgres(c) => c.batch_execute(sql),
        }
        .map_err(|_| db(table))
    }
    pub(crate) fn count(&mut self, table: &'static str, sql: &str) -> Result<i64> {
        #[derive(QueryableByName)]
        struct Row {
            #[diesel(sql_type=BigInt)]
            value: i64,
        }
        match self.query::<Row>(table, sql)?.as_slice() {
            [r] => Ok(r.value),
            _ => Err(db(table)),
        }
    }
    pub(crate) fn bytes(&self, col: &str) -> String {
        match self {
            Self::Sqlite(_) => format!("length(CAST({col} AS BLOB))"),
            Self::Postgres(_) => format!("octet_length({col})"),
        }
    }
}
pub(crate) fn db(table: &'static str) -> PreparationError {
    PreparationError::new(PreparationCode::Database, table, None, "database operation")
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
