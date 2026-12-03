//! Model IDs/labels come from retained requests; Key options cover the User's
//! complete credential history, independent of the selected statistics range.

use crate::statistics::StatisticsSelfOptionKind;

fn search_pattern(search: &str) -> String {
    let mut value = String::with_capacity(search.len() + 2);
    value.push('%');
    for character in search.to_lowercase().chars() {
        if matches!(character, '!' | '%' | '_') {
            value.push('!');
        }
        value.push(character);
    }
    value.push('%');
    value
}

fn options_cte(kind: StatisticsSelfOptionKind) -> String {
    if kind == StatisticsSelfOptionKind::ApiKey {
        return r#"WITH params AS (SELECT CAST($1 AS BIGINT) AS user_id,CAST($2 AS BIGINT) AS from_ms,CAST($3 AS BIGINT) AS to_ms,CAST($4 AS TEXT) AS search),
 named AS (SELECT a.id,a.name FROM params p CROSS JOIN api_key a WHERE a.user_id=p.user_id AND LOWER(a.name) LIKE p.search ESCAPE '!')"#.to_owned();
    }
    let (identity, label, extra, partition) = match kind {
        StatisticsSelfOptionKind::Physical => (
            "r.model_id",
            "CASE WHEN pr.name IS NULL THEN mv.public_name ELSE pr.name || '/' || mv.public_name END",
            "JOIN model_version mv ON mv.id=r.model_version_id AND mv.model_id=r.model_id LEFT JOIN provider pr ON pr.id=r.provider_id",
            "id",
        ),
        StatisticsSelfOptionKind::Logical => (
            "r.logical_model_id",
            "lv.public_name",
            "JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id",
            "id",
        ),
        StatisticsSelfOptionKind::ApiKey => ("r.api_key_id", "a.name", "", "id"),
        StatisticsSelfOptionKind::Operation => ("CAST(0 AS BIGINT)", "r.operation", "", "name"),
    };
    let logical = if kind == StatisticsSelfOptionKind::Logical {
        "AND r.logical_model_id IS NOT NULL"
    } else {
        ""
    };
    format!(
        r#"WITH params AS (SELECT CAST($1 AS BIGINT) AS user_id,CAST($2 AS BIGINT) AS from_ms,CAST($3 AS BIGINT) AS to_ms,CAST($4 AS TEXT) AS search),
 candidates AS (SELECT {identity} AS id,{label} AS name,r.received_at,r.record_id
 FROM params p CROSS JOIN request_record r
 JOIN api_key a ON a.id=r.api_key_id AND a.user_id=r.user_id
 {extra} WHERE r.user_id=p.user_id AND r.request_source='STANDARD' AND r.received_at>=p.from_ms AND r.received_at<p.to_ms {logical}),
 ordered AS (SELECT id,name,ROW_NUMBER() OVER(PARTITION BY {partition} ORDER BY received_at DESC,record_id DESC) AS label_order FROM candidates),
 named AS (SELECT id,name FROM ordered CROSS JOIN params p WHERE label_order=1 AND LOWER(name) LIKE p.search ESCAPE '!')"#
    )
}

use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        StatisticsRepository, StatisticsSelfHistoryOption, StatisticsSelfHistoryOptionsPage,
        StatisticsSelfHistoryOptionsQuery, StatisticsSelfOptionIdentity,
    },
};
use cyder_domain::enums::RequestOperation;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use diesel_async::AsyncConnection;
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type=BigInt)]
    total: i64,
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    name: String,
}
macro_rules! bind {
    ($sql:expr,$q:expr,$search:expr) => {
        diesel::sql_query($sql)
            .bind::<BigInt, _>($q.user_id)
            .bind::<BigInt, _>($q.from_ms)
            .bind::<BigInt, _>($q.to_ms)
            .bind::<Text, _>($search)
    };
}
impl StatisticsRepository {
    pub async fn personal_facts_history_options(
        database: &DatabaseRuntime,
        query: StatisticsSelfHistoryOptionsQuery,
    ) -> Result<StatisticsSelfHistoryOptionsPage, PersistenceError> {
        query.validate()?;
        let budget = database.clone();
        let cte = options_cte(query.kind);
        let search = search_pattern(&query.search);
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move {
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models, {
                conn.transaction::<_,PersistenceError,_>(async move|conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await.map_err(PersistenceError::from)?;}
                    let total=diesel_async::RunQueryDsl::get_result::<Count>(bind!(format!("{cte} SELECT CAST(COUNT(*) AS BIGINT) AS total FROM named"),query,&search),&mut *conn).await.map_err(PersistenceError::from)?.total;
                    crate::runtime::query_read::QueryReadScope::check_current(&budget)?;crate::runtime::query_read::before_statement(conn).await?;
                    let rows=diesel_async::RunQueryDsl::load::<Row>(bind!(format!("{cte} SELECT id,name FROM named ORDER BY id,name LIMIT $5 OFFSET $6"),query,&search).bind::<BigInt,_>(query.page.limit).bind::<BigInt,_>(query.page.offset),&mut *conn).await.map_err(PersistenceError::from)?;
                    let items=rows.into_iter().map(|row|Ok(StatisticsSelfHistoryOption {identity:match query.kind {
                        StatisticsSelfOptionKind::Physical=>StatisticsSelfOptionIdentity::Physical(row.id),StatisticsSelfOptionKind::Logical=>StatisticsSelfOptionIdentity::Logical(row.id),StatisticsSelfOptionKind::ApiKey=>StatisticsSelfOptionIdentity::ApiKey(row.id),StatisticsSelfOptionKind::Operation=>StatisticsSelfOptionIdentity::Operation(RequestOperation::ALL.into_iter().find(|op|op.as_str()==row.name).ok_or_else(||super::integrity("invalid personal historical operation"))?),
                    },name:row.name})).collect::<Result<Vec<_>,PersistenceError>>()?;
                    Ok(StatisticsSelfHistoryOptionsPage {items,total,page:query.page})
                }).await
            })
        })).await
    }
}
