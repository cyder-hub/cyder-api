//! Complete-minute quality pages from the current operations projection.
//! The consumer validates per-key histogram completeness across page boundaries.
use super::{OperationsEvidenceRepository, OperationsReadBudget, budget};
use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute},
    statistics::STATISTICS_SCHEMA_EPOCH,
};
use cyder_domain::operations::{
    EventKey, EventScope, ObservationState, RuleKind, SOURCE_PAGE_LIMIT,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::AsyncConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsQualityCursor {
    pub row_key: String,
    pub bucket_id: i64,
}
#[derive(Clone, Debug)]
pub struct OperationsQualityQuery {
    pub scope: EventScope,
    pub start_ms: i64,
    pub end_ms: i64,
    pub after: Option<OperationsQualityCursor>,
    pub limit: usize,
}
#[derive(Clone, Debug, QueryableByName)]
pub struct OperationsQualityRow {
    #[diesel(sql_type=Text)]
    pub row_key: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub definition_version: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub histogram_version: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub expected_samples: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub bucket_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub bucket_samples: Option<i64>,
}
#[derive(Clone, Debug)]
pub struct OperationsQualityPage {
    pub rows: Vec<OperationsQualityRow>,
    pub next: Option<OperationsQualityCursor>,
    pub observation: ObservationState,
    pub coverage: OperationsQualityCoverage,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperationsQualityCoverage {
    pub source_count: i64,
    pub scope_success_count: i64,
    pub max_record_id: i64,
    pub last_ingested_at_ms: i64,
}
#[derive(QueryableByName)]
struct State {
    #[diesel(sql_type=BigInt)]
    schema_epoch: i64,
    #[diesel(sql_type=Text)]
    status: String,
    #[diesel(sql_type=BigInt)]
    missing_marker: i64,
    #[diesel(sql_type=BigInt)]
    source_count: i64,
    #[diesel(sql_type=BigInt)]
    scope_success_count: i64,
    #[diesel(sql_type=BigInt)]
    max_record_id: i64,
    #[diesel(sql_type=BigInt)]
    last_ingested_at_ms: i64,
}
fn invalid() -> PersistenceError {
    PersistenceError::ParamInvalid(Some("invalid operations quality page".into()))
}
fn wire<T: serde::Serialize>(value: T) -> Result<String, PersistenceError> {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or_else(invalid)
}
impl OperationsEvidenceRepository {
    pub async fn quality_with_budget(
        database: &DatabaseRuntime,
        query: OperationsQualityQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsQualityPage, PersistenceError> {
        EventKey {
            rule: RuleKind::SlowResponse,
            scope: query.scope,
        }
        .validate()
        .map_err(|_| invalid())?;
        if query.start_ms < 0
            || query.end_ms <= query.start_ms
            || query.end_ms - query.start_ms > 86_400_000
            || query.start_ms % 60_000 != 0
            || query.end_ms % 60_000 != 0
            || !(1..=SOURCE_PAGE_LIMIT).contains(&query.limit)
            || query.after.as_ref().is_some_and(|c| {
                c.row_key.len() != 64
                    || !c.row_key.bytes().all(|b| b.is_ascii_hexdigit())
                    || c.bucket_id < -1
            })
        {
            return Err(invalid());
        }
        let EventScope::Service {
            provider_id,
            channel_api,
            operation,
            response_mode,
        } = query.scope
        else {
            return Err(invalid());
        };
        let api = wire(channel_api)?;
        let operation = wire(operation)?;
        let mode = wire(response_mode)?;
        let cursor = query.after.unwrap_or(OperationsQualityCursor {
            row_key: String::new(),
            bucket_id: -1,
        });
        let backend = database.backend();
        let guard = budget::sql_guard(database);
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let read=database.run_db(DatabaseWorkload::Background,move |connection|Box::pin(async move {
            let _owner = owner;
            let lease=budget::prepare(connection,&budget).await?;let completed=budget.clone();
            let result=db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if backend==DatabaseBackendKind::Postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;
                        let milliseconds=budget.remaining_ms(backend)?;
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("SET LOCAL statement_timeout={milliseconds}")),&mut *conn).await?;
                    }
                    // SQLite assigns numbered names by first appearance; declare
                    // all binds in order before using scope fields in SELECT.
                    let state=diesel_async::RunQueryDsl::get_result::<State>(diesel::sql_query(format!("WITH bounds AS (SELECT CAST($1 AS BIGINT) AS start_ms,CAST($2 AS BIGINT) AS end_ms,CAST($3 AS BIGINT) AS provider_id,CAST($4 AS TEXT) AS api,CAST($5 AS TEXT) AS operation,CAST($6 AS TEXT) AS response_mode) SELECT s.schema_epoch,s.status,CAST(COALESCE(SUM(CASE WHEN r.record_id IS NOT NULL AND (i.status IS NULL OR i.status<>'INGESTED') THEN 1 ELSE 0 END),0) AS BIGINT) AS missing_marker,COUNT(r.record_id) AS source_count,CAST(COALESCE(SUM(CASE WHEN r.status='SUCCESS' AND r.total_duration_ms>=0 AND cs.provider_id=p.provider_id AND cs.api_id=p.api AND r.operation=p.operation AND rd.actual_response_mode=p.response_mode AND COALESCE(rd.upstream_outcome,'')<>'NOT_DISPATCHED' THEN 1 ELSE 0 END),0) AS BIGINT) AS scope_success_count,COALESCE(MAX(r.record_id),0) AS max_record_id,COALESCE(MAX(i.ingested_at),0) AS last_ingested_at_ms FROM statistics_rebuild_state s CROSS JOIN bounds p LEFT JOIN request_record r ON r.received_at>=p.start_ms AND r.received_at<p.end_ms LEFT JOIN statistics_ingest_state i ON i.request_record_id=r.record_id AND i.family='REQUEST' AND i.amount_kind='NONE' AND i.schema_epoch={STATISTICS_SCHEMA_EPOCH} LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id WHERE s.id=1 AND {guard} GROUP BY s.schema_epoch,s.status"))
                        .bind::<BigInt,_>(query.start_ms).bind::<BigInt,_>(query.end_ms).bind::<BigInt,_>(provider_id).bind::<Text,_>(api.clone()).bind::<Text,_>(operation.clone()).bind::<Text,_>(mode.clone()),&mut *conn).await?;
                    if backend==DatabaseBackendKind::Postgres {
                        let milliseconds=budget.remaining_ms(backend)?;
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("SET LOCAL statement_timeout={milliseconds}")),&mut *conn).await?;
                    }
                    let rows=diesel_async::RunQueryDsl::load::<OperationsQualityRow>(diesel::sql_query(format!("SELECT k.row_key,q.definition_version,q.histogram_version,q.sample_count AS expected_samples,h.bucket_id,h.sample_count AS bucket_samples FROM statistics_operations_key k LEFT JOIN statistics_operations_quality q ON q.row_key=k.row_key AND q.metric='TOTAL_DURATION' LEFT JOIN statistics_operations_histogram h ON h.row_key=q.row_key AND h.metric=q.metric WHERE k.bucket_width_ms=60000 AND k.view='REQUEST' AND k.storage_mode='SIMPLE' AND k.group_kind='TOTAL' AND k.status='SUCCESS' AND k.bucket_start_ms>=$1 AND k.bucket_start_ms<$2 AND k.primary_provider_id=$3 AND k.primary_api=$4 AND k.operation=$5 AND k.response_mode=$6 AND (k.row_key>$7 OR (k.row_key=$7 AND COALESCE(h.bucket_id,-1)>$8)) AND {guard} ORDER BY k.row_key,COALESCE(h.bucket_id,-1) LIMIT $9"))
                        .bind::<BigInt,_>(query.start_ms).bind::<BigInt,_>(query.end_ms).bind::<BigInt,_>(provider_id)
                        .bind::<Text,_>(api).bind::<Text,_>(operation).bind::<Text,_>(mode)
                        .bind::<Text,_>(cursor.row_key).bind::<BigInt,_>(cursor.bucket_id).bind::<BigInt,_>(query.limit as i64),&mut *conn).await?;
                    let observation=if state.schema_epoch!=STATISTICS_SCHEMA_EPOCH || state.status!="COMPLETED" {ObservationState::Building}
                        else if state.missing_marker!=0 {ObservationState::Unavailable}else{ObservationState::Fresh};
                    let next=(rows.len()==query.limit).then(||{let row=rows.last().unwrap();OperationsQualityCursor{row_key:row.row_key.clone(),bucket_id:row.bucket_id.unwrap_or(-1)}});
                    Ok(OperationsQualityPage{rows,next,observation,coverage:OperationsQualityCoverage{source_count:state.source_count,scope_success_count:state.scope_success_count,max_record_id:state.max_record_id,last_ingested_at_ms:state.last_ingested_at_ms}})
                }).await
            });
            budget::restore(connection,lease).await?;completed.check(backend)?;result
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
