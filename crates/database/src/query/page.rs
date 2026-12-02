use super::{
    filter::Predicate,
    projection::RequestAccumulator,
    rows::{RequestRow, RequestToolSummary},
    *,
};
use crate::runtime::{
    DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    query_read::{QueryReadScope, before_statement},
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text, Untyped},
};
use diesel_async::AsyncConnection;
use serde::Serialize;
use std::collections::BTreeMap;

pub(crate) const JOINS: &str = "FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id LEFT JOIN users u ON u.id=r.user_id LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id LEFT JOIN api_key_credential kc ON kc.id=r.api_key_credential_id AND kc.api_key_id=r.api_key_id LEFT JOIN provider p ON p.id=r.provider_id LEFT JOIN provider_version pv ON pv.id=r.provider_version_id AND pv.provider_id=r.provider_id LEFT JOIN provider_credential pc ON pc.id=r.provider_credential_id AND pc.provider_id=r.provider_id LEFT JOIN model_version mv ON mv.id=r.model_version_id AND mv.model_id=r.model_id AND mv.provider_id=r.provider_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id LEFT JOIN credit_transaction ct ON ct.request_record_id=r.record_id AND ct.kind='COST_DEBIT' LEFT JOIN credit_account ca ON ca.user_id=r.user_id";
const ORDER: &str = "ORDER BY r.received_at DESC,r.record_id DESC";
#[cfg(test)]
#[path = "filter_tests.rs"]
mod filter_tests;
macro_rules! statement {
    ($sql:expr,$values:expr,$postgres:expr)=>{{
        let sql:String=$sql;
        let mut statement=$crate::statistics::facts::statement::Statement::new(if $postgres {sql}else{sql.replace('$',"?")}).uncached();
        for value in $values {statement=match value {$crate::query::filter::Bind::Number(value)=>statement.bind::<diesel::sql_types::BigInt,_>(value),$crate::query::filter::Bind::OptionalNumber(value)=>statement.bind::<diesel::sql_types::Nullable<diesel::sql_types::BigInt>,_>(value),$crate::query::filter::Bind::Text(value)=>statement.bind::<diesel::sql_types::Text,_>(value)};}
        statement
    }};
}
pub(super) use statement;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, QueryableByName)]
pub struct RequestCursor {
    #[diesel(sql_type=BigInt)]
    pub received_at: i64,
    #[diesel(sql_type=BigInt)]
    #[serde(serialize_with = "super::rows::exact")]
    pub record_id: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestPage {
    pub items: Vec<RequestSummary>,
    pub total: i64,
    pub next: Option<RequestCursor>,
    pub snapshot_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestNumberedPage {
    pub items: Vec<RequestSummary>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub snapshot_at: i64,
}
#[derive(QueryableByName)]
pub(super) struct CountRow {
    #[diesel(sql_type=BigInt)]
    pub total: i64,
}
pub struct RequestQueryRepository;

pub(super) async fn summaries<C>(
    conn: &mut C,
    database: &DatabaseRuntime,
    rows: Vec<RequestRow>,
    postgres: bool,
) -> Result<Vec<RequestSummary>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    RequestToolSummary: FromSqlRow<Untyped, C::Backend>,
{
    let ids = rows.iter().map(|r| r.record.record_id).collect::<Vec<_>>();
    let positions = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect::<BTreeMap<_, _>>();
    if positions.len() != rows.len() {
        return Err(invalid("parent query multiplied requests"));
    }
    let mut totals = rows
        .iter()
        .map(RequestAccumulator::new)
        .collect::<Result<Vec<_>, _>>()?;
    super::tools::scan::<C, RequestToolSummary, _>(
        conn,
        database,
        &ids,
        super::rows::TOOL_COLUMNS,
        postgres,
        |tool| {
            let index = *positions
                .get(&tool.request_record_id)
                .ok_or_else(|| invalid("tool parent outside page"))?;
            totals[index].observe_tool(&rows[index], &tool)
        },
    )
    .await?;
    rows.into_iter()
        .zip(totals)
        .map(|(row, total)| total.finish(row))
        .collect()
}
impl RequestQueryRepository {
    pub async fn capture_boundary(
        database: &DatabaseRuntime,
    ) -> Result<Option<RequestCursor>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            async_db_execute!(connection as conn,no_models,{
                Ok(diesel_async::RunQueryDsl::get_result::<RequestCursor>(diesel::sql_query("SELECT received_at,record_id FROM request_record ORDER BY received_at DESC,record_id DESC LIMIT 1"), &mut **conn).await.optional()?)
            })
        })).await
    }
    pub async fn get_request(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestSummary, PersistenceError> {
        Self::summary(database, request_id, None)
            .await?
            .ok_or(PersistenceError::NotFound(None))
    }
    pub async fn get_user_request(
        database: &DatabaseRuntime,
        user_id: i64,
        request_id: String,
    ) -> Result<Option<RequestSummary>, PersistenceError> {
        if user_id <= 0 {
            return Err(parameter("invalid User owner"));
        }
        Self::summary(database, request_id, Some(user_id)).await
    }
    async fn summary(
        database: &DatabaseRuntime,
        request_id: String,
        user_id: Option<i64>,
    ) -> Result<Option<RequestSummary>, PersistenceError> {
        cyder_domain::request_evidence::RequestRecordId::parse(&request_id)
            .map_err(|_| parameter("invalid request UUID"))?;
        let budget = database.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            if postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await?;
                            }
                            QueryReadScope::check_current(&budget)?;
                            before_statement(conn).await?;
                            let mut p = Predicate::default();
                            let id = p.text(request_id);
                            p.clauses.push(format!("r.request_id={id}"));
                            if let Some(owner) = user_id {
                                let owner = p.number(owner);
                                p.clauses.push(format!("r.user_id={owner}"));
                            }
                            let sql = format!(
                                "SELECT {} {JOINS} WHERE {}",
                                super::rows::COLUMNS,
                                p.sql()
                            );
                            let row = diesel_async::RunQueryDsl::get_result::<RequestRow>(
                                statement!(sql, p.values, postgres),
                                &mut *conn,
                            )
                            .await
                            .optional()?;
                            let Some(row) = row else {
                                return Ok(None);
                            };
                            Ok(summaries(conn, &budget, vec![row], postgres).await?.pop())
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn list_numbered(
        database: &DatabaseRuntime,
        filters: RequestFilters,
        snapshot_at: i64,
        page: i64,
        page_size: i64,
    ) -> Result<RequestNumberedPage, PersistenceError> {
        let offset = page
            .checked_sub(1)
            .filter(|_| page > 0)
            .and_then(|n| n.checked_mul(page_size))
            .filter(|_| page_size > 0)
            .ok_or_else(|| parameter("invalid page offset"))?;
        let result = Self::page(
            database,
            filters,
            snapshot_at,
            None,
            None,
            Some(offset),
            page_size,
        )
        .await?;
        Ok(RequestNumberedPage {
            items: result.items,
            total: result.total,
            page,
            page_size,
            snapshot_at,
        })
    }
    pub async fn list_cursor(
        database: &DatabaseRuntime,
        filters: RequestFilters,
        snapshot_at: i64,
        after: Option<RequestCursor>,
        cutoff: Option<RequestCursor>,
        limit: i64,
    ) -> Result<RequestPage, PersistenceError> {
        Self::page(database, filters, snapshot_at, after, cutoff, None, limit).await
    }
    async fn page(
        database: &DatabaseRuntime,
        filters: RequestFilters,
        snapshot_at: i64,
        after: Option<RequestCursor>,
        cutoff: Option<RequestCursor>,
        offset: Option<i64>,
        limit: i64,
    ) -> Result<RequestPage, PersistenceError> {
        let overfetch = offset.is_none();
        let offset = offset.unwrap_or(0);
        if !(1..=100).contains(&limit)
            || offset < 0
            || after.is_some_and(|c| {
                c.record_id <= 0 || c.received_at < 0 || c.received_at > snapshot_at
            })
        {
            return Err(parameter("invalid request page"));
        }
        let mut p = filters.predicate(snapshot_at)?;
        if let Some(cutoff) = cutoff {
            if cutoff.received_at < 0 || cutoff.record_id <= 0 || cutoff.received_at > snapshot_at {
                return Err(parameter("invalid request boundary"));
            }
            let at = p.number(cutoff.received_at);
            let id = p.number(cutoff.record_id);
            p.clauses.push(format!(
                "(r.received_at<{at} OR (r.received_at={at} AND r.record_id<={id}))"
            ));
        }
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move|conn|{
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await?;}
                    QueryReadScope::check_current(&budget)?;before_statement(conn).await?;
                    let count=format!("SELECT COUNT(*) AS total {JOINS} WHERE {}",p.sql());
                    let total=diesel_async::RunQueryDsl::get_result::<CountRow>(statement!(count,p.values.clone(),postgres),&mut *conn).await?.total;
                    QueryReadScope::check_current(&budget)?;before_statement(conn).await?;
                    let mut p=p;
                    if let Some(after)=after {let at=p.number(after.received_at);let id=p.number(after.record_id);p.clauses.push(format!("(r.received_at<{at} OR (r.received_at={at} AND r.record_id<{id}))"));}
                    let where_sql=p.sql();let bound_limit=p.number(limit+i64::from(overfetch));let bound_offset=p.number(offset);
                    let sql=format!("SELECT {} {JOINS} WHERE {where_sql} {ORDER} LIMIT {bound_limit} OFFSET {bound_offset}",super::rows::COLUMNS);
                    let mut rows=diesel_async::RunQueryDsl::load::<RequestRow>(statement!(sql,p.values,postgres),&mut *conn).await?;
                    let has_next=rows.len()>limit as usize;rows.truncate(limit as usize);
                    let next=has_next.then(||rows.last()).flatten().map(|r|RequestCursor{received_at:r.record.received_at,record_id:r.record.record_id});
                    let items=summaries(conn,&budget,rows,postgres).await?;
                    Ok(RequestPage{items,total,next,snapshot_at})
                }).await
            })
        })).await
    }
}
