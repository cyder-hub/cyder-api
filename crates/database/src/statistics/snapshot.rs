//! A repeatable database snapshot for the Manager statistics response. Each
//! query in this module uses the same connection and transaction; PostgreSQL
//! is explicitly REPEATABLE READ because its default READ COMMITTED would
//! permit different statements in one response to see different commits.

use std::collections::BTreeMap;

use cyder_domain::{
    enums::RequestRecordStatus,
    statistics::{MoneyMetric, RequestTotals, StatisticsFilters, SumCount, TokenTotals},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

use crate::runtime::RuntimeConnection;

use super::{
    DatabaseRuntime, DatabaseWorkload, LifetimeRow, PersistenceError, ReadScope,
    StatisticsLifetime, StatisticsProjectionStatus, StatisticsRepository, async_db_execute,
    money::{
        MONEY_NUMERIC_COLUMNS, MoneySumRow, MoneyTrendEdgeRow, MoneyTrendRow, PartialMoneyRow,
        StatisticsMoneyKind, StatisticsMoneyTotals, money_totals_from_sum_rows,
        money_trend_edge_totals, money_trend_row_total, partial_money_totals,
    },
    read::ReadPlan,
    statistics_epoch,
    usage::{
        PartialUsageLeafRow, USAGE_NUMERIC_COLUMNS, UsageSumRow, UsageTrendLeafRow, UsageTrendRow,
        partial_usage_totals, usage_totals_from_sum, usage_trend_leaf_totals, usage_trend_totals,
    },
    validate_statistics_epoch,
};

mod ranks;
use ranks::{
    ApiKeyRankNameRow, FrozenRankNameRow, ModelRankNameRow, RankAccumulator, RequestRankEdgeRow,
    RequestRankRollupRow, UserRankOwnerRow, accumulate_request_edge, accumulate_request_rollup,
    api_key_name_ids, apply_current_names, apply_frozen_names, apply_money_names,
    apply_token_names, finish_money_ranks, finish_request_ranks, finish_token_ranks,
    finish_user_ranks, model_name_ids, money_api_key_name_ids, money_model_name_ids,
    token_api_key_name_ids, token_model_name_ids,
};
pub use ranks::{
    StatisticsMoneyRank, StatisticsMoneyRankCoverage, StatisticsMoneyRankLists,
    StatisticsRequestRank, StatisticsRequestRankLists, StatisticsTokenRank,
    StatisticsTokenRankLists, StatisticsUserMoneyRank, StatisticsUserRankLists,
    StatisticsUserRequestRank, StatisticsUserTokenRank,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsResourceCounts {
    pub providers: i64,
    pub models: i64,
    pub api_keys: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsUserResourceCounts {
    pub users: i64,
    pub enabled_users: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsUserView {
    pub resources: StatisticsUserResourceCounts,
    pub ranks: StatisticsUserRankLists,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsRequestSnapshot {
    pub projection: StatisticsProjectionStatus,
    pub lifetime: StatisticsLifetime,
    pub resources: StatisticsResourceCounts,
    pub requests: RequestTotals,
    pub request_trend: Vec<RequestTotals>,
    pub usage: TokenTotals,
    pub usage_trend: Vec<TokenTotals>,
    pub money_metric: MoneyMetric,
    pub money: BTreeMap<String, StatisticsMoneyTotals>,
    pub money_trend: Vec<BTreeMap<String, StatisticsMoneyTotals>>,
    pub request_ranks: StatisticsRequestRankLists,
    pub token_ranks: StatisticsTokenRankLists,
    pub money_ranks: StatisticsMoneyRankLists,
    /// Present for the candidate User-owned statistics read contract.
    pub user: Option<StatisticsUserView>,
    pub snapshot_revision: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsBucketRange {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(QueryableByName)]
struct SnapshotStatusRow {
    #[diesel(sql_type = BigInt)]
    schema_epoch: i64,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    upper_received_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    upper_request_record_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cursor_received_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cursor_request_record_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    last_success_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    rebuild_updated_at: i64,
    #[diesel(sql_type = BigInt)]
    pending_count: i64,
    #[diesel(sql_type = BigInt)]
    awaiting_usd_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    data_updated_at: Option<i64>,
}

#[derive(QueryableByName)]
struct ResourceCountRow {
    #[diesel(sql_type = BigInt)]
    providers: i64,
    #[diesel(sql_type = BigInt)]
    models: i64,
    #[diesel(sql_type = BigInt)]
    api_keys: i64,
}

#[derive(QueryableByName)]
struct UserResourceCountRow {
    #[diesel(sql_type = BigInt)]
    users: i64,
    #[diesel(sql_type = BigInt)]
    enabled_users: i64,
}

#[derive(QueryableByName)]
struct RequestSumRow {
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
    #[diesel(sql_type = BigInt)]
    duration_sum_ms: i64,
    #[diesel(sql_type = BigInt)]
    duration_count: i64,
    #[diesel(sql_type = BigInt)]
    ttft_sum_ms: i64,
    #[diesel(sql_type = BigInt)]
    ttft_count: i64,
}

#[derive(QueryableByName)]
struct PartialRequestRow {
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
}

#[derive(QueryableByName)]
struct TrendRequestRow {
    #[diesel(sql_type = BigInt)]
    bucket_index: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
    #[diesel(sql_type = BigInt)]
    duration_sum_ms: i64,
    #[diesel(sql_type = BigInt)]
    duration_count: i64,
    #[diesel(sql_type = BigInt)]
    ttft_sum_ms: i64,
    #[diesel(sql_type = BigInt)]
    ttft_count: i64,
}

#[derive(QueryableByName)]
struct TrendEdgeRow {
    #[diesel(sql_type = BigInt)]
    bucket_index: i64,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
}

fn segment_values(
    buckets: &[StatisticsBucketRange],
) -> Result<(Vec<String>, Vec<String>, Vec<String>), PersistenceError> {
    let mut minute = Vec::new();
    let mut day = Vec::new();
    let mut edges = Vec::new();
    for (index, bucket) in buckets.iter().enumerate() {
        let plan = ReadPlan::new(bucket.start_ms, bucket.end_ms)?;
        for (start, end) in plan.minutes {
            minute.push(format!(
                "({index},CAST({start} AS BIGINT),CAST({end} AS BIGINT))"
            ));
        }
        if let Some((start, end)) = plan.day {
            day.push(format!(
                "({index},CAST({start} AS BIGINT),CAST({end} AS BIGINT))"
            ));
        }
        for (start, end) in plan.edges {
            edges.push(format!(
                "({index},CAST({start} AS BIGINT),CAST({end} AS BIGINT))"
            ));
        }
    }
    Ok((minute, day, edges))
}

fn validate_buckets(
    from_ms: i64,
    to_ms: i64,
    buckets: &[StatisticsBucketRange],
) -> Result<(), PersistenceError> {
    if buckets.len() > 1_000 {
        return Err(PersistenceError::ParamInvalid(Some(
            "statistics trend exceeds 1,000 points".into(),
        )));
    }
    if buckets.is_empty() {
        return Ok(());
    }
    if buckets[0].start_ms != from_ms
        || buckets.last().is_none_or(|last| last.end_ms != to_ms)
        || buckets
            .iter()
            .any(|bucket| bucket.start_ms < 0 || bucket.end_ms <= bucket.start_ms)
        || buckets
            .windows(2)
            .any(|pair| pair[0].end_ms != pair[1].start_ms)
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "statistics trend buckets do not cover exact range".into(),
        )));
    }
    Ok(())
}

fn trend_row_totals(row: TrendRequestRow) -> Result<RequestTotals, PersistenceError> {
    rollup_totals(RequestSumRow {
        request_count: row.request_count,
        success_count: row.success_count,
        error_count: row.error_count,
        cancelled_count: row.cancelled_count,
        duration_sum_ms: row.duration_sum_ms,
        duration_count: row.duration_count,
        ttft_sum_ms: row.ttft_sum_ms,
        ttft_count: row.ttft_count,
    })
}

fn count(value: i64) -> Result<u64, PersistenceError> {
    u64::try_from(value).map_err(|_| {
        PersistenceError::DatabaseFatal(Some("negative statistics request count".into()))
    })
}

fn rollup_totals(row: RequestSumRow) -> Result<RequestTotals, PersistenceError> {
    let totals = RequestTotals {
        success_count: count(row.success_count)?,
        error_count: count(row.error_count)?,
        cancelled_count: count(row.cancelled_count)?,
        duration_ms: SumCount {
            sum: i128::from(row.duration_sum_ms),
            count: count(row.duration_count)?,
        },
        ttft_ms: SumCount {
            sum: i128::from(row.ttft_sum_ms),
            count: count(row.ttft_count)?,
        },
    };
    if totals
        .total_count()
        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?
        != count(row.request_count)?
    {
        return Err(PersistenceError::DatabaseFatal(Some(
            "statistics request rollup count mismatch".into(),
        )));
    }
    Ok(totals)
}

const STATUS_SQL: &str = "SELECT s.schema_epoch,s.status,s.upper_received_at,s.upper_request_record_id,s.cursor_received_at,s.cursor_request_record_id,s.last_success_at,s.updated_at AS rebuild_updated_at,(SELECT COUNT(*) FROM statistics_ingest_state i WHERE i.status='PENDING' AND i.schema_epoch=s.schema_epoch) AS pending_count,(SELECT COUNT(*) FROM statistics_ingest_state i WHERE i.status='AWAITING_USD' AND i.schema_epoch=s.schema_epoch) AS awaiting_usd_count,(SELECT MAX(i.ingested_at) FROM statistics_ingest_state i WHERE i.status IN ('INGESTED','AWAITING_USD') AND i.schema_epoch=s.schema_epoch) AS data_updated_at FROM statistics_rebuild_state s WHERE s.id=1";
const RESOURCES_SQL: &str = "SELECT (SELECT COUNT(*) FROM provider WHERE deleted_at IS NULL) AS providers,(SELECT COUNT(*) FROM model WHERE deleted_at IS NULL) AS models,(SELECT COUNT(*) FROM api_key WHERE deleted_at IS NULL) AS api_keys";
// SQLite binds named $n placeholders by first appearance, so $7 must precede $8.
const EDGE_COMPONENT_CLAUSE: &str = " AND (($6='GLOBAL' AND $7=0 AND $8=0) OR EXISTS (SELECT 1 FROM request_execution_component e LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE e.request_record_id=r.record_id AND ($6<>'PROVIDER' OR e.provider_id=$7) AND ($6<>'MODEL' OR e.model_id=$7) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0)))";
const RANK_SUM_FIELDS: &str = "COALESCE(CAST(SUM(r.request_count) AS BIGINT),0) AS request_count,COALESCE(CAST(SUM(r.success_count) AS BIGINT),0) AS success_count,COALESCE(CAST(SUM(r.error_count) AS BIGINT),0) AS error_count,COALESCE(CAST(SUM(r.cancelled_count) AS BIGINT),0) AS cancelled_count,COALESCE(CAST(SUM(r.duration_sum_ms) AS BIGINT),0) AS duration_sum_ms,COALESCE(CAST(SUM(r.duration_count) AS BIGINT),0) AS duration_count,COALESCE(CAST(SUM(r.ttft_sum_ms) AS BIGINT),0) AS ttft_sum_ms,COALESCE(CAST(SUM(r.ttft_count) AS BIGINT),0) AS ttft_count";

impl StatisticsRepository {
    pub async fn request_snapshot(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        filters: StatisticsFilters,
        money_metric: MoneyMetric,
        buckets: Vec<StatisticsBucketRange>,
        rank_limit: usize,
    ) -> Result<StatisticsRequestSnapshot, PersistenceError> {
        Self::request_snapshot_internal(
            database,
            from_ms,
            to_ms,
            filters,
            money_metric,
            buckets,
            rank_limit,
            false,
        )
        .await
    }

    pub async fn request_user_snapshot(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        filters: StatisticsFilters,
        money_metric: MoneyMetric,
        buckets: Vec<StatisticsBucketRange>,
        rank_limit: usize,
    ) -> Result<StatisticsRequestSnapshot, PersistenceError> {
        Self::request_snapshot_internal(
            database,
            from_ms,
            to_ms,
            filters,
            money_metric,
            buckets,
            rank_limit,
            true,
        )
        .await
    }

    async fn request_snapshot_internal(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        filters: StatisticsFilters,
        money_metric: MoneyMetric,
        buckets: Vec<StatisticsBucketRange>,
        rank_limit: usize,
        include_users: bool,
    ) -> Result<StatisticsRequestSnapshot, PersistenceError> {
        let plan = ReadPlan::new(from_ms, to_ms)?;
        if !(1..=10).contains(&rank_limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics rank limit".into(),
            )));
        }
        let rank_plan = plan.clone();
        let token_rank_plan = plan.clone();
        let money_rank_plan = plan.clone();
        validate_buckets(from_ms, to_ms, &buckets)?;
        let (minute_segments, day_segments, edge_segments) = segment_values(&buckets)?;
        let usage_plan = plan.clone();
        let money_plan = plan.clone();
        let money_kind = if money_metric == MoneyMetric::WalletDebit {
            StatisticsMoneyKind::WalletDebit
        } else {
            StatisticsMoneyKind::Valuation
        };
        let scope = ReadScope::new(filters)?;
        let statistics_epoch = statistics_epoch(database);
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<StatisticsRequestSnapshot, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    let status = diesel_async::RunQueryDsl::get_result::<SnapshotStatusRow>(diesel::sql_query(STATUS_SQL), &mut *conn).await.map_err(PersistenceError::from)?;
                    validate_statistics_epoch(statistics_epoch, status.schema_epoch)?;
                    let lifetime = diesel_async::RunQueryDsl::get_result::<LifetimeRow>(diesel::sql_query("SELECT request_count,success_count,error_count,cancelled_count,uncached_input_sum,cache_write_input_sum,cache_read_input_sum,output_sum,cache_ratio_read_sum,cache_ratio_input_sum,cache_ratio_valid_count FROM statistics_lifetime WHERE id=1"), &mut *conn).await.map_err(PersistenceError::from)?;
                    let resources = diesel_async::RunQueryDsl::get_result::<ResourceCountRow>(diesel::sql_query(RESOURCES_SQL), &mut *conn).await.map_err(PersistenceError::from)?;
                    let user_resources = if include_users {
                        let row = diesel_async::RunQueryDsl::get_result::<UserResourceCountRow>(diesel::sql_query("SELECT COUNT(*) AS users,COALESCE(SUM(CASE WHEN is_enabled THEN 1 ELSE 0 END),0) AS enabled_users FROM users"), &mut *conn).await.map_err(PersistenceError::from)?;
                        Some(StatisticsUserResourceCounts { users: row.users, enabled_users: row.enabled_users })
                    } else { None };
                    let snapshot_revision = format!("e{}:r{}:d{}",status.schema_epoch,status.rebuild_updated_at,status.data_updated_at.unwrap_or(0));
                    let projection = StatisticsProjectionStatus {
                        rebuild_status: status.status, schema_epoch: status.schema_epoch,
                        pending_count: status.pending_count, awaiting_usd_count: status.awaiting_usd_count,
                        cursor_received_at: status.cursor_received_at, cursor_request_record_id: status.cursor_request_record_id,
                        upper_received_at: status.upper_received_at, upper_request_record_id: status.upper_request_record_id,
                        last_success_at: status.last_success_at, data_updated_at: status.data_updated_at,
                    };
                    let mut requests = RequestTotals::default();
                    for (start,end) in plan.edges {
                        let key_sql = scope.request_key_index_sql("r.");
                        let query = format!("SELECT r.status,r.total_duration_ms,r.first_token_after_ms FROM request_record r WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5){EDGE_COMPONENT_CLAUSE} ORDER BY r.received_at,r.record_id");
                        let rows = diesel_async::RunQueryDsl::load::<PartialRequestRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(scope.scope_type)
                            .bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows {
                            let status = match row.status.as_str() {
                                "SUCCESS" => RequestRecordStatus::Success,
                                "ERROR" => RequestRecordStatus::Error,
                                "CANCELLED" => RequestRecordStatus::Cancelled,
                                _ => return Err(PersistenceError::DatabaseFatal(Some("invalid terminal statistics status".into()))),
                            };
                            requests.add(status,row.total_duration_ms,row.first_token_after_ms)
                                .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                    }
                    for (start,end,daily) in plan.minutes.into_iter().map(|(start,end)| (start,end,false)).chain(plan.day.into_iter().map(|(start,end)| (start,end,true))) {
                        let table = if daily { "statistics_request_day" } else { "statistics_request_minute" };
                        let key_sql = scope.api_key_index_sql("");
                        let query = format!("SELECT COALESCE(CAST(SUM(request_count) AS BIGINT),0) AS request_count,COALESCE(CAST(SUM(success_count) AS BIGINT),0) AS success_count,COALESCE(CAST(SUM(error_count) AS BIGINT),0) AS error_count,COALESCE(CAST(SUM(cancelled_count) AS BIGINT),0) AS cancelled_count,COALESCE(CAST(SUM(duration_sum_ms) AS BIGINT),0) AS duration_sum_ms,COALESCE(CAST(SUM(duration_count) AS BIGINT),0) AS duration_count,COALESCE(CAST(SUM(ttft_sum_ms) AS BIGINT),0) AS ttft_sum_ms,COALESCE(CAST(SUM(ttft_count) AS BIGINT),0) AS ttft_count FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7) AND ($8=0 OR (policy_signature & $8)<>0)");
                        let row = diesel_async::RunQueryDsl::get_result::<RequestSumRow>(diesel::sql_query(query)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        requests.merge(rollup_totals(row)?)
                            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                    }
                    let mut usage = TokenTotals::default();
                    for (start,end) in usage_plan.edges {
                        let key_sql = scope.request_key_index_sql("r.");
                        let query = format!("SELECT q.request_record_id,q.component_ordinal,q.direction,q.cache_kind,q.availability,q.quantity FROM request_record r JOIN request_usage_quantity q ON q.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) AND q.measure='TOKEN' AND q.modality='TEXT' AND q.purpose='STANDARD' AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY q.request_record_id,q.component_ordinal,q.quantity_ordinal");
                        let rows = diesel_async::RunQueryDsl::load::<PartialUsageLeafRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        usage.merge(partial_usage_totals(rows)?)
                            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                    }
                    for (start,end,daily) in usage_plan.minutes.into_iter().map(|(start,end)| (start,end,false)).chain(usage_plan.day.into_iter().map(|(start,end)| (start,end,true))) {
                        let table = if daily { "statistics_usage_day" } else { "statistics_usage_minute" };
                        let fields = USAGE_NUMERIC_COLUMNS.into_iter().map(|field| format!("COALESCE(CAST(SUM({field}) AS BIGINT),0) AS {field}")).collect::<Vec<_>>().join(",");
                        let policy_sql = scope.policy_sql();
                        let key_sql = scope.api_key_index_sql("");
                        let query = format!("SELECT {fields} FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7){policy_sql}");
                        let row = diesel_async::RunQueryDsl::get_result::<UsageSumRow>(diesel::sql_query(query)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation), &mut *conn).await.map_err(PersistenceError::from)?;
                        usage.merge(usage_totals_from_sum(row)?)
                            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                    }
                    let mut money = BTreeMap::<String, StatisticsMoneyTotals>::new();
                    for (start,end) in money_plan.edges {
                        let key_sql = scope.request_key_index_sql("r.");
                        let select = if money_kind == StatisticsMoneyKind::WalletDebit {
                            "SELECT c.billing_mode,c.status,s.account_currency_code AS currency_code,s.converted_amount_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN credit_settlement h ON h.request_record_id=r.record_id JOIN credit_settlement_component s ON s.request_record_id=r.record_id JOIN cost_component c ON c.request_record_id=s.request_record_id AND c.component_ordinal=s.component_ordinal JOIN request_execution_component e ON e.request_record_id=s.request_record_id AND e.component_ordinal=s.component_ordinal LEFT JOIN credit_transaction t ON t.request_record_id=r.record_id AND t.kind='COST_DEBIT' LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='WALLET_DEBIT' LEFT JOIN cost_usd_component u ON u.request_record_id=s.request_record_id AND u.component_ordinal=s.component_ordinal AND u.amount_kind='WALLET_DEBIT' WHERE s.converted_amount_picos IS NOT NULL AND (t.amount_picos<0 OR (h.status='SETTLED' AND h.converted_amount_picos=0))"
                        } else {
                            "SELECT c.billing_mode,c.status,c.currency_code,c.adjusted_subtotal_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN cost_component c ON c.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='VALUATION' LEFT JOIN cost_usd_component u ON u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' WHERE 1=1"
                        };
                        let query = format!("{select} AND r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) ORDER BY r.received_at,r.record_id,e.component_ordinal");
                        let rows = diesel_async::RunQueryDsl::load::<PartialMoneyRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for (currency,total) in partial_money_totals(rows,money_metric,money_kind)? {
                            money.entry(currency).or_default().add(total)?;
                        }
                    }
                    for (start,end,daily) in money_plan.minutes.into_iter().map(|(start,end)| (start,end,false)).chain(money_plan.day.into_iter().map(|(start,end)| (start,end,true))) {
                        let table = if daily { "statistics_money_day" } else { "statistics_money_minute" };
                        let fields = MONEY_NUMERIC_COLUMNS.into_iter().map(|field| field.to_owned()).collect::<Vec<_>>().join(",");
                        let policy_sql = scope.policy_sql();
                        let key_sql = scope.api_key_index_sql("");
                        let query = format!("SELECT policy,source_currency_code,{fields} FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7) AND amount_kind=$8{policy_sql} ORDER BY source_currency_code,policy");
                        let rows = diesel_async::RunQueryDsl::load::<MoneySumRow>(diesel::sql_query(query)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(money_kind.as_str()), &mut *conn).await.map_err(PersistenceError::from)?;
                        for (currency,total) in money_totals_from_sum_rows(rows,money_metric)? {
                            money.entry(currency).or_default().add(total)?;
                        }
                    }
                    money.retain(|_, total| *total != StatisticsMoneyTotals::default());
                    let mut request_trend = vec![RequestTotals::default();buckets.len()];
                    if !buckets.is_empty() {
                        for (table,segments) in [("statistics_request_minute",minute_segments.clone()),("statistics_request_day",day_segments.clone())] {
                            if segments.is_empty() { continue; }
                            let values = segments.join(",");
                            let key_sql = scope.api_key_index_sql("r.");
                            let query = format!("WITH segments(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(s.bucket_index AS BIGINT) AS bucket_index,COALESCE(CAST(SUM(r.request_count) AS BIGINT),0) AS request_count,COALESCE(CAST(SUM(r.success_count) AS BIGINT),0) AS success_count,COALESCE(CAST(SUM(r.error_count) AS BIGINT),0) AS error_count,COALESCE(CAST(SUM(r.cancelled_count) AS BIGINT),0) AS cancelled_count,COALESCE(CAST(SUM(r.duration_sum_ms) AS BIGINT),0) AS duration_sum_ms,COALESCE(CAST(SUM(r.duration_count) AS BIGINT),0) AS duration_count,COALESCE(CAST(SUM(r.ttft_sum_ms) AS BIGINT),0) AS ttft_sum_ms,COALESCE(CAST(SUM(r.ttft_count) AS BIGINT),0) AS ttft_count FROM segments s JOIN {table} r ON r.bucket_start_ms>=s.start_ms AND r.bucket_start_ms<s.end_ms WHERE r.scope_type=$1 AND r.scope_id=$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6=0 OR (r.policy_signature & $6)<>0) AND r.bucket_start_ms>=$7 AND r.bucket_start_ms<$8 GROUP BY s.bucket_index ORDER BY s.bucket_index");
                            let rows = diesel_async::RunQueryDsl::load::<TrendRequestRow>(diesel::sql_query(query)
                                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                                .bind::<Nullable<Text>,_>(scope.protocol)
                                .bind::<Nullable<Text>,_>(scope.operation)
                                .bind::<BigInt,_>(scope.policy_mask)
                                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut *conn).await.map_err(PersistenceError::from)?;
                            for row in rows {
                                let index = usize::try_from(row.bucket_index).map_err(|_| PersistenceError::DatabaseFatal(Some("invalid statistics trend bucket".into())))?;
                                let total = trend_row_totals(row)?;
                                request_trend.get_mut(index).ok_or_else(|| PersistenceError::DatabaseFatal(Some("out-of-range statistics trend bucket".into())))?
                                    .merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                            }
                        }
                        if !edge_segments.is_empty() {
                            let values = edge_segments.join(",");
                            let key_sql = scope.request_key_index_sql("r.");
                            let query = format!("WITH edges(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(b.bucket_index AS BIGINT) AS bucket_index,r.status,r.total_duration_ms,r.first_token_after_ms FROM edges b JOIN request_record r ON r.received_at>=b.start_ms AND r.received_at<b.end_ms WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5){EDGE_COMPONENT_CLAUSE} ORDER BY b.bucket_index,r.received_at,r.record_id");
                            let rows = diesel_async::RunQueryDsl::load::<TrendEdgeRow>(diesel::sql_query(query)
                                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                                .bind::<Nullable<Text>,_>(scope.protocol)
                                .bind::<Nullable<Text>,_>(scope.operation)
                                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                                .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                            for row in rows {
                                let index = usize::try_from(row.bucket_index).map_err(|_| PersistenceError::DatabaseFatal(Some("invalid statistics trend edge".into())))?;
                                let status = match row.status.as_str() {
                                    "SUCCESS" => RequestRecordStatus::Success,
                                    "ERROR" => RequestRecordStatus::Error,
                                    "CANCELLED" => RequestRecordStatus::Cancelled,
                                    _ => return Err(PersistenceError::DatabaseFatal(Some("invalid terminal statistics status".into()))),
                                };
                                request_trend.get_mut(index).ok_or_else(|| PersistenceError::DatabaseFatal(Some("out-of-range statistics trend edge".into())))?
                                    .add(status,row.total_duration_ms,row.first_token_after_ms).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                            }
                        }
                        let mut trend_total = RequestTotals::default();
                        for point in &request_trend {
                            trend_total.merge(*point).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                        if trend_total != requests {
                            return Err(PersistenceError::DatabaseFatal(Some("statistics request trend does not match exact total".into())));
                        }
                    }
                    let mut usage_trend = vec![TokenTotals::default();buckets.len()];
                    if !buckets.is_empty() {
                        for (table,segments) in [("statistics_usage_minute",minute_segments.clone()),("statistics_usage_day",day_segments.clone())] {
                            if segments.is_empty() { continue; }
                            let values = segments.join(",");
                            let fields = USAGE_NUMERIC_COLUMNS.into_iter().map(|field| format!("COALESCE(CAST(SUM(r.{field}) AS BIGINT),0) AS {field}")).collect::<Vec<_>>().join(",");
                            let key_sql = scope.api_key_index_sql("r.");
                            let policy_sql = scope.policy_sql();
                            let query = format!("WITH segments(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(s.bucket_index AS BIGINT) AS bucket_index,{fields} FROM segments s JOIN {table} r ON r.bucket_start_ms>=s.start_ms AND r.bucket_start_ms<s.end_ms WHERE r.scope_type=$1 AND r.scope_id=$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.protocol=$4) AND ($5 IS NULL OR r.operation=$5){policy_sql} AND r.bucket_start_ms>=$6 AND r.bucket_start_ms<$7 GROUP BY s.bucket_index ORDER BY s.bucket_index");
                            let rows = diesel_async::RunQueryDsl::load::<UsageTrendRow>(diesel::sql_query(query)
                                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                                .bind::<Nullable<Text>,_>(scope.protocol)
                                .bind::<Nullable<Text>,_>(scope.operation)
                                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut *conn).await.map_err(PersistenceError::from)?;
                            for row in rows {
                                let (index,total) = usage_trend_totals(row)?;
                                let index = usize::try_from(index).map_err(|_| PersistenceError::DatabaseFatal(Some("invalid statistics usage trend bucket".into())))?;
                                usage_trend.get_mut(index).ok_or_else(|| PersistenceError::DatabaseFatal(Some("out-of-range statistics usage trend bucket".into())))?
                                    .merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                            }
                        }
                        if !edge_segments.is_empty() {
                            let values = edge_segments.join(",");
                            let key_sql = scope.request_key_index_sql("r.");
                            let query = format!("WITH edges(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(b.bucket_index AS BIGINT) AS bucket_index,q.request_record_id,q.component_ordinal,q.direction,q.cache_kind,q.availability,q.quantity FROM edges b JOIN request_record r ON r.received_at>=b.start_ms AND r.received_at<b.end_ms JOIN request_usage_quantity q ON q.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) AND q.measure='TOKEN' AND q.modality='TEXT' AND q.purpose='STANDARD' AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY b.bucket_index,q.request_record_id,q.component_ordinal,q.quantity_ordinal");
                            let rows = diesel_async::RunQueryDsl::load::<UsageTrendLeafRow>(diesel::sql_query(query)
                                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                                .bind::<Nullable<Text>,_>(scope.protocol)
                                .bind::<Nullable<Text>,_>(scope.operation)
                                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                                .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                            for (index,total) in usage_trend_leaf_totals(rows)? {
                                let index = usize::try_from(index).map_err(|_| PersistenceError::DatabaseFatal(Some("invalid statistics usage trend edge".into())))?;
                                usage_trend.get_mut(index).ok_or_else(|| PersistenceError::DatabaseFatal(Some("out-of-range statistics usage trend edge".into())))?
                                    .merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                            }
                        }
                        let mut trend_total = TokenTotals::default();
                        for point in &usage_trend {
                            trend_total.merge(*point).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                        if trend_total != usage {
                            return Err(PersistenceError::DatabaseFatal(Some("statistics usage trend does not match exact total".into())));
                        }
                    }
                    let mut money_trend = vec![BTreeMap::<String,StatisticsMoneyTotals>::new();buckets.len()];
                    if !buckets.is_empty() {
                        for (table,segments) in [("statistics_money_minute",minute_segments.clone()),("statistics_money_day",day_segments.clone())] {
                            if segments.is_empty() { continue; }
                            let values = segments.join(",");
                            let fields = MONEY_NUMERIC_COLUMNS.into_iter().map(|field| format!("r.{field}")).collect::<Vec<_>>().join(",");
                            let key_sql = scope.api_key_index_sql("r.");
                            let policy_sql = scope.policy_sql();
                            let query = format!("WITH segments(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(s.bucket_index AS BIGINT) AS bucket_index,r.policy,r.source_currency_code,{fields} FROM segments s JOIN {table} r ON r.bucket_start_ms>=s.start_ms AND r.bucket_start_ms<s.end_ms WHERE r.scope_type=$1 AND r.scope_id=$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND r.amount_kind=$6{policy_sql} AND r.bucket_start_ms>=$7 AND r.bucket_start_ms<$8 ORDER BY s.bucket_index,r.source_currency_code,r.policy");
                            let rows = diesel_async::RunQueryDsl::load::<MoneyTrendRow>(diesel::sql_query(query)
                                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                                .bind::<Nullable<Text>,_>(scope.protocol)
                                .bind::<Nullable<Text>,_>(scope.operation)
                                .bind::<Text,_>(money_kind.as_str())
                                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut *conn).await.map_err(PersistenceError::from)?;
                            for row in rows {
                                let (index,currency,total) = money_trend_row_total(row,money_metric)?;
                                let index = usize::try_from(index).map_err(|_| PersistenceError::DatabaseFatal(Some("invalid statistics money trend bucket".into())))?;
                                money_trend.get_mut(index).ok_or_else(|| PersistenceError::DatabaseFatal(Some("out-of-range statistics money trend bucket".into())))?
                                    .entry(currency).or_default().add(total)?;
                            }
                        }
                        if !edge_segments.is_empty() {
                            let values = edge_segments.join(",");
                            let key_sql = scope.request_key_index_sql("r.");
                            let select = if money_kind == StatisticsMoneyKind::WalletDebit {
                                format!("WITH edges(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(b.bucket_index AS BIGINT) AS bucket_index,c.billing_mode,c.status,s.account_currency_code AS currency_code,s.converted_amount_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM edges b JOIN request_record r ON r.received_at>=b.start_ms AND r.received_at<b.end_ms JOIN credit_settlement h ON h.request_record_id=r.record_id JOIN credit_settlement_component s ON s.request_record_id=r.record_id JOIN cost_component c ON c.request_record_id=s.request_record_id AND c.component_ordinal=s.component_ordinal JOIN request_execution_component e ON e.request_record_id=s.request_record_id AND e.component_ordinal=s.component_ordinal LEFT JOIN credit_transaction t ON t.request_record_id=r.record_id AND t.kind='COST_DEBIT' LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='WALLET_DEBIT' LEFT JOIN cost_usd_component u ON u.request_record_id=s.request_record_id AND u.component_ordinal=s.component_ordinal AND u.amount_kind='WALLET_DEBIT' WHERE s.converted_amount_picos IS NOT NULL AND (t.amount_picos<0 OR (h.status='SETTLED' AND h.converted_amount_picos=0))")
                            } else {
                                format!("WITH edges(bucket_index,start_ms,end_ms) AS (VALUES {values}) SELECT CAST(b.bucket_index AS BIGINT) AS bucket_index,c.billing_mode,c.status,c.currency_code,c.adjusted_subtotal_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM edges b JOIN request_record r ON r.received_at>=b.start_ms AND r.received_at<b.end_ms JOIN cost_component c ON c.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='VALUATION' LEFT JOIN cost_usd_component u ON u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' WHERE 1=1")
                            };
                            let query = format!("{select} AND r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) ORDER BY b.bucket_index,r.received_at,r.record_id,e.component_ordinal");
                            let rows = diesel_async::RunQueryDsl::load::<MoneyTrendEdgeRow>(diesel::sql_query(query)
                                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                                .bind::<Nullable<Text>,_>(scope.protocol)
                                .bind::<Nullable<Text>,_>(scope.operation)
                                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                                .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                            for (index,totals) in money_trend_edge_totals(rows,money_metric,money_kind)? {
                                let index = usize::try_from(index).map_err(|_| PersistenceError::DatabaseFatal(Some("invalid statistics money trend edge".into())))?;
                                let point = money_trend.get_mut(index).ok_or_else(|| PersistenceError::DatabaseFatal(Some("out-of-range statistics money trend edge".into())))?;
                                for (currency,total) in totals {
                                    point.entry(currency).or_default().add(total)?;
                                }
                            }
                        }
                        let mut trend_total = BTreeMap::<String,StatisticsMoneyTotals>::new();
                        for point in &mut money_trend {
                            point.retain(|_,total| *total != StatisticsMoneyTotals::default());
                            for (currency,total) in point.iter() {
                                trend_total.entry(currency.clone()).or_default().add(*total)?;
                            }
                        }
                        trend_total.retain(|_,total| *total != StatisticsMoneyTotals::default());
                        if trend_total != money {
                            return Err(PersistenceError::DatabaseFatal(Some("statistics money trend does not match exact total".into())));
                        }
                    }
                    let mut model_rank_groups = BTreeMap::<i64,RankAccumulator>::new();
                    let mut api_key_rank_groups = BTreeMap::<i64,RankAccumulator>::new();
                    for (start,end,daily) in rank_plan.minutes.into_iter().map(|(start,end)| (start,end,false)).chain(rank_plan.day.into_iter().map(|(start,end)| (start,end,true))) {
                        let table = if daily { "statistics_request_day" } else { "statistics_request_minute" };
                        let owner_sql = scope.api_key_index_sql("r.");
                        let query = format!("SELECT r.scope_id AS group_id,MIN(r.scope_label) AS frozen_name,{RANK_SUM_FIELDS} FROM {table} r LEFT JOIN model m ON m.id=r.scope_id WHERE r.scope_type='MODEL' AND r.bucket_start_ms>=$1 AND r.bucket_start_ms<$2 AND ($3 IS NULL OR m.provider_id=$3) AND ($4 IS NULL OR r.scope_id=$4) AND ($5 IS NULL OR r.api_key_id=$5){owner_sql} AND ($6 IS NULL OR r.protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND ($8=0 OR (r.policy_signature & $8)<>0) GROUP BY r.scope_id ORDER BY r.scope_id");
                        let rows = diesel_async::RunQueryDsl::load::<RequestRankRollupRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(filters.provider_id)
                            .bind::<Nullable<BigInt>,_>(filters.model_id)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows { accumulate_request_rollup(&mut model_rank_groups,row)?; }
                        let key_sql = scope.api_key_index_sql("r.");
                        let query = format!("SELECT r.api_key_id AS group_id,'API KEY' AS frozen_name,{RANK_SUM_FIELDS} FROM {table} r WHERE r.scope_type=$1 AND r.scope_id=$2 AND r.bucket_start_ms>=$3 AND r.bucket_start_ms<$4 AND ($5 IS NULL OR r.api_key_id=$5){key_sql} AND ($6 IS NULL OR r.protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND ($8=0 OR (r.policy_signature & $8)<>0) GROUP BY r.api_key_id ORDER BY r.api_key_id");
                        let rows = diesel_async::RunQueryDsl::load::<RequestRankRollupRow>(diesel::sql_query(query)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows { accumulate_request_rollup(&mut api_key_rank_groups,row)?; }
                    }
                    for (start,end) in rank_plan.edges {
                        let owner_sql = scope.request_key_index_sql("r.");
                        let query = format!("SELECT e.model_id AS group_id,MIN(e.public_name) AS frozen_name,r.status,r.total_duration_ms,r.first_token_after_ms FROM request_record r JOIN request_execution_component e ON e.request_record_id=r.record_id LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR e.provider_id=$3) AND ($4 IS NULL OR e.model_id=$4) AND ($5 IS NULL OR r.api_key_id=$5){owner_sql} AND ($6 IS NULL OR r.downstream_protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) GROUP BY e.model_id,r.record_id,r.status,r.total_duration_ms,r.first_token_after_ms ORDER BY e.model_id,r.record_id");
                        let rows = diesel_async::RunQueryDsl::load::<RequestRankEdgeRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(filters.provider_id)
                            .bind::<Nullable<BigInt>,_>(filters.model_id)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows { accumulate_request_edge(&mut model_rank_groups,row)?; }
                        let key_sql = scope.request_key_index_sql("r.");
                        let query = format!("SELECT r.api_key_id AS group_id,'API KEY' AS frozen_name,r.status,r.total_duration_ms,r.first_token_after_ms FROM request_record r WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5){EDGE_COMPONENT_CLAUSE} ORDER BY r.api_key_id,r.received_at,r.record_id");
                        let rows = diesel_async::RunQueryDsl::load::<RequestRankEdgeRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows { accumulate_request_edge(&mut api_key_rank_groups,row)?; }
                    }
                    let mut request_ranks = finish_request_ranks(&model_rank_groups,&api_key_rank_groups,rank_limit)?;
                    let mut token_model_groups = BTreeMap::<i64,TokenTotals>::new();
                    let mut token_key_groups = BTreeMap::<i64,TokenTotals>::new();
                    for (start,end,daily) in token_rank_plan.minutes.into_iter().map(|(start,end)| (start,end,false)).chain(token_rank_plan.day.into_iter().map(|(start,end)| (start,end,true))) {
                        let table = if daily { "statistics_usage_day" } else { "statistics_usage_minute" };
                        let fields = USAGE_NUMERIC_COLUMNS.into_iter().map(|field| format!("COALESCE(CAST(SUM(r.{field}) AS BIGINT),0) AS {field}")).collect::<Vec<_>>().join(",");
                        let policy_sql = scope.policy_sql();
                        let owner_sql = scope.api_key_index_sql("r.");
                        let query = format!("SELECT CAST(r.scope_id AS BIGINT) AS bucket_index,{fields} FROM {table} r LEFT JOIN model m ON m.id=r.scope_id WHERE r.scope_type='MODEL' AND r.bucket_start_ms>=$1 AND r.bucket_start_ms<$2 AND ($3 IS NULL OR m.provider_id=$3) AND ($4 IS NULL OR r.scope_id=$4) AND ($5 IS NULL OR r.api_key_id=$5){owner_sql} AND ($6 IS NULL OR r.protocol=$6) AND ($7 IS NULL OR r.operation=$7){policy_sql} GROUP BY r.scope_id ORDER BY r.scope_id");
                        let rows = diesel_async::RunQueryDsl::load::<UsageTrendRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(filters.provider_id)
                            .bind::<Nullable<BigInt>,_>(filters.model_id)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows {
                            let (id,total)=usage_trend_totals(row)?;
                            token_model_groups.entry(id).or_default().merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                        let key_sql = scope.api_key_index_sql("r.");
                        let query = format!("SELECT CAST(r.api_key_id AS BIGINT) AS bucket_index,{fields} FROM {table} r WHERE r.scope_type=$1 AND r.scope_id=$2 AND r.bucket_start_ms>=$3 AND r.bucket_start_ms<$4 AND ($5 IS NULL OR r.api_key_id=$5){key_sql} AND ($6 IS NULL OR r.protocol=$6) AND ($7 IS NULL OR r.operation=$7){policy_sql} GROUP BY r.api_key_id ORDER BY r.api_key_id");
                        let rows = diesel_async::RunQueryDsl::load::<UsageTrendRow>(diesel::sql_query(query)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows {
                            let (id,total)=usage_trend_totals(row)?;
                            token_key_groups.entry(id).or_default().merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                    }
                    for (start,end) in token_rank_plan.edges {
                        let owner_sql = scope.request_key_index_sql("r.");
                        let query = format!("SELECT CAST(e.model_id AS BIGINT) AS bucket_index,q.request_record_id,q.component_ordinal,q.direction,q.cache_kind,q.availability,q.quantity FROM request_record r JOIN request_usage_quantity q ON q.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR e.provider_id=$3) AND ($4 IS NULL OR e.model_id=$4) AND ($5 IS NULL OR r.api_key_id=$5){owner_sql} AND ($6 IS NULL OR r.downstream_protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) AND q.measure='TOKEN' AND q.modality='TEXT' AND q.purpose='STANDARD' AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY e.model_id,q.request_record_id,q.component_ordinal,q.quantity_ordinal");
                        let rows = diesel_async::RunQueryDsl::load::<UsageTrendLeafRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(filters.provider_id)
                            .bind::<Nullable<BigInt>,_>(filters.model_id)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for (id,total) in usage_trend_leaf_totals(rows)? {
                            token_model_groups.entry(id).or_default().merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                        let key_sql=scope.request_key_index_sql("r.");
                        let query=format!("SELECT CAST(r.api_key_id AS BIGINT) AS bucket_index,q.request_record_id,q.component_ordinal,q.direction,q.cache_kind,q.availability,q.quantity FROM request_record r JOIN request_usage_quantity q ON q.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) AND q.measure='TOKEN' AND q.modality='TEXT' AND q.purpose='STANDARD' AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY r.api_key_id,q.request_record_id,q.component_ordinal,q.quantity_ordinal");
                        let rows = diesel_async::RunQueryDsl::load::<UsageTrendLeafRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for (id,total) in usage_trend_leaf_totals(rows)? {
                            token_key_groups.entry(id).or_default().merge(total).map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        }
                    }
                    let mut token_ranks = finish_token_ranks(&token_model_groups,&token_key_groups,rank_limit)?;
                    let mut money_model_groups = BTreeMap::<i64,BTreeMap<String,StatisticsMoneyTotals>>::new();
                    let mut money_key_groups = BTreeMap::<i64,BTreeMap<String,StatisticsMoneyTotals>>::new();
                    for (start,end,daily) in money_rank_plan.minutes.into_iter().map(|(start,end)| (start,end,false)).chain(money_rank_plan.day.into_iter().map(|(start,end)| (start,end,true))) {
                        let table = if daily { "statistics_money_day" } else { "statistics_money_minute" };
                        let fields = MONEY_NUMERIC_COLUMNS.into_iter().map(|field| format!("r.{field}")).collect::<Vec<_>>().join(",");
                        let policy_sql = scope.policy_sql();
                        let owner_sql = scope.api_key_index_sql("r.");
                        let query = format!("SELECT CAST(r.scope_id AS BIGINT) AS bucket_index,r.policy,r.source_currency_code,{fields} FROM {table} r LEFT JOIN model m ON m.id=r.scope_id WHERE r.scope_type='MODEL' AND r.bucket_start_ms>=$1 AND r.bucket_start_ms<$2 AND ($3 IS NULL OR m.provider_id=$3) AND ($4 IS NULL OR r.scope_id=$4) AND ($5 IS NULL OR r.api_key_id=$5){owner_sql} AND ($6 IS NULL OR r.protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND r.amount_kind=$8{policy_sql} ORDER BY r.scope_id,r.source_currency_code,r.policy");
                        let rows = diesel_async::RunQueryDsl::load::<MoneyTrendRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(filters.provider_id)
                            .bind::<Nullable<BigInt>,_>(filters.model_id)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(money_kind.as_str()), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows {
                            let (id,currency,total)=money_trend_row_total(row,money_metric)?;
                            money_model_groups.entry(id).or_default().entry(currency).or_default().add(total)?;
                        }
                        let key_sql = scope.api_key_index_sql("r.");
                        let query = format!("SELECT CAST(r.api_key_id AS BIGINT) AS bucket_index,r.policy,r.source_currency_code,{fields} FROM {table} r WHERE r.scope_type=$1 AND r.scope_id=$2 AND r.bucket_start_ms>=$3 AND r.bucket_start_ms<$4 AND ($5 IS NULL OR r.api_key_id=$5){key_sql} AND ($6 IS NULL OR r.protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND r.amount_kind=$8{policy_sql} ORDER BY r.api_key_id,r.source_currency_code,r.policy");
                        let rows = diesel_async::RunQueryDsl::load::<MoneyTrendRow>(diesel::sql_query(query)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(money_kind.as_str()), &mut *conn).await.map_err(PersistenceError::from)?;
                        for row in rows {
                            let (id,currency,total)=money_trend_row_total(row,money_metric)?;
                            money_key_groups.entry(id).or_default().entry(currency).or_default().add(total)?;
                        }
                    }
                    for (start,end) in money_rank_plan.edges {
                        let select = if money_kind == StatisticsMoneyKind::WalletDebit {
                            "SELECT CAST(e.model_id AS BIGINT) AS bucket_index,c.billing_mode,c.status,s.account_currency_code AS currency_code,s.converted_amount_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN credit_settlement h ON h.request_record_id=r.record_id JOIN credit_settlement_component s ON s.request_record_id=r.record_id JOIN cost_component c ON c.request_record_id=s.request_record_id AND c.component_ordinal=s.component_ordinal JOIN request_execution_component e ON e.request_record_id=s.request_record_id AND e.component_ordinal=s.component_ordinal LEFT JOIN credit_transaction t ON t.request_record_id=r.record_id AND t.kind='COST_DEBIT' LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='WALLET_DEBIT' LEFT JOIN cost_usd_component u ON u.request_record_id=s.request_record_id AND u.component_ordinal=s.component_ordinal AND u.amount_kind='WALLET_DEBIT' WHERE s.converted_amount_picos IS NOT NULL AND (t.amount_picos<0 OR (h.status='SETTLED' AND h.converted_amount_picos=0))"
                        } else {
                            "SELECT CAST(e.model_id AS BIGINT) AS bucket_index,c.billing_mode,c.status,c.currency_code,c.adjusted_subtotal_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN cost_component c ON c.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='VALUATION' LEFT JOIN cost_usd_component u ON u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' WHERE 1=1"
                        };
                        let owner_sql = scope.request_key_index_sql("r.");
                        let query=format!("{select} AND r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR e.provider_id=$3) AND ($4 IS NULL OR e.model_id=$4) AND ($5 IS NULL OR r.api_key_id=$5){owner_sql} AND ($6 IS NULL OR r.downstream_protocol=$6) AND ($7 IS NULL OR r.operation=$7) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) ORDER BY e.model_id,r.received_at,r.record_id,e.component_ordinal");
                        let rows = diesel_async::RunQueryDsl::load::<MoneyTrendEdgeRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(filters.provider_id)
                            .bind::<Nullable<BigInt>,_>(filters.model_id)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for (id,totals) in money_trend_edge_totals(rows,money_metric,money_kind)? {
                            for (currency,total) in totals {
                                money_model_groups.entry(id).or_default().entry(currency).or_default().add(total)?;
                            }
                        }
                        let select = if money_kind == StatisticsMoneyKind::WalletDebit {
                            "SELECT CAST(r.api_key_id AS BIGINT) AS bucket_index,c.billing_mode,c.status,s.account_currency_code AS currency_code,s.converted_amount_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN credit_settlement h ON h.request_record_id=r.record_id JOIN credit_settlement_component s ON s.request_record_id=r.record_id JOIN cost_component c ON c.request_record_id=s.request_record_id AND c.component_ordinal=s.component_ordinal JOIN request_execution_component e ON e.request_record_id=s.request_record_id AND e.component_ordinal=s.component_ordinal LEFT JOIN credit_transaction t ON t.request_record_id=r.record_id AND t.kind='COST_DEBIT' LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='WALLET_DEBIT' LEFT JOIN cost_usd_component u ON u.request_record_id=s.request_record_id AND u.component_ordinal=s.component_ordinal AND u.amount_kind='WALLET_DEBIT' WHERE s.converted_amount_picos IS NOT NULL AND (t.amount_picos<0 OR (h.status='SETTLED' AND h.converted_amount_picos=0))"
                        } else {
                            "SELECT CAST(r.api_key_id AS BIGINT) AS bucket_index,c.billing_mode,c.status,c.currency_code,c.adjusted_subtotal_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN cost_component c ON c.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='VALUATION' LEFT JOIN cost_usd_component u ON u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' WHERE 1=1"
                        };
                        let key_sql=scope.request_key_index_sql("r.");
                        let query=format!("{select} AND r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) ORDER BY r.api_key_id,r.received_at,r.record_id,e.component_ordinal");
                        let rows = diesel_async::RunQueryDsl::load::<MoneyTrendEdgeRow>(diesel::sql_query(query)
                            .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                            .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                            .bind::<Nullable<Text>,_>(scope.protocol)
                            .bind::<Nullable<Text>,_>(scope.operation)
                            .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                            .bind::<BigInt,_>(scope.policy_mask), &mut *conn).await.map_err(PersistenceError::from)?;
                        for (id,totals) in money_trend_edge_totals(rows,money_metric,money_kind)? {
                            for (currency,total) in totals {
                                money_key_groups.entry(id).or_default().entry(currency).or_default().add(total)?;
                            }
                        }
                    }
                    let user = if let Some(resources) = user_resources {
                        let mut key_ids = api_key_rank_groups.keys().chain(token_key_groups.keys()).chain(money_key_groups.keys()).copied().collect::<Vec<_>>();
                        key_ids.sort_unstable();key_ids.dedup();
                        let mut owners = Vec::with_capacity(key_ids.len());
                        for chunk in key_ids.chunks(500) {
                            let ids = chunk.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
                            let query = format!("SELECT k.id AS key_id,u.id AS user_id,u.nickname,CAST(CASE WHEN u.is_enabled THEN 1 ELSE 0 END AS BIGINT) AS enabled FROM api_key k JOIN users u ON u.id=k.user_id WHERE k.id IN ({ids})");
                            owners.extend(diesel_async::RunQueryDsl::load::<UserRankOwnerRow>(diesel::sql_query(query), &mut *conn).await.map_err(PersistenceError::from)?);
                        }
                        Some(StatisticsUserView { resources, ranks: finish_user_ranks(&api_key_rank_groups,&token_key_groups,&money_key_groups,&owners,rank_limit)? })
                    } else { None };
                    let mut money_ranks = finish_money_ranks(&money_model_groups,&money_key_groups,rank_limit)?;
                    let mut model_ids = model_name_ids(&request_ranks);
                    model_ids.extend(token_model_name_ids(&token_ranks));
                    model_ids.extend(money_model_name_ids(&money_ranks));
                    model_ids.sort_unstable();model_ids.dedup();
                    let models = if model_ids.is_empty() { Vec::new() } else {
                        let ids = model_ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
                        let query = format!("SELECT m.id,m.provider_id,m.current_public_name AS model_name,p.current_name AS provider_name,CAST(CASE WHEN m.deleted_at IS NOT NULL OR p.deleted_at IS NOT NULL THEN 1 ELSE 0 END AS BIGINT) AS deleted FROM model m LEFT JOIN provider p ON p.id=m.provider_id WHERE m.id IN ({ids})");
                        diesel_async::RunQueryDsl::load::<ModelRankNameRow>(diesel::sql_query(query), &mut *conn).await.map_err(PersistenceError::from)?
                    };
                    let mut key_ids = api_key_name_ids(&request_ranks);
                    key_ids.extend(token_api_key_name_ids(&token_ranks));
                    key_ids.extend(money_api_key_name_ids(&money_ranks));
                    key_ids.sort_unstable();key_ids.dedup();
                    let keys = if key_ids.is_empty() { Vec::new() } else {
                        let ids = key_ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
                        let query = format!("SELECT id,current_name AS name,CAST(CASE WHEN deleted_at IS NOT NULL THEN 1 ELSE 0 END AS BIGINT) AS deleted FROM api_key WHERE id IN ({ids})");
                        diesel_async::RunQueryDsl::load::<ApiKeyRankNameRow>(diesel::sql_query(query), &mut *conn).await.map_err(PersistenceError::from)?
                    };
                    let missing_model_ids = model_ids.iter().copied().filter(|id| !models.iter().any(|row| row.id == *id)).collect::<Vec<_>>();
                    let frozen_models = if missing_model_ids.is_empty() { Vec::new() } else {
                        let ids = missing_model_ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
                        let query = format!("SELECT id,name FROM (SELECT scope_id AS id,scope_label AS name,ROW_NUMBER() OVER (PARTITION BY scope_id ORDER BY bucket_start_ms DESC) AS name_rank FROM statistics_request_day WHERE scope_type='MODEL' AND scope_id IN ({ids})) ranked WHERE name_rank=1");
                        diesel_async::RunQueryDsl::load::<FrozenRankNameRow>(diesel::sql_query(query), &mut *conn).await.map_err(PersistenceError::from)?
                    };
                    let missing_key_ids = key_ids.iter().copied().filter(|id| !keys.iter().any(|row| row.id == *id)).collect::<Vec<_>>();
                    let frozen_keys = if missing_key_ids.is_empty() { Vec::new() } else {
                        let ids = missing_key_ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
                        let query = format!("SELECT id,name FROM (SELECT api_key_id AS id,name,ROW_NUMBER() OVER (PARTITION BY api_key_id ORDER BY version_no DESC) AS name_rank FROM api_key_version WHERE api_key_id IN ({ids})) ranked WHERE name_rank=1");
                        diesel_async::RunQueryDsl::load::<FrozenRankNameRow>(diesel::sql_query(query), &mut *conn).await.map_err(PersistenceError::from)?
                    };
                    apply_frozen_names(&mut request_ranks,&mut token_ranks,&mut money_ranks,&frozen_models,&frozen_keys);
                    apply_current_names(&mut request_ranks,&models,&keys);
                    apply_token_names(&mut token_ranks,&models,&keys);
                    apply_money_names(&mut money_ranks,&models,&keys);
                    Ok(StatisticsRequestSnapshot {
                        projection,
                        lifetime: lifetime.into(),
                        resources: StatisticsResourceCounts { providers: resources.providers, models: resources.models, api_keys: resources.api_keys },
                        requests,
                        request_trend,
                        usage,
                        usage_trend,
                        money_metric,
                        money,
                        money_trend,
                        request_ranks,
                        token_ranks,
                        money_ranks,
                        user,
                        snapshot_revision,
                    })
                }).await
            })
        })).await
    }
}
