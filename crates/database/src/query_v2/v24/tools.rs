//! Keyset tool reads are bounded independently of parent page size.
use super::{invalid, rows::RequestToolSummaryV24};
use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseRuntime,
        query_read::{QueryReadScope, before_statement},
    },
    statistics::facts::statement::Statement,
};
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text, Untyped},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

pub(crate) const PAGE: usize = 512;
pub(crate) trait ToolRowKey {
    fn key(&self) -> (i64, i32);
}
impl ToolRowKey for RequestToolSummaryV24 {
    fn key(&self) -> (i64, i32) {
        (self.request_record_id, self.tool_ordinal)
    }
}

pub(crate) async fn scan<C, R, F>(
    conn: &mut C,
    database: &DatabaseRuntime,
    parents: &[i64],
    columns: &str,
    postgres: bool,
    mut visit: F,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    R: ToolRowKey + FromSqlRow<Untyped, C::Backend> + Send + 'static,
    F: FnMut(R) -> Result<(), PersistenceError> + Send,
{
    if parents.is_empty() {
        return Ok(());
    }
    if parents.len() > PAGE || parents.iter().any(|id| *id <= 0) {
        return Err(invalid("invalid parent tool batch"));
    }
    let placeholders = (1..=parents.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let base = parents.len();
    let sql = format!(
        "SELECT {columns} FROM request_record_tool t JOIN request_record r ON r.record_id=t.request_record_id LEFT JOIN model_version mv ON mv.id=t.model_version_id LEFT JOIN provider p ON p.id=COALESCE(mv.provider_id,r.provider_id) WHERE t.request_record_id IN ({placeholders}) AND (t.request_record_id,t.tool_ordinal)>(${},${}) ORDER BY t.request_record_id,t.tool_ordinal LIMIT ${}",
        base + 1,
        base + 2,
        base + 3
    );
    let sql = if postgres { sql } else { sql.replace('$', "?") };
    let mut after = (0_i64, -1_i32);
    loop {
        QueryReadScope::check_current(database)?;
        before_statement(conn).await?;
        let mut statement = Statement::new(sql.clone()).uncached();
        for id in parents {
            statement = statement.bind::<BigInt, _>(*id);
        }
        statement = statement
            .bind::<BigInt, _>(after.0)
            .bind::<BigInt, _>(i64::from(after.1))
            .bind::<BigInt, _>(PAGE as i64);
        let page = statement.load::<R>(&mut *conn).await?;
        let len = page.len();
        #[cfg(any(test, feature = "test-support"))]
        if len > 0 {
            crate::runtime::measurement::measure_statistics_batch(len, 0);
        }
        for row in page {
            let key = row.key();
            if key <= after || !parents.contains(&key.0) {
                return Err(invalid("invalid tool page boundary"));
            }
            after = key;
            visit(row)?;
        }
        if len < PAGE {
            return Ok(());
        }
    }
}
