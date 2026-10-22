//! Six parameterized ID widths for the ingest range; larger edge pages retain
//! the uncached raw-query path. Limits use a bind so padding never widens the
//! allocation/corruption guard for the actual number of selected requests.
use super::super::integrity;
use crate::error::PersistenceError;
use crate::statistics::facts::statement::Statement;
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text, Untyped},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

pub(in crate::statistics) fn list(ids: &[i64]) -> String {
    if ids.len() <= 32 {
        (1..=ids.len().next_power_of_two())
            .map(|slot| format!("${slot}"))
            .collect::<Vec<_>>()
            .join(",")
    } else {
        ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    }
}

pub(in crate::statistics) async fn load<C, T>(
    conn: &mut C,
    sql: String,
    ids: &[i64],
    limit: usize,
) -> Result<Vec<T>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    T: FromSqlRow<Untyped, C::Backend> + Send + 'static,
{
    crate::runtime::query_read::before_statement(conn).await?;
    if ids.len() > 32 {
        return diesel::sql_query(format!("{sql} LIMIT {limit}"))
            .load::<T>(conn)
            .await
            .map_err(PersistenceError::from);
    }
    let width = ids.len().next_power_of_two();
    let mut query = Statement::<C::Backend>::new(format!("{sql} LIMIT ${}", width + 1));
    // Zero cannot identify a validated request. Keep the six SQL texts stable
    // while preserving caller order and the exact per-request row bound.
    for id in ids.iter().copied().chain(std::iter::repeat(0)).take(width) {
        query = query.bind::<BigInt, _>(id);
    }
    query
        .bind::<BigInt, _>(i64::try_from(limit).map_err(|_| integrity("source limit overflow"))?)
        .load::<T>(conn)
        .await
        .map_err(PersistenceError::from)
}
