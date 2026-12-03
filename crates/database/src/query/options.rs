use super::filter::Bind;
use super::page::{CountRow, statement};
use super::*;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, QueryableByName)]
pub struct RequestFilterOption {
    #[diesel(sql_type=Text)]
    pub kind: String,
    #[diesel(sql_type=BigInt)]
    #[serde(serialize_with = "super::rows::exact")]
    pub id: i64,
    #[diesel(sql_type=Text)]
    pub name: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub provider_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub provider_name: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestFilterOptions {
    pub items: Vec<RequestFilterOption>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}
impl RequestQueryRepository {
    pub async fn user_filter_options(
        database: &DatabaseRuntime,
        user_id: i64,
        search: String,
        limit: i64,
        offset: i64,
    ) -> Result<RequestFilterOptions, PersistenceError> {
        if user_id <= 0 || !(1..=100).contains(&limit) || offset < 0 || search.len() > 100 {
            return Err(parameter("invalid User record option query"));
        }
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction::<_,PersistenceError,_>(async move|conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    // Saved versions keep retained names available after today's access changes.
                    const OPTIONS:&str="WITH options AS (
                        SELECT 'PHYSICAL' AS kind,r.model_id AS id,mv.public_name AS name,p.id AS provider_id,p.name AS provider_name
                        FROM request_record r JOIN model_version mv ON mv.id=r.model_version_id AND mv.model_id=r.model_id AND mv.provider_id=r.provider_id
                        JOIN provider p ON p.id=r.provider_id
                        WHERE r.user_id=$1 AND r.request_source='STANDARD'
                          AND (LOWER(mv.public_name) LIKE '%' || LOWER($2) || '%' OR LOWER(p.name) LIKE '%' || LOWER($2) || '%')
                        GROUP BY r.model_id,mv.public_name,p.id,p.name
                        UNION ALL
                        SELECT 'LOGICAL' AS kind,r.logical_model_id AS id,lv.public_name AS name,CAST(NULL AS BIGINT) AS provider_id,NULL AS provider_name
                        FROM request_record r JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id
                        WHERE r.user_id=$1 AND r.request_source='STANDARD' AND LOWER(lv.public_name) LIKE '%' || LOWER($2) || '%'
                        GROUP BY r.logical_model_id,lv.public_name
                    )";
                    crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let values=vec![Bind::Number(user_id),Bind::Text(search)];
                    let count=format!("{OPTIONS} SELECT COUNT(*) AS total FROM options");
                    let total=diesel_async::RunQueryDsl::get_result::<CountRow>(statement!(count,values.clone(),postgres),&mut *conn).await?.total;
                    crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let mut values=values;values.extend([Bind::Number(limit),Bind::Number(offset)]);
                    let sql=format!("{OPTIONS} SELECT kind,id,name,provider_id,provider_name FROM options ORDER BY LOWER(name),kind,id LIMIT $3 OFFSET $4");
                    let items=diesel_async::RunQueryDsl::load::<RequestFilterOption>(statement!(sql,values,postgres),&mut *conn).await?;
                    Ok(RequestFilterOptions{items,total,limit,offset})
                }).await
            })
        })).await
    }
}
