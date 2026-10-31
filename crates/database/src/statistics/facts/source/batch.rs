//! Bounded parent accumulators and independent streaming tool batches.
use super::*;
use crate::{
    query_v2::v24::RequestToolSummaryV24,
    runtime::DatabaseRuntime,
    statistics::facts::native24::{self, ParentV24},
};
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text, Untyped},
};
use diesel_async::AsyncConnection;
pub(in crate::statistics) async fn load_batch<C>(
    conn: &mut C,
    database: &DatabaseRuntime,
    ids: &[i64],
    plan: &FactReadPlan,
    postgres: bool,
) -> Result<Vec<FactSnapshot>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    ParentV24: FromSqlRow<Untyped, C::Backend>,
    RequestToolSummaryV24: FromSqlRow<Untyped, C::Backend>,
{
    let mut parents = native24::load_parents(conn, database, ids, plan.owner.is_some())
        .await?
        .into_iter()
        .map(|parent| {
            Ok((
                parent.record.record_id,
                RequestAccumulator::new(parent, plan)?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, PersistenceError>>()?;
    native24::scan_tools(
        conn,
        database,
        ids,
        plan.owner.is_some(),
        postgres,
        |tool| {
            parents
                .get_mut(&tool.request_record_id)
                .ok_or_else(|| integrity("unselected tool parent"))?
                .tool(plan, tool)
        },
    )
    .await?;
    ids.iter()
        .map(|id| {
            parents
                .remove(id)
                .ok_or_else(|| integrity("missing parent accumulator"))?
                .finish(plan)
        })
        .collect()
}
