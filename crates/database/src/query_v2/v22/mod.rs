//! Native request reads. One root owns its ordinary data, optional tool and
//! separately requested detail. No retired Usage/Cost/Settlement tables are read.
mod context;
mod diagnostics;
pub(crate) mod filter;
#[cfg(test)]
mod filter_tests;
mod options;
mod rows;
pub use context::{HistoricalOwnerV22, HistoricalRequestContextV22};
pub use diagnostics::{
    DiagnosticAvailability, DiagnosticEventView, DiagnosticParametersView, DiagnosticReadReason,
    DiagnosticSideView, RequestDiagnosticFacts, RequestTransformDiagnostics,
};
pub use filter::RequestFiltersV22;
pub use options::{RequestFilterOptionV22, RequestFilterOptionsV22};
pub use rows::*;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
    statistics::facts::statement::Statement,
};
use cyder_domain::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::{
        v22::*,
        v23::{RequestSourceV23, TerminalRecordV23, TransformStatusV23},
    },
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use filter::{Bind, Predicate};
use serde::Serialize;

fn invalid(reason: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("invalid native request read: {reason}")))
}
fn parameter(reason: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(reason.into()))
}

// Credential generations and immutable Model/Logical Model versions are joined
// by the saved IDs and their owners. No current version can replace a missing
// historical association. The scalar display joins cannot multiply root rows.
pub(crate) const JOINS: &str = "FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id LEFT JOIN request_record_tool t ON t.request_record_id=r.record_id LEFT JOIN model_version tmv ON tmv.id=t.tool_model_version_id LEFT JOIN users u ON u.id=r.user_id LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id LEFT JOIN api_key_credential kc ON kc.id=r.api_key_credential_id AND kc.api_key_id=r.api_key_id LEFT JOIN provider p ON p.id=r.provider_id LEFT JOIN provider_version pv ON pv.id=r.provider_version_id AND pv.provider_id=r.provider_id LEFT JOIN provider_credential pc ON pc.id=r.provider_credential_id AND pc.provider_id=r.provider_id LEFT JOIN model_version mv ON mv.id=r.model_version_id AND mv.model_id=r.model_id AND mv.provider_id=r.provider_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id LEFT JOIN credit_transaction ct ON ct.request_record_id=r.record_id AND ct.kind='COST_DEBIT' LEFT JOIN credit_account ca ON ca.user_id=r.user_id";
pub(crate) const SUMMARY_COLUMNS: &str = rows::COLUMNS;
const ORDER: &str = "ORDER BY r.received_at DESC,r.record_id DESC";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, QueryableByName)]
pub struct RequestCursorV22 {
    #[diesel(sql_type=BigInt)]
    pub received_at: i64,
    #[diesel(sql_type=BigInt)]
    pub record_id: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestPageV22 {
    pub items: Vec<RequestSummaryV22>,
    pub total: i64,
    pub next: Option<RequestCursorV22>,
    pub snapshot_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestNumberedPageV22 {
    pub items: Vec<RequestSummaryV22>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub snapshot_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestDetailV22 {
    #[serde(flatten)]
    pub summary: RequestSummaryV22,
    pub detail: DetailV22,
    pub billing: BillingV22,
    #[serde(skip)]
    pub history: HistoricalRequestContextV22,
}
#[derive(QueryableByName)]
struct DetailRow {
    #[diesel(embed)]
    summary: RequestSummaryV22,
    #[diesel(sql_type=Text)]
    detail_json: String,
    #[diesel(sql_type=Text)]
    billing_json: String,
}
#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    total: i64,
}

pub(crate) fn check_summary(row: &RequestSummaryV22) -> Result<(), PersistenceError> {
    check_summary_parts(
        &row.data,
        &row.tool,
        &row.integrity,
        row.record.user_id,
        &row.record.request_source,
        (row.record.model_version_id.is_some() && row.display.physical_model_name.is_none())
            || (row.record.logical_model_version_id.is_some()
                && row.display.logical_model_name.is_none())
            || (row.record.provider_version_id.is_some() && row.display.channel_type.is_none())
            || (row.record.provider_credential_id.is_some()
                && row.display.provider_credential_mask.is_none()),
        row.display.tool_model_id.is_some(),
    )
}

/// Shared invariants for the full record view and the narrower statistics read.
pub(crate) fn check_summary_parts(
    data: &RequestDataSummaryV22,
    tool: &RequestToolSummaryV22,
    integrity: &RequestIntegrityV22,
    user_id: i64,
    request_source: &str,
    missing_history: bool,
    tool_model_known: bool,
) -> Result<(), PersistenceError> {
    if !matches!(data.record_format_version, 22 | 23) {
        return Err(invalid("unsupported record format"));
    }
    serde_json::from_value::<RequestSourceV23>(serde_json::Value::String(
        request_source.to_owned(),
    ))
    .map_err(|_| invalid("unsupported request source"))?;
    for status in [
        &data.request_transform_status,
        &data.response_transform_status,
    ] {
        serde_json::from_value::<TransformStatusV23>(serde_json::Value::String(status.clone()))
            .map_err(|_| invalid("unsupported transform status"))?;
    }
    let debit = data.wallet_amount_picos;
    if debit < 0
        || (debit == 0 && integrity.debit_amount_picos.is_some())
        || (debit > 0
            && (data.wallet_currency_code.is_none()
                || debit.checked_neg() != integrity.debit_amount_picos
                || integrity.debit_user_id != Some(user_id)))
        || data
            .wallet_currency_code
            .as_ref()
            .is_some_and(|currency| Some(currency) != integrity.account_currency.as_ref())
    {
        return Err(invalid(
            "wallet summary does not match its actual User ledger",
        ));
    }
    if missing_history || (tool.tool_model_version_id.is_some() && !tool_model_known) {
        return Err(invalid("missing historical identity association"));
    }
    let has_tool = tool.tool_model_version_id.is_some();
    if has_tool != tool.tool_pricing_issue_flags.is_some()
        || has_tool != tool.primary_pricing_status.is_some()
        || has_tool != tool.tool_pricing_status.is_some()
        || has_tool != tool.primary_cost_status.is_some()
        || has_tool != tool.tool_cost_status.is_some()
        || has_tool != tool.primary_wallet_settlement_status.is_some()
        || has_tool != tool.tool_wallet_settlement_status.is_some()
    {
        return Err(invalid("inconsistent optional tool summary"));
    }
    Ok(())
}
impl DetailRow {
    fn decode(self) -> Result<RequestDetailV22, PersistenceError> {
        check_summary(&self.summary)?;
        if self
            .detail_json
            .len()
            .checked_add(self.billing_json.len())
            .is_none_or(|n| n > MAX_TERMINAL_V22_BYTES)
        {
            return Err(invalid("detail exceeds byte bound"));
        }
        let codec =
            CanonicalJsonCodec::try_new(MAX_TERMINAL_V22_BYTES, MAX_CANONICAL_JSON_DEPTH).unwrap();
        let detail = codec
            .decode(self.detail_json.as_bytes())
            .map_err(|_| invalid("invalid closed detail JSON"))?;
        let billing = codec
            .decode(self.billing_json.as_bytes())
            .map_err(|_| invalid("invalid closed billing JSON"))?;
        let mut root =
            serde_json::to_value(&self.summary.record).map_err(|_| invalid("root encoding"))?;
        let mut data =
            serde_json::to_value(&self.summary.data).map_err(|_| invalid("data encoding"))?;
        data["request_record_id"] = root["record_id"].clone();
        data["detail_json"] = detail;
        data["billing_json"] = billing;
        let tool = if self.summary.tool.tool_model_version_id.is_some() {
            let mut value =
                serde_json::to_value(&self.summary.tool).map_err(|_| invalid("tool encoding"))?;
            value["request_record_id"] = root["record_id"].clone();
            value
        } else {
            serde_json::Value::Null
        };
        let format = self.summary.data.record_format_version;
        if format == 22 {
            // Saved V22 keeps its original JSON and validation contract. The
            // migrated root offset is projected back solely for that decoder.
            let sent = root
                .as_object_mut()
                .expect("encoded root object")
                .remove("upstream_request_sent_after_ms")
                .expect("saved send column");
            root.as_object_mut()
                .expect("encoded root object")
                .remove("request_source");
            data["upstream_request_sent_after_ms"] = sent;
            for field in ["request_transform_status", "response_transform_status"] {
                data.as_object_mut()
                    .expect("encoded data object")
                    .remove(field);
            }
        }
        let raw = serde_json::to_vec(
            &serde_json::json!({"record":root,"data":data,"tool":tool,"artifacts":[]}),
        )
        .map_err(|_| invalid("terminal encoding"))?;
        // This base detail reads the two shared bodies and ordinary columns.
        // Diagnostic JSON and Artifact bodies keep their independent read paths.
        let (detail, billing) = if format == 22 {
            let facts = TerminalRecordV22::decode(&raw)
                .map_err(|_| invalid("inconsistent V22 request detail"))?
                .into_input();
            (facts.data.detail_json, facts.data.billing_json)
        } else {
            let facts = TerminalRecordV23::decode(&raw)
                .map_err(|_| invalid("inconsistent V23 request detail"))?
                .into_input();
            (facts.data.detail_json, facts.data.billing_json)
        };
        Ok(RequestDetailV22 {
            summary: self.summary,
            detail,
            billing,
            history: HistoricalRequestContextV22::default(),
        })
    }
}

macro_rules! statement {
    ($sql:expr,$values:expr,$postgres:expr)=>{{
        let sql:String=$sql;
        let mut statement=Statement::new(if $postgres {sql}else{sql.replace('$',"?")}).uncached();
        for value in $values {statement=match value {Bind::Number(value)=>statement.bind::<BigInt,_>(value),Bind::OptionalNumber(value)=>statement.bind::<Nullable<BigInt>,_>(value),Bind::Text(value)=>statement.bind::<Text,_>(value)};}
        statement
    }};
}
pub(super) use statement;
pub struct RequestQueryRepositoryV22;
impl RequestDetailV22 {
    pub fn pricing_amounts(
        &self,
    ) -> Result<(SavedPriceAmountsV22, Option<SavedPriceAmountsV22>), PersistenceError> {
        let status = |value: &str| {
            serde_json::from_value(serde_json::Value::String(value.into()))
                .map_err(|_| invalid("pricing status"))
        };
        let primary_status = self
            .summary
            .tool
            .primary_pricing_status
            .as_deref()
            .unwrap_or(&self.summary.data.pricing_status);
        let primary = saved_price_amounts_v22(
            &self.billing.usage,
            &self.billing.images,
            self.billing.request_charge.as_ref(),
            status(primary_status)?,
            self.billing.adjustment_factor_ppm,
        )
        .map_err(|_| invalid("saved primary price amounts"))?;
        let tool = self
            .billing
            .tool
            .as_ref()
            .map(|tool| {
                saved_price_amounts_v22(
                    &tool.usage,
                    &tool.images,
                    None,
                    status(
                        self.summary
                            .tool
                            .tool_pricing_status
                            .as_deref()
                            .ok_or_else(|| invalid("missing tool pricing status"))?,
                    )?,
                    tool.adjustment_factor_ppm,
                )
                .map_err(|_| invalid("saved tool price amounts"))
            })
            .transpose()?;
        Ok((primary, tool))
    }
}
impl RequestQueryRepositoryV22 {
    pub async fn capture_boundary(
        database: &DatabaseRuntime,
    ) -> Result<Option<RequestCursorV22>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                Ok(diesel_async::RunQueryDsl::get_result::<RequestCursorV22>(diesel::sql_query("SELECT received_at,record_id FROM request_record ORDER BY received_at DESC,record_id DESC LIMIT 1"), &mut **conn).await.optional()?)
            })
        })).await
    }
    pub async fn get_request(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestSummaryV22, PersistenceError> {
        Self::summary(database, request_id, None)
            .await?
            .ok_or(PersistenceError::NotFound(None))
    }
    pub async fn get_user_request(
        database: &DatabaseRuntime,
        user_id: i64,
        request_id: String,
    ) -> Result<Option<RequestSummaryV22>, PersistenceError> {
        if user_id <= 0 {
            return Err(parameter("invalid User owner"));
        }
        Self::summary(database, request_id, Some(user_id)).await
    }
    async fn summary(
        database: &DatabaseRuntime,
        request_id: String,
        user_id: Option<i64>,
    ) -> Result<Option<RequestSummaryV22>, PersistenceError> {
        cyder_domain::request_evidence::RequestRecordId::parse(&request_id)
            .map_err(|_| parameter("invalid request UUID"))?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        let mut p = Predicate::default();
                        let id = p.text(request_id);
                        p.clauses.push(format!("r.request_id={id}"));
                        if let Some(owner) = user_id {
                            let owner = p.number(owner);
                            p.clauses.push(format!("r.user_id={owner}"));
                        }
                        let sql = format!("SELECT {} {JOINS} WHERE {}", rows::COLUMNS, p.sql());
                        let row = diesel_async::RunQueryDsl::get_result::<RequestSummaryV22>(
                            statement!(sql, p.values, postgres),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        if let Some(row) = &row {
                            check_summary(row)?;
                        }
                        Ok(row)
                    })
                })
            })
            .await
    }
    pub async fn get_detail(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestDetailV22, PersistenceError> {
        Self::detail(database, request_id, None)
            .await?
            .ok_or(PersistenceError::NotFound(None))
    }
    pub async fn get_user_detail(
        database: &DatabaseRuntime,
        user_id: i64,
        request_id: String,
    ) -> Result<Option<RequestDetailV22>, PersistenceError> {
        if user_id <= 0 {
            return Err(parameter("invalid User owner"));
        }
        Self::detail(database, request_id, Some(user_id)).await
    }
    async fn detail(
        database: &DatabaseRuntime,
        request_id: String,
        user_id: Option<i64>,
    ) -> Result<Option<RequestDetailV22>, PersistenceError> {
        cyder_domain::request_evidence::RequestRecordId::parse(&request_id)
            .map_err(|_| parameter("invalid request UUID"))?;
        let budget = database.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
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
                            let mut p = Predicate::default();
                            let id = p.text(request_id);
                            p.clauses.push(format!("r.request_id={id}"));
                            if let Some(owner) = user_id {
                                let owner = p.number(owner);
                                p.clauses.push(format!("r.user_id={owner}"));
                            }
                            let sql = format!(
                                "SELECT {},d.detail_json,d.billing_json {JOINS} WHERE {}",
                                rows::COLUMNS,
                                p.sql()
                            );
                            let row = diesel_async::RunQueryDsl::get_result::<DetailRow>(
                                statement!(sql, p.values, postgres),
                                &mut *conn,
                            )
                            .await
                            .optional()?;
                            let Some(row) = row else {
                                return Ok(None);
                            };
                            let mut detail = row.decode()?;
                            detail.history =
                                context::load(conn, &detail, &budget, postgres).await?;
                            Ok(Some(detail))
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn list_numbered(
        database: &DatabaseRuntime,
        filters: RequestFiltersV22,
        snapshot_at: i64,
        page: i64,
        page_size: i64,
    ) -> Result<RequestNumberedPageV22, PersistenceError> {
        if page <= 0 {
            return Err(parameter("request page must be positive"));
        }
        let offset = page
            .checked_sub(1)
            .and_then(|p| p.checked_mul(page_size))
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
        Ok(RequestNumberedPageV22 {
            items: result.items,
            total: result.total,
            page,
            page_size,
            snapshot_at,
        })
    }
    pub async fn list_cursor(
        database: &DatabaseRuntime,
        filters: RequestFiltersV22,
        snapshot_at: i64,
        after: Option<RequestCursorV22>,
        cutoff: Option<RequestCursorV22>,
        limit: i64,
    ) -> Result<RequestPageV22, PersistenceError> {
        Self::page(database, filters, snapshot_at, after, cutoff, None, limit).await
    }
    async fn page(
        database: &DatabaseRuntime,
        filters: RequestFiltersV22,
        snapshot_at: i64,
        after: Option<RequestCursorV22>,
        cutoff: Option<RequestCursorV22>,
        offset: Option<i64>,
        limit: i64,
    ) -> Result<RequestPageV22, PersistenceError> {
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
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move {
            let postgres=matches!(&*connection,crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction::<_,PersistenceError,_>(async move|conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let count=format!("SELECT COUNT(*) AS total {JOINS} WHERE {}",p.sql());
                    let total=diesel_async::RunQueryDsl::get_result::<CountRow>(statement!(count,p.values.clone(),postgres),&mut *conn).await?.total;
                    crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let mut p=p;
                    if let Some(after)=after {let at=p.number(after.received_at);let id=p.number(after.record_id);p.clauses.push(format!("(r.received_at<{at} OR (r.received_at={at} AND r.record_id<{id}))"));}
                    let where_sql=p.sql();let bound_limit=p.number(limit+i64::from(overfetch));let bound_offset=p.number(offset);
                    let sql=format!("SELECT {} {JOINS} WHERE {where_sql} {ORDER} LIMIT {bound_limit} OFFSET {bound_offset}",rows::COLUMNS);
                    let mut items=diesel_async::RunQueryDsl::load::<RequestSummaryV22>(statement!(sql,p.values,postgres),&mut *conn).await?;
                    for row in &items {check_summary(row)?;}
                    let has_next=items.len()>limit as usize;items.truncate(limit as usize);
                    let next=has_next.then(||items.last()).flatten().map(|row|RequestCursorV22{received_at:row.record.received_at,record_id:row.record.record_id});
                    Ok(RequestPageV22{items,total,next,snapshot_at})
                }).await
            })
        })).await
    }
}
