//! Detail bodies are bounded and parsed independently of diagnostics and Artifacts.
use super::{
    filter::Predicate,
    page::{JOINS, statement},
    projection::RequestAccumulator,
    rows::RequestRow,
    *,
};
use crate::runtime::{
    DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    query_read::{QueryReadScope, before_statement},
};
use cyder_domain::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::facts::*,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::AsyncConnection;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestToolDetailView {
    #[serde(flatten)]
    pub summary: RequestToolSummary,
    pub detail: ToolDetail,
    pub billing: ToolBilling,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestFxFact {
    pub fx_rate_fact_id: String,
    pub rate_numerator: String,
    pub rate_denominator: String,
    pub source: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestDetailView {
    #[serde(flatten)]
    pub summary: RequestSummary,
    pub detail: RequestDetail,
    pub billing: Billing,
    pub tools: Vec<RequestToolDetailView>,
    pub fx_facts: Vec<RequestFxFact>,
    #[serde(skip)]
    pub history: HistoricalRequestContext,
}
#[derive(QueryableByName)]
struct DetailRow {
    #[diesel(embed)]
    facts: RequestRow,
    #[diesel(sql_type=Text)]
    detail_json: String,
    #[diesel(sql_type=Text)]
    billing_json: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    rate_card_version_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pricing_adjustment_id: Option<i64>,
}
#[derive(QueryableByName)]
struct ToolDetailRow {
    #[diesel(embed)]
    facts: RequestToolSummary,
    #[diesel(sql_type=Text)]
    detail_json: String,
    #[diesel(sql_type=Text)]
    billing_json: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    rate_card_version_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pricing_adjustment_id: Option<i64>,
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
    CanonicalJsonCodec::try_new(MAX_TERMINAL_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .unwrap()
        .decode(raw.as_bytes())
        .map_err(|_| invalid("invalid closed detail JSON"))
}
fn references(
    card: Option<i64>,
    adjustment: Option<i64>,
) -> Result<BillingReferences, PersistenceError> {
    Ok(BillingReferences {
        rate_card_version_id: card
            .map(FactId::try_new)
            .transpose()
            .map_err(|_| invalid("invalid rate card identity"))?,
        pricing_adjustment_id: adjustment
            .map(FactId::try_new)
            .transpose()
            .map_err(|_| invalid("invalid adjustment identity"))?,
    })
}
fn tool_value(row: &ToolDetailRow) -> Result<Value, PersistenceError> {
    let mut value = serde_json::to_value(&row.facts).map_err(|_| invalid("tool encoding"))?;
    value
        .as_object_mut()
        .unwrap()
        .retain(|key, _| super::rows::TOOL_FIELDS.contains(&key.as_str()));
    value["detail_json"] = decode(&row.detail_json)?;
    let ordinary = references(row.rate_card_version_id, row.pricing_adjustment_id)?;
    let billing = StoredToolBillingBody::decode(row.billing_json.as_bytes())
        .and_then(|body| body.assemble(ordinary))
        .map_err(|_| invalid("invalid closed tool billing"))?;
    value["billing_json"] =
        serde_json::to_value(billing).map_err(|_| invalid("tool billing encoding"))?;
    Ok(value)
}
impl RequestQueryRepository {
    pub async fn get_detail(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestDetailView, PersistenceError> {
        Self::detail(database, request_id, None)
            .await?
            .ok_or(PersistenceError::NotFound(None))
    }
    pub async fn get_user_detail(
        database: &DatabaseRuntime,
        user_id: i64,
        request_id: String,
    ) -> Result<Option<RequestDetailView>, PersistenceError> {
        if user_id <= 0 {
            return Err(parameter("invalid User owner"));
        }
        Self::detail(database, request_id, Some(user_id)).await
    }
    async fn detail(
        database: &DatabaseRuntime,
        request_id: String,
        user_id: Option<i64>,
    ) -> Result<Option<RequestDetailView>, PersistenceError> {
        cyder_domain::request_evidence::RequestRecordId::parse(&request_id)
            .map_err(|_| parameter("invalid request UUID"))?;
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move|conn|{
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let mut p=Predicate::default();let id=p.text(request_id);p.clauses.push(format!("r.request_id={id}"));
                    if let Some(owner)=user_id {p.restrict_personal(owner)?;}
                    // Only this one-parent detail path inspects body lengths. Lists and statistics never do.
                    let len=|column:&str|if postgres{format!("octet_length({column})")}else{format!("length(CAST({column} AS BLOB))")};
                    // Keys, punctuation and minimum scalar widths also bound
                    // the number of tiny-body tools retained by this detail.
                    // This is a lower bound, so it cannot reject a valid native
                    // terminal that fits the canonical byte limit.
                    let tool_floor=super::rows::TOOL_FIELDS.iter().map(|key|key.len()+5).sum::<usize>()+"detail_json".len()+"billing_json".len()+10-1;
                    // Every saved reference adds a quoted ID and key to the assembled billing body.
                    let reference_bytes=|owner:&str|["rate_card_version_id","pricing_adjustment_id"].map(|key|format!("CASE WHEN {owner}.{key} IS NULL THEN 0 ELSE {}+{} END",len(&format!("CAST({owner}.{key} AS TEXT)")),key.len()+6)).join("+");
                    let size_sql=format!("SELECT CAST({}+{}+({})+COALESCE((SELECT SUM({}+{}+({})+COALESCE({},0)+{tool_floor}) FROM request_record_tool t WHERE t.request_record_id=r.record_id),0) AS BIGINT) AS bytes {JOINS} WHERE {}",len("d.detail_json"),len("d.billing_json"),reference_bytes("d"),len("t.detail_json"),len("t.billing_json"),reference_bytes("t"),len("t.upstream_reported_model"),p.sql());
                    QueryReadScope::check_current(&budget)?;before_statement(conn).await?;
                    let size=diesel_async::RunQueryDsl::get_result::<SizeRow>(statement!(size_sql,p.values.clone(),postgres),&mut *conn).await.optional()?;
                    let Some(size)=size else{return Ok(None)};
                    if size.bytes<0 || size.bytes as u64>MAX_TERMINAL_BYTES as u64 {return Err(invalid("detail exceeds byte bound"));}
                    QueryReadScope::check_current(&budget)?;before_statement(conn).await?;
                    let sql=format!("SELECT {},d.detail_json,d.billing_json,d.rate_card_version_id,d.pricing_adjustment_id {JOINS} WHERE {}",super::rows::COLUMNS,p.sql());
                    let row=diesel_async::RunQueryDsl::get_result::<DetailRow>(statement!(sql,p.values,postgres),&mut *conn).await?;
                    let mut totals=RequestAccumulator::new(&row.facts)?;
                    let mut tools=Vec::new();let mut values=Vec::new();
                    let columns=format!("{},t.detail_json,t.billing_json,t.rate_card_version_id,t.pricing_adjustment_id",super::rows::TOOL_COLUMNS);
                    super::tools::scan::<_,ToolDetailRow,_>(conn,&budget,&[row.facts.record.record_id],&columns,postgres,|tool|{
                        totals.observe_tool(&row.facts,&tool.facts)?;
                        values.push(tool_value(&tool)?);
                        tools.push(tool.facts);
                        Ok(())
                    }).await?;
                    let root=serde_json::to_value(&row.facts.record).map_err(|_|invalid("root encoding"))?;
                    let mut data=serde_json::to_value(&row.facts.data).map_err(|_|invalid("data encoding"))?;
                    data["request_record_id"]=root["record_id"].clone();
                    data["detail_json"]=decode(&row.detail_json)?;
                    let billing = StoredBillingBody::decode(row.billing_json.as_bytes())
                        .map_err(|_|invalid("invalid closed primary billing"))?
                        .assemble(references(row.rate_card_version_id,row.pricing_adjustment_id)?)
                        .map_err(|_|invalid("invalid primary billing references"))?;
                    data["billing_json"]=serde_json::to_value(billing).map_err(|_|invalid("primary billing encoding"))?;
                    data["diagnostic_json"]=Value::Null;
                    let raw=serde_json::to_vec(&serde_json::json!({"record":root,"data":data,"tools":values,"artifacts":[]})).map_err(|_|invalid("terminal encoding"))?;
                    let facts=TerminalRecord::decode(&raw).map_err(|_|invalid("inconsistent request detail"))?.into_input();
                    let summary=totals.finish(row.facts)?;
                    let tools=tools.into_iter().zip(facts.tools).map(|(summary,t)|RequestToolDetailView{summary,detail:t.detail_json,billing:t.billing_json}).collect();
                    let mut detail=RequestDetailView{summary,detail:facts.data.detail_json,billing:facts.data.billing_json,tools,fx_facts:Vec::new(),history:Default::default()};
                    detail.history=super::context::load(conn,&detail,&budget,postgres).await?;
                    detail.fx_facts = detail.history.fx.iter().map(|fact| {
                        let candidate = fact.candidate();
                        RequestFxFact {
                            fx_rate_fact_id: fact.id().to_string(),
                            rate_numerator: candidate.ratio().numerator().to_string(),
                            rate_denominator: candidate.ratio().denominator().to_string(),
                            source: candidate.source().as_str(),
                        }
                    }).collect();
                    Ok(Some(detail))
                }).await
            })
        })).await
    }
}
