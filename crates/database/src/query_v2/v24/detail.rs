//! Detail bodies are bounded and parsed independently of diagnostics and Artifacts.
use super::{
    filter::Predicate,
    page::{JOINS, statement},
    projection::RequestAccumulatorV24,
    rows::RequestRowV24,
    *,
};
use crate::runtime::{
    DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    query_read::{QueryReadScope, before_statement},
};
use cyder_domain::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::v24::*,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use diesel_async::AsyncConnection;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestToolDetailV24 {
    #[serde(flatten)]
    pub summary: RequestToolSummaryV24,
    pub detail: ToolDetailV24,
    pub billing: ToolBillingV24,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestDetailV24 {
    #[serde(flatten)]
    pub summary: RequestSummaryV24,
    pub detail: DetailV22,
    pub billing: BillingV24,
    pub tools: Vec<RequestToolDetailV24>,
    #[serde(skip)]
    pub history: HistoricalRequestContextV24,
}
#[derive(QueryableByName)]
struct DetailRow {
    #[diesel(embed)]
    facts: RequestRowV24,
    #[diesel(sql_type=Text)]
    detail_json: String,
    #[diesel(sql_type=Text)]
    billing_json: String,
}
#[derive(QueryableByName)]
struct ToolDetailRow {
    #[diesel(embed)]
    facts: RequestToolSummaryV24,
    #[diesel(sql_type=Text)]
    detail_json: String,
    #[diesel(sql_type=Text)]
    billing_json: String,
}
impl super::tools::ToolRowKey for ToolDetailRow {
    fn key(&self) -> (i64, i32) {
        (self.facts.request_record_id, self.facts.tool_ordinal)
    }
}
#[derive(QueryableByName)]
struct SizeRow {
    #[diesel(sql_type=BigInt)]
    bytes: i64,
}
fn decode(raw: &str) -> Result<Value, PersistenceError> {
    CanonicalJsonCodec::try_new(MAX_TERMINAL_V24_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .unwrap()
        .decode(raw.as_bytes())
        .map_err(|_| invalid("invalid closed detail JSON"))
}
fn tool_value(row: &ToolDetailRow) -> Result<Value, PersistenceError> {
    let mut value = serde_json::to_value(&row.facts).map_err(|_| invalid("tool encoding"))?;
    value
        .as_object_mut()
        .unwrap()
        .retain(|key, _| super::rows::TOOL_FIELDS.contains(&key.as_str()));
    value["detail_json"] = decode(&row.detail_json)?;
    value["billing_json"] = decode(&row.billing_json)?;
    Ok(value)
}
impl RequestQueryRepositoryV24 {
    pub async fn get_detail(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestDetailV24, PersistenceError> {
        Self::detail(database, request_id, None)
            .await?
            .ok_or(PersistenceError::NotFound(None))
    }
    pub async fn get_user_detail(
        database: &DatabaseRuntime,
        user_id: i64,
        request_id: String,
    ) -> Result<Option<RequestDetailV24>, PersistenceError> {
        if user_id <= 0 {
            return Err(parameter("invalid User owner"));
        }
        Self::detail(database, request_id, Some(user_id)).await
    }
    async fn detail(
        database: &DatabaseRuntime,
        request_id: String,
        user_id: Option<i64>,
    ) -> Result<Option<RequestDetailV24>, PersistenceError> {
        cyder_domain::request_evidence::RequestRecordId::parse(&request_id)
            .map_err(|_| parameter("invalid request UUID"))?;
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move|conn|{
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let mut p=Predicate::default();let id=p.text(request_id);p.clauses.push(format!("r.request_id={id}"));
                    if let Some(owner)=user_id {let owner=p.number(owner);p.clauses.push(format!("r.user_id={owner}"));}
                    // Only this one-parent detail path inspects body lengths. Lists and statistics never do.
                    let len=|column:&str|if postgres{format!("octet_length({column})")}else{format!("length(CAST({column} AS BLOB))")};
                    // Keys, punctuation and minimum scalar widths also bound
                    // the number of tiny-body tools retained by this detail.
                    // This is a lower bound, so it cannot reject a valid native
                    // terminal that fits the canonical byte limit.
                    let tool_floor=super::rows::TOOL_FIELDS.iter().map(|key|key.len()+5).sum::<usize>()+"detail_json".len()+"billing_json".len()+10-1;
                    let size_sql=format!("SELECT CAST({}+{}+COALESCE((SELECT SUM({}+{}+COALESCE({},0)+{tool_floor}) FROM request_record_tool t WHERE t.request_record_id=r.record_id),0) AS BIGINT) AS bytes {JOINS} WHERE {}",len("d.detail_json"),len("d.billing_json"),len("t.detail_json"),len("t.billing_json"),len("t.upstream_reported_model"),p.sql());
                    QueryReadScope::check_current(&budget)?;before_statement(conn).await?;
                    let size=diesel_async::RunQueryDsl::get_result::<SizeRow>(statement!(size_sql,p.values.clone(),postgres),&mut *conn).await.optional()?;
                    let Some(size)=size else{return Ok(None)};
                    if size.bytes<0 || size.bytes as u64>MAX_TERMINAL_V24_BYTES as u64 {return Err(invalid("detail exceeds byte bound"));}
                    QueryReadScope::check_current(&budget)?;before_statement(conn).await?;
                    let sql=format!("SELECT {},d.detail_json,d.billing_json {JOINS} WHERE {}",super::rows::COLUMNS,p.sql());
                    let row=diesel_async::RunQueryDsl::get_result::<DetailRow>(statement!(sql,p.values,postgres),&mut *conn).await?;
                    let mut totals=RequestAccumulatorV24::new(&row.facts)?;
                    let mut tools=Vec::new();let mut values=Vec::new();
                    let columns=format!("{},t.detail_json,t.billing_json",super::rows::TOOL_COLUMNS);
                    super::tools::scan::<_,ToolDetailRow,_>(conn,&budget,&[row.facts.record.record_id],&columns,postgres,|tool|{
                        totals.observe_tool(&row.facts,&tool.facts)?;
                        values.push(tool_value(&tool)?);
                        tools.push(tool.facts);
                        Ok(())
                    }).await?;
                    let root=serde_json::to_value(&row.facts.record).map_err(|_|invalid("root encoding"))?;
                    let mut data=serde_json::to_value(&row.facts.data).map_err(|_|invalid("data encoding"))?;
                    data["request_record_id"]=root["record_id"].clone();
                    data["detail_json"]=decode(&row.detail_json)?;data["billing_json"]=decode(&row.billing_json)?;
                    data["diagnostic_json"]=Value::Null;
                    let raw=serde_json::to_vec(&serde_json::json!({"record":root,"data":data,"tools":values,"artifacts":[]})).map_err(|_|invalid("terminal encoding"))?;
                    let facts=TerminalRecordV24::decode(&raw).map_err(|_|invalid("inconsistent V24 request detail"))?.into_input();
                    let summary=totals.finish(row.facts)?;
                    let tools=tools.into_iter().zip(facts.tools).map(|(summary,t)|RequestToolDetailV24{summary,detail:t.detail_json,billing:t.billing_json}).collect();
                    let mut detail=RequestDetailV24{summary,detail:facts.data.detail_json,billing:facts.data.billing_json,tools,history:Default::default()};
                    detail.history=super::context::load(conn,&detail,&budget,postgres).await?;
                    Ok(Some(detail))
                }).await
            })
        })).await
    }
}
