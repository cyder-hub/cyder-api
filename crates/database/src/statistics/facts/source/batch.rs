//! Fixed native batches; no per-request child queries or old persisted graphs.
use super::*;
use crate::statistics::facts::native::{self, NativeRowV22};
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text, Untyped},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
pub(in crate::statistics) async fn load_batch<C>(
    conn: &mut C,
    ids: &[i64],
    with_usage: bool,
) -> Result<Vec<FactSnapshot>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    NativeRowV22: FromSqlRow<Untyped, C::Backend>,
{
    native::load(conn, ids, with_usage)
        .await?
        .into_iter()
        .map(assemble)
        .collect()
}
