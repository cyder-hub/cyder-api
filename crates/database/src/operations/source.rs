//! Safe, bounded fact inputs for operations evaluation. This reader never
//! selects credentials, URLs, raw errors, request bodies or wallet amounts.
use super::{OperationsReadBudget, budget};
use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute},
};
use cyder_domain::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, RequestOperation, RequestRecordStatus, UpstreamOutcome},
    operations::{CostGapKind, ObservationState},
    request_evidence::RequestRecordId,
    statistics::quality::{
        QualityFailureClassification, QualityFailureEvidence, classify_quality_failure,
        retained_proxy_error_code,
    },
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

macro_rules! enforce_read_budget {
    ($conn:ident,$budget:ident,$backend:ident) => {{
        let remaining = $budget.remaining_ms($backend)?;
        if $backend == DatabaseBackendKind::Postgres {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(format!("SET LOCAL statement_timeout={remaining}")),
                &mut *$conn,
            )
            .await?;
        }
    }};
}

pub const OPERATIONS_SOURCE_PAGE_LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationsTerminalCursor {
    pub at_ms: i64,
    pub record_id: i64,
}
#[derive(Clone, Copy, Debug)]
pub struct OperationsTerminalQuery {
    pub start_ms: i64,
    pub end_ms: i64,
    pub after: Option<OperationsTerminalCursor>,
    pub limit: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsTerminalFact {
    pub cursor: OperationsTerminalCursor,
    pub received_at_ms: i64,
    pub completed_at_ms: i64,
    pub request_id: RequestRecordId,
    pub provider_id: Option<i64>,
    pub credential_id: Option<i64>,
    pub channel_api: Option<ChannelApiId>,
    pub operation: RequestOperation,
    pub response_mode: Option<ActualResponseMode>,
    pub status: RequestRecordStatus,
    pub dispatched: bool,
    pub total_duration_ms: u64,
    pub failure: Option<QualityFailureClassification>,
    pub upstream_http_status: Option<u16>,
}
#[derive(Clone, Debug)]
pub struct OperationsTerminalPage {
    pub facts: Vec<OperationsTerminalFact>,
    pub next: Option<OperationsTerminalCursor>,
    pub observation: ObservationState,
    pub coverage: OperationsTerminalCoverage,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperationsTerminalCoverage {
    pub source_count: i64,
    pub max_record_id: i64,
    pub last_persisted_at_ms: i64,
}

#[derive(QueryableByName)]
struct TerminalRow {
    #[diesel(sql_type=BigInt)]
    record_id: i64,
    #[diesel(sql_type=BigInt)]
    received_at: i64,
    #[diesel(sql_type=BigInt)]
    query_at: i64,
    #[diesel(sql_type=Text)]
    request_id: String,
    #[diesel(sql_type=BigInt)]
    completed_at: i64,
    #[diesel(sql_type=BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    provider_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    provider_credential_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    api_id: Option<String>,
    #[diesel(sql_type=Text)]
    operation: String,
    #[diesel(sql_type=Text)]
    status: String,
    #[diesel(sql_type=Nullable<Text>)]
    actual_response_mode: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    upstream_outcome: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    upstream_http_status: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    error_code: Option<String>,
}
#[derive(QueryableByName)]
struct FactCoverageRow {
    #[diesel(sql_type=BigInt)]
    source_count: i64,
    #[diesel(sql_type=BigInt)]
    max_record_id: i64,
    #[diesel(sql_type=BigInt)]
    last_persisted_at_ms: i64,
}

fn invalid() -> PersistenceError {
    PersistenceError::ParamInvalid(Some("invalid operations source scan".into()))
}
fn closed<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, PersistenceError> {
    serde_json::from_value(serde_json::Value::String(text.into())).map_err(|_| {
        PersistenceError::DatabaseFatal(Some("invalid operations fact dimension".into()))
    })
}
impl TerminalRow {
    fn fact(self) -> Result<OperationsTerminalFact, PersistenceError> {
        if self.record_id <= 0
            || self.received_at < 0
            || self.query_at < 0
            || self.completed_at < self.received_at
            || self.total_duration_ms < 0
        {
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid operations terminal identity".into(),
            )));
        }
        let status = closed(&self.status)?;
        let api = self.api_id.as_deref().map(closed).transpose()?;
        let outcome = self.upstream_outcome.as_deref().map(closed).transpose()?;
        let mode = self
            .actual_response_mode
            .as_deref()
            .map(closed)
            .transpose()?;
        let dispatched = api.is_some() && outcome != Some(UpstreamOutcome::NotDispatched);
        let http = self
            .upstream_http_status
            .and_then(|v| u16::try_from(v).ok())
            .filter(|v| (100..=599).contains(v));
        let failure = classify_quality_failure(QualityFailureEvidence {
            status,
            code: self
                .error_code
                .as_deref()
                .and_then(retained_proxy_error_code),
            dispatched: Some(dispatched),
            upstream_outcome: outcome,
            upstream_http_status: http,
            user_known: false,
            primary_model_known: false,
        });
        Ok(OperationsTerminalFact {
            cursor: OperationsTerminalCursor {
                at_ms: self.query_at,
                record_id: self.record_id,
            },
            received_at_ms: self.received_at,
            completed_at_ms: self.completed_at,
            request_id: RequestRecordId::parse(self.request_id).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("invalid operations request identity".into()))
            })?,
            provider_id: self.provider_id.filter(|id| *id > 0),
            credential_id: self.provider_credential_id.filter(|id| *id > 0),
            channel_api: api,
            operation: closed(&self.operation)?,
            response_mode: mode,
            status,
            dispatched,
            total_duration_ms: self.total_duration_ms as u64,
            failure,
            upstream_http_status: http,
        })
    }
}

pub struct OperationsEvidenceRepository;
impl OperationsEvidenceRepository {
    /// Each page is a read-only repeatable snapshot on the shared Background
    /// admission path. Exact terminal-time ties are ordered by durable ID.
    pub async fn terminals(
        database: &DatabaseRuntime,
        query: OperationsTerminalQuery,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        Self::terminals_with_budget(database, query, OperationsReadBudget::default()).await
    }
    pub async fn terminals_with_budget(
        database: &DatabaseRuntime,
        query: OperationsTerminalQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        Self::read_terminals(database, query, budget, false, None).await
    }
    pub async fn received_terminals_with_budget(
        database: &DatabaseRuntime,
        query: OperationsTerminalQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        Self::read_terminals(database, query, budget, true, None).await
    }
    pub async fn received_terminals_for_scope_with_budget(
        database: &DatabaseRuntime,
        query: OperationsTerminalQuery,
        scope: cyder_domain::operations::EventScope,
        budget: OperationsReadBudget,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        cyder_domain::operations::EventKey {
            rule: cyder_domain::operations::RuleKind::SlowResponse,
            scope,
        }
        .validate()
        .map_err(|_| invalid())?;
        Self::read_terminals(database, query, budget, true, Some(scope)).await
    }
    async fn read_terminals(
        database: &DatabaseRuntime,
        query: OperationsTerminalQuery,
        budget: OperationsReadBudget,
        received_axis: bool,
        scope: Option<cyder_domain::operations::EventScope>,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        if query.start_ms < 0
            || query.end_ms <= query.start_ms
            || query.end_ms - query.start_ms > 86_400_000
            || !(1..=OPERATIONS_SOURCE_PAGE_LIMIT).contains(&query.limit)
            || query.after.is_some_and(|v| {
                v.at_ms < query.start_ms || v.at_ms >= query.end_ms || v.record_id <= 0
            })
        {
            return Err(invalid());
        }
        let (provider, api, operation, mode) = match scope {
            None => (None, None, None, None),
            Some(cyder_domain::operations::EventScope::Service {
                provider_id,
                channel_api,
                operation,
                response_mode,
            }) => (
                Some(provider_id),
                Some(channel_api.as_str().to_owned()),
                Some(operation.as_str().to_owned()),
                Some(response_mode.as_str().to_owned()),
            ),
            _ => return Err(invalid()),
        };
        let axis = if received_axis {
            "r.received_at"
        } else {
            "(r.received_at+r.total_duration_ms)"
        };
        let postgres = database.backend() == DatabaseBackendKind::Postgres;
        let backend = database.backend();
        let sql_guard = budget::sql_guard(database);
        // Receipt bounds keep the ordinary index usable; completion filters
        // must check cancellation even on old rows that fail the final range.
        let receipt_range = if received_axis {
            "r.received_at>=b.start_ms AND r.received_at<b.end_ms"
        } else {
            "r.received_at<b.end_ms"
        };
        let joined_range = if received_axis {
            format!("r.received_at>=b.start_ms AND r.received_at<b.end_ms AND {sql_guard}")
        } else {
            format!(
                "r.received_at<b.end_ms AND CASE WHEN {sql_guard} THEN ({axis}>=b.start_ms AND {axis}<b.end_ms) ELSE FALSE END"
            )
        };
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let cursor = query.after.unwrap_or(OperationsTerminalCursor {
            at_ms: query.start_ms,
            record_id: 0,
        });
        let read=database.run_db(DatabaseWorkload::Background,move |connection|Box::pin(async move {
            let _owner = owner;
            let lease=budget::prepare(connection,&budget).await?;
            let completion_budget=budget.clone();
            let result=db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await?;}
                    enforce_read_budget!(conn,budget,backend);
                    let coverage=diesel_async::RunQueryDsl::get_result::<FactCoverageRow>(diesel::sql_query(format!("WITH bounds AS (SELECT CAST($1 AS BIGINT) AS start_ms,CAST($2 AS BIGINT) AS end_ms,CAST($3 AS BIGINT) AS provider_id,CAST($4 AS TEXT) AS api,CAST($5 AS TEXT) AS operation,CAST($6 AS TEXT) AS response_mode) SELECT COUNT(r.record_id) AS source_count,COALESCE(MAX(r.record_id),0) AS max_record_id,COALESCE(MAX(r.persisted_at),0) AS last_persisted_at_ms FROM bounds b LEFT JOIN request_record r ON {joined_range} LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id WHERE {sql_guard} AND (b.provider_id IS NULL OR (cs.provider_id=b.provider_id AND cs.api_id=b.api AND r.operation=b.operation AND rd.actual_response_mode=b.response_mode))")).bind::<BigInt,_>(query.start_ms).bind::<BigInt,_>(query.end_ms).bind::<Nullable<BigInt>,_>(provider).bind::<Nullable<Text>,_>(&api).bind::<Nullable<Text>,_>(&operation).bind::<Nullable<Text>,_>(&mode), &mut *conn).await?;
                    enforce_read_budget!(conn,budget,backend);
                    let rows=diesel_async::RunQueryDsl::load::<TerminalRow>(diesel::sql_query(format!("WITH bounds AS (SELECT CAST($1 AS BIGINT) AS start_ms,CAST($2 AS BIGINT) AS end_ms,CAST($3 AS BIGINT) AS after_ms,CAST($4 AS BIGINT) AS after_id,CAST($5 AS BIGINT) AS page_limit,CAST($6 AS BIGINT) AS provider_id,CAST($7 AS TEXT) AS api,CAST($8 AS TEXT) AS operation,CAST($9 AS TEXT) AS response_mode) SELECT r.record_id,r.request_id,r.received_at,{axis} AS query_at,(r.received_at+r.total_duration_ms) AS completed_at,r.total_duration_ms,cs.provider_id,cs.provider_credential_id,cs.api_id,r.operation,r.status,rd.actual_response_mode,rd.upstream_outcome,rd.upstream_http_status,r.error_code FROM request_record r CROSS JOIN bounds b LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id WHERE {receipt_range} AND (b.provider_id IS NULL OR (cs.provider_id=b.provider_id AND cs.api_id=b.api AND r.operation=b.operation AND rd.actual_response_mode=b.response_mode)) AND CASE WHEN {sql_guard} THEN ({axis}>=b.start_ms AND {axis}<b.end_ms AND ({axis}>b.after_ms OR ({axis}=b.after_ms AND r.record_id>b.after_id))) ELSE FALSE END ORDER BY {axis},r.record_id LIMIT (SELECT page_limit FROM bounds)"))
                        .bind::<BigInt,_>(query.start_ms).bind::<BigInt,_>(query.end_ms)
                        .bind::<BigInt,_>(cursor.at_ms).bind::<BigInt,_>(cursor.record_id)
                        .bind::<BigInt,_>(query.limit as i64).bind::<Nullable<BigInt>,_>(provider).bind::<Nullable<Text>,_>(api).bind::<Nullable<Text>,_>(operation).bind::<Nullable<Text>,_>(mode), &mut *conn).await?;
                    let observation=ObservationState::Fresh;
                    let facts=rows.into_iter().map(TerminalRow::fact).collect::<Result<Vec<_>,_>>()?;
                    let next=(facts.len()==query.limit).then(||facts.last().unwrap().cursor);
                    Ok(OperationsTerminalPage{facts,next,observation,coverage:OperationsTerminalCoverage{source_count:coverage.source_count,max_record_id:coverage.max_record_id,last_persisted_at_ms:coverage.last_persisted_at_ms}})
                }).await
            });
            let restored=budget::restore(connection,lease).await;
            restored?;
            completion_budget.check(backend)?;
            result
        }));
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), read)
            .await
            .unwrap_or(Err(PersistenceError::OperationDeadlineExceeded {
                backend,
                workload: DatabaseWorkload::Background,
            }));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }

    /// The category predicate is fixed by the product, never caller SQL. There
    /// is no lower time bound: old unresolved evidence cannot age into recovery.
    pub async fn unresolved_cost(
        database: &DatabaseRuntime,
        query: OperationsCostQuery,
    ) -> Result<OperationsCostPage, PersistenceError> {
        Self::unresolved_cost_with_budget(database, query, OperationsReadBudget::default()).await
    }
    pub async fn unresolved_cost_with_budget(
        database: &DatabaseRuntime,
        query: OperationsCostQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsCostPage, PersistenceError> {
        if query.now_ms < 0
            || query.after_id < 0
            || !(1..=OPERATIONS_SOURCE_PAGE_LIMIT).contains(&query.limit)
        {
            return Err(invalid());
        }
        let predicate = cost_predicate(query.category)?;
        let backend = database.backend();
        let sql_guard = budget::sql_guard(database);
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let read=database.run_db(DatabaseWorkload::Background,move |connection|Box::pin(async move {
            let _owner = owner;
            let lease=budget::prepare(connection,&budget).await?;
            let completion_budget=budget.clone();
            let result=db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                if backend==DatabaseBackendKind::Postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await?;}
                enforce_read_budget!(conn,budget,backend);
                let facts=diesel_async::RunQueryDsl::load::<OperationsCostFact>(diesel::sql_query(format!("SELECT r.record_id,r.request_id,r.persisted_at AS observed_at_ms FROM request_record r WHERE r.record_id>$1 AND r.persisted_at<=$2 AND CASE WHEN {sql_guard} THEN ({predicate}) ELSE FALSE END ORDER BY r.record_id LIMIT $3"))
                    .bind::<BigInt,_>(query.after_id).bind::<BigInt,_>(query.now_ms).bind::<BigInt,_>(query.limit as i64), &mut *conn).await?;
                if facts.iter().any(|r|r.record_id<=0 || r.observed_at_ms<0 || RequestRecordId::parse(r.request_id.clone()).is_err()) {
                    return Err(PersistenceError::DatabaseFatal(Some("invalid cost gap identity".into())));
                }
                let next=(facts.len()==query.limit).then(||facts.last().unwrap().record_id);
                Ok(OperationsCostPage{facts,next})
                }).await
            });
            let restored=budget::restore(connection,lease).await;restored?;completion_budget.check(backend)?;result
        }));
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), read)
            .await
            .unwrap_or(Err(PersistenceError::OperationDeadlineExceeded {
                backend,
                workload: DatabaseWorkload::Background,
            }));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OperationsCostQuery {
    pub category: CostGapKind,
    pub after_id: i64,
    pub now_ms: i64,
    pub limit: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct OperationsCostFact {
    #[diesel(sql_type=BigInt)]
    pub record_id: i64,
    #[diesel(sql_type=Text)]
    pub request_id: String,
    #[diesel(sql_type=BigInt)]
    pub observed_at_ms: i64,
}
#[derive(Clone, Debug)]
pub struct OperationsCostPage {
    pub facts: Vec<OperationsCostFact>,
    pub next: Option<i64>,
}

pub(super) fn cost_predicate(category: CostGapKind) -> Result<&'static str, PersistenceError> {
    Ok(match category {
        CostGapKind::MissingPrice => {
            "EXISTS(SELECT 1 FROM cost_issue i WHERE i.request_record_id=r.record_id AND i.code IN ('MISSING_BINDING','MISSING_PRICE','UNKNOWN_SPEC','UNMATCHED_SPEC','PRICE_UNAVAILABLE','KNOWN_DISPATCH_PRICE_UNAVAILABLE')) OR EXISTS(SELECT 1 FROM cost_component c WHERE c.request_record_id=r.record_id AND c.status IN ('PARTIALLY_RATED','UNRATED','RATING_FAILED') AND NOT EXISTS(SELECT 1 FROM cost_issue i WHERE i.request_record_id=r.record_id AND (i.component_ordinal IS NULL OR i.component_ordinal=c.component_ordinal) AND i.code IN ('MISSING_USAGE','IMAGE_QUANTITY_CONFLICT','TIER_BASIS_UNKNOWN')))"
        }
        CostGapKind::UnknownUsage => {
            "EXISTS(SELECT 1 FROM cost_issue i WHERE i.request_record_id=r.record_id AND i.code IN ('MISSING_USAGE','IMAGE_QUANTITY_CONFLICT','TIER_BASIS_UNKNOWN'))"
        }
        CostGapKind::MissingFx => {
            "EXISTS(SELECT 1 FROM cost_component c WHERE c.request_record_id=r.record_id AND c.currency_code IS NOT NULL AND c.currency_code<>'USD' AND c.adjusted_subtotal_picos IS NOT NULL AND NOT EXISTS(SELECT 1 FROM cost_usd_component u WHERE u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' AND u.usd_amount_picos IS NOT NULL))"
        }
        CostGapKind::PendingSettlement => {
            "EXISTS(SELECT 1 FROM credit_settlement s WHERE s.request_record_id=r.record_id AND s.status IN ('UNSETTLED','PARTIALLY_SETTLED'))"
        }
        CostGapKind::PendingProjection => {
            return Err(PersistenceError::ParamInvalid(Some(
                "operations scope is retired".into(),
            )));
        }
    })
}
