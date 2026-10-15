//! At most 32 owned roots / 8192 quantity leaves per statement. No SQL integer
//! SUM: each summary is exact u128 and survives as decimal text on the wire.
use super::*;
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{HasSqlType, Untyped},
};
use diesel_async::AsyncConnection;
#[derive(QueryableByName)]
pub(super) struct Row {
    #[diesel(sql_type=BigInt)]
    record_id: i64,
    #[diesel(sql_type=Text)]
    measure: String,
    #[diesel(sql_type=Text)]
    direction: String,
    #[diesel(sql_type=Text)]
    cache_kind: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    quantity: Option<i64>,
}
pub(super) async fn fill<C>(
    conn: &mut C,
    database: &DatabaseRuntime,
    user_id: i64,
    rows: &mut [UserRequestRow],
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Row: FromSqlRow<Untyped, C::Backend>,
{
    for page in rows.chunks_mut(32) {
        crate::runtime::query_read::QueryReadScope::check_current(database)?;
        crate::runtime::query_read::before_statement(conn).await?;
        let list = (2..=page.len() + 1)
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let bound = page.len()
            * cyder_domain::usage::v2::MAX_USAGE_COMPONENTS
            * cyder_domain::usage::v2::MAX_QUANTITIES_PER_COMPONENT;
        let mut sql=crate::source27_statistics::facts::statement::Statement::new(format!("SELECT q.request_record_id AS record_id,q.measure,q.direction,q.cache_kind,q.quantity FROM request_usage_quantity q JOIN request_record r ON r.record_id=q.request_record_id WHERE r.user_id=$1 AND q.request_record_id IN ({list}) AND q.availability='KNOWN' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY q.request_record_id,q.component_ordinal,q.quantity_ordinal LIMIT {}",bound+1)).uncached().bind::<BigInt,_>(user_id);
        for row in &*page {
            sql = sql.bind::<BigInt, _>(row.record_id);
        }
        let leaves = diesel_async::RunQueryDsl::load::<Row>(sql, &mut *conn)
            .await
            .map_err(PersistenceError::from)?;
        if leaves.len() > bound {
            return Err(PersistenceError::DatabaseFatal(Some(
                "owned quantity page exceeds fact bounds".into(),
            )));
        }
        let mut sums = page
            .iter()
            .map(|r| (r.record_id, [None::<u128>; 5]))
            .collect::<BTreeMap<_, _>>();
        for row in leaves {
            let value = u128::try_from(row.quantity.ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some("missing known quantity".into()))
            })?)
            .map_err(|_| PersistenceError::DatabaseFatal(Some("negative known quantity".into())))?;
            let sums = sums.get_mut(&row.record_id).ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some("unselected quantity root".into()))
            })?;
            let indices = match (
                row.measure.as_str(),
                row.direction.as_str(),
                row.cache_kind.as_str(),
            ) {
                ("TOKEN", "INPUT", "READ") => &[0, 1][..],
                ("TOKEN", "INPUT", _) => &[0][..],
                ("TOKEN", "OUTPUT", _) => &[2][..],
                ("IMAGE", "INPUT", _) => &[3][..],
                ("IMAGE", "OUTPUT", _) => &[4][..],
                _ => &[][..],
            };
            for index in indices {
                sums[*index] = Some(sums[*index].unwrap_or(0).checked_add(value).ok_or_else(
                    || PersistenceError::DatabaseFatal(Some("owned quantity overflow".into())),
                )?);
            }
        }
        for row in page {
            let value = sums
                .remove(&row.record_id)
                .expect("bounded owned root")
                .map(|v| v.map(|v| v.to_string()));
            [
                row.known_input_tokens,
                row.known_cache_read_input_tokens,
                row.known_output_tokens,
                row.known_input_images,
                row.known_output_images,
            ] = value;
        }
    }
    Ok(())
}
