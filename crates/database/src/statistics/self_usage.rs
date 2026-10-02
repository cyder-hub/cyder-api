//! A single, subject-bound repeatable snapshot for personal usage and history.

use super::{
    STATISTICS_SCHEMA_EPOCH, StatisticsBucketRange, StatisticsProjectionStatus,
    StatisticsRepository, statistics_epoch, validate_statistics_epoch,
};
use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};
use cyder_domain::{
    credit::AccountCurrency,
    enums::RequestOperation,
    statistics::self_statistics::{SelfStatisticsGroup, SelfStatisticsModelFilter},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

mod aggregate;
mod edge_sql;
mod history;
#[cfg(any(test, feature = "test-support"))]
mod query_plans;
mod read_hook;
mod sql;
mod types;
use aggregate::{AggregateRow, aggregate_fields, request_count_order};
use read_hook::ReadHook;
#[cfg(any(test, feature = "test-support"))]
pub use read_hook::StatisticsSelfReadBarrier;
pub use types::*;

#[derive(QueryableByName)]
struct AmountCurrencyRow {
    #[diesel(sql_type=Text)]
    currency_code: String,
}

#[derive(QueryableByName)]
struct SumRow {
    #[diesel(embed)]
    sums: AggregateRow,
    #[diesel(sql_type=BigInt)]
    integrity_failures: i64,
}

#[derive(QueryableByName)]
struct TrendRow {
    #[diesel(sql_type=BigInt)]
    bucket_index: i64,
    #[diesel(embed)]
    total: SumRow,
}

#[derive(QueryableByName)]
struct GroupRow {
    #[diesel(sql_type=Text)]
    group_kind: String,
    #[diesel(sql_type=BigInt)]
    group_id: i64,
    #[diesel(sql_type=Nullable<Text>)]
    group_name: Option<String>,
    #[diesel(embed)]
    total: SumRow,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    total: i64,
}

#[derive(QueryableByName)]
struct OptionRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    name: String,
}

#[derive(QueryableByName)]
struct ProjectionRow {
    #[diesel(sql_type=BigInt)]
    schema_epoch: i64,
    #[diesel(sql_type=Text)]
    status: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    upper_received_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    upper_request_record_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    cursor_received_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    cursor_request_record_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    last_success_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pending_count: i64,
    #[diesel(sql_type=BigInt)]
    awaiting_usd_count: i64,
    #[diesel(sql_type=BigInt)]
    personal_pending_count: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    data_updated_at: Option<i64>,
}

fn projection_sql() -> String {
    let epoch = STATISTICS_SCHEMA_EPOCH;
    // PENDING is bounded by the existing discovery index. Ownership, range and
    // filters are applied before these counts can appear in a personal read.
    format!(
        r#"WITH {},owned_work AS (
      SELECT i.family,i.amount_kind,i.status
      FROM params p JOIN statistics_ingest_state i ON i.schema_epoch={epoch} AND i.status IN ('PENDING','AWAITING_USD')
      JOIN request_record r ON r.record_id=i.request_record_id AND r.user_id=p.user_id AND r.received_at>=p.from_ms AND r.received_at<p.to_ms
      LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'
      WHERE (p.api_key_id IS NULL OR r.api_key_id=p.api_key_id)
        AND (p.primary_model_id IS NULL OR e.model_id=p.primary_model_id)
        AND (p.logical_model_id IS NULL OR r.logical_model_id=p.logical_model_id)
        AND (p.operation IS NULL OR r.operation=p.operation)
    ) SELECT s.schema_epoch,s.status,s.upper_received_at,s.upper_request_record_id,s.cursor_received_at,s.cursor_request_record_id,s.last_success_at,
      (SELECT CAST(COUNT(*) AS BIGINT) FROM owned_work WHERE status='PENDING') AS pending_count,
      (SELECT CAST(COUNT(*) AS BIGINT) FROM owned_work WHERE status='AWAITING_USD') AS awaiting_usd_count,
      (SELECT CAST(COUNT(*) AS BIGINT) FROM owned_work WHERE status='PENDING' AND (family IN ('REQUEST','USAGE') OR (family='MONEY' AND amount_kind='WALLET_SOURCE'))) AS personal_pending_count,
      (SELECT MAX(d.updated_at) FROM params p JOIN statistics_self_day d ON d.user_id=p.user_id AND d.bucket_start_ms>=p.from_ms-(p.from_ms%86400000) AND d.bucket_start_ms<p.to_ms WHERE (p.api_key_id IS NULL OR d.api_key_id=p.api_key_id) AND (p.primary_model_id IS NULL OR d.primary_model_id=p.primary_model_id) AND (p.logical_model_id IS NULL OR d.logical_model_id=p.logical_model_id) AND (p.operation IS NULL OR d.operation=p.operation)) AS data_updated_at
    FROM params p JOIN users u ON u.id=p.user_id JOIN statistics_rebuild_state s ON s.id=1"#,
        sql::PARAMS_SQL
    )
}

impl ProjectionRow {
    fn scan_complete(&self) -> bool {
        self.status == "COMPLETED"
            || (self.status == "RUNNING"
                && self.upper_received_at.is_some()
                && self.upper_received_at == self.cursor_received_at
                && self.upper_request_record_id == self.cursor_request_record_id)
    }
    fn projection(self) -> StatisticsProjectionStatus {
        StatisticsProjectionStatus {
            rebuild_status: self.status,
            schema_epoch: self.schema_epoch,
            pending_count: self.pending_count,
            awaiting_usd_count: self.awaiting_usd_count,
            cursor_received_at: self.cursor_received_at,
            cursor_request_record_id: self.cursor_request_record_id,
            upper_received_at: self.upper_received_at,
            upper_request_record_id: self.upper_request_record_id,
            last_success_at: self.last_success_at,
            data_updated_at: self.data_updated_at,
        }
    }
}

impl SumRow {
    fn totals(
        self,
        currency: AccountCurrency,
    ) -> Result<cyder_domain::statistics::self_statistics::SelfStatisticsTotals, PersistenceError>
    {
        if self.integrity_failures != 0 {
            return Err(integrity("invalid source or projection contribution"));
        }
        self.sums.totals(currency)
    }
}

impl GroupRow {
    fn item(self, currency: AccountCurrency) -> Result<StatisticsSelfGroupRow, PersistenceError> {
        let group = match (self.group_kind.as_str(), self.group_id) {
            ("PHYSICAL", id) if id > 0 => SelfStatisticsGroup::Physical(id),
            ("LOGICAL", id) if id > 0 => SelfStatisticsGroup::Logical(id),
            ("PHYSICAL_DIRECT", 0) => SelfStatisticsGroup::PhysicalDirect,
            ("UNKNOWN", 0) => SelfStatisticsGroup::Unknown,
            _ => return Err(integrity("invalid personal model group")),
        };
        Ok(StatisticsSelfGroupRow {
            group,
            name: self.group_name,
            totals: self.total.totals(currency)?,
        })
    }
}

impl OptionRow {
    fn item(
        self,
        kind: StatisticsSelfOptionKind,
    ) -> Result<StatisticsSelfHistoryOption, PersistenceError> {
        let identity = match kind {
            StatisticsSelfOptionKind::Physical => StatisticsSelfOptionIdentity::Physical(self.id),
            StatisticsSelfOptionKind::Logical => StatisticsSelfOptionIdentity::Logical(self.id),
            StatisticsSelfOptionKind::ApiKey => StatisticsSelfOptionIdentity::ApiKey(self.id),
            StatisticsSelfOptionKind::Operation => StatisticsSelfOptionIdentity::Operation(
                RequestOperation::ALL
                    .into_iter()
                    .find(|operation| operation.as_str() == self.name)
                    .ok_or_else(|| integrity("unknown historical operation"))?,
            ),
        };
        Ok(StatisticsSelfHistoryOption {
            identity,
            name: self.name,
        })
    }
}

fn integrity(message: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("personal statistics integrity: {message}")))
}

fn relation(buckets: &[StatisticsBucketRange]) -> Result<String, PersistenceError> {
    let segments = sql::SegmentSql::new(buckets)?.cte();
    let edges = edge_sql::edge_ctes();
    let minute = sql::rollup_arm("statistics_self_minute", "MINUTE");
    let day = sql::rollup_arm("statistics_self_day", "DAY");
    let facts = edge_sql::edge_arm();
    let pending = edge_sql::pending_wallet_rollup_arm();
    // Query validation precedes SQL construction. Values are bound in params;
    // only validated integer segment coordinates are generated into VALUES.
    Ok(format!(
        "WITH {},{segments},{edges},data AS ({minute} UNION ALL {day} UNION ALL {facts} UNION ALL {pending})",
        sql::PARAMS_SQL
    ))
}

fn sum_select() -> String {
    format!(
        "{},COALESCE(MAX(d.integrity_failures),CAST(0 AS BIGINT)) AS integrity_failures",
        aggregate_fields("d")
    )
}

fn group_cte(base: &str, logical: bool) -> String {
    let (kind, id, label) = sql::group_expressions(logical);
    format!(
        "{base},tagged AS (SELECT d.*,{kind} AS group_kind,{id} AS group_id,{label} AS group_name FROM data d),grouped AS (SELECT d.group_kind,d.group_id,{} FROM tagged d GROUP BY d.group_kind,d.group_id),names AS (SELECT group_kind,group_id,group_name,ROW_NUMBER() OVER (PARTITION BY group_kind,group_id ORDER BY label_received_at DESC,label_request_record_id DESC) AS label_order FROM tagged WHERE group_name IS NOT NULL)",
        sum_select()
    )
}

macro_rules! bind_usage {
    ($sql:expr,$query:expr,$currency:expr) => {{
        let (physical, logical) = match $query.filters.model {
            Some(SelfStatisticsModelFilter::Physical { id }) => (Some(id), None),
            Some(SelfStatisticsModelFilter::Logical { id }) => (None, Some(id)),
            None => (None, None),
        };
        diesel::sql_query($sql)
            .bind::<BigInt, _>($query.user_id)
            .bind::<BigInt, _>($query.from_ms)
            .bind::<BigInt, _>($query.to_ms)
            .bind::<Nullable<BigInt>, _>($query.filters.api_key_id)
            .bind::<Nullable<BigInt>, _>(physical)
            .bind::<Nullable<BigInt>, _>(logical)
            .bind::<Nullable<Text>, _>($query.filters.operation.map(RequestOperation::as_str))
            .bind::<Text, _>($currency.as_str())
    }};
}

macro_rules! bind_history {
    ($sql:expr,$query:expr,$search:expr) => {{
        diesel::sql_query($sql)
            .bind::<BigInt, _>($query.user_id)
            .bind::<BigInt, _>($query.from_ms)
            .bind::<BigInt, _>($query.to_ms)
            .bind::<Text, _>($search)
    }};
}

impl StatisticsRepository {
    pub async fn self_usage_snapshot(
        database: &DatabaseRuntime,
        query: StatisticsSelfUsageQuery,
    ) -> Result<StatisticsSelfUsageSnapshot, PersistenceError> {
        Self::self_usage_snapshot_inner(database, query, ReadHook::default()).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn self_usage_snapshot_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsSelfUsageQuery,
        barrier: StatisticsSelfReadBarrier,
    ) -> Result<StatisticsSelfUsageSnapshot, PersistenceError> {
        Self::self_usage_snapshot_inner(database, query, barrier.into()).await
    }

    async fn self_usage_snapshot_inner(
        database: &DatabaseRuntime,
        query: StatisticsSelfUsageQuery,
        hook: ReadHook,
    ) -> Result<StatisticsSelfUsageSnapshot, PersistenceError> {
        query.validate()?;
        if statistics_epoch(database) != STATISTICS_SCHEMA_EPOCH {
            return Err(integrity("personal usage requires the current schema"));
        }
        let whole = [StatisticsBucketRange {
            start_ms: query.from_ms,
            end_ms: query.to_ms,
        }];
        let whole_relation = relation(&whole)?;
        let trend_relation = relation(&query.buckets)?;
        let sum_fields = sum_select();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<StatisticsSelfUsageSnapshot, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn
                        ).await.map_err(PersistenceError::from)?;
                    }
                    // This first read establishes the SQLite/PG snapshot before
                    // any state, labels, edge facts or aggregate statements.
                    let currency = diesel_async::RunQueryDsl::get_result::<AmountCurrencyRow>(diesel::sql_query(
                        "SELECT a.currency_code FROM credit_account a JOIN users u ON u.id=a.user_id WHERE a.user_id=$1"
                    ).bind::<BigInt, _>(query.user_id), &mut *conn)
                        .await.map_err(PersistenceError::from)?.currency_code.parse::<AccountCurrency>()
                        .map_err(|_| integrity("unknown User wallet currency"))?;
                    hook.after_first_read().await;
                    let state = diesel_async::RunQueryDsl::get_result::<ProjectionRow>(
                        bind_usage!(projection_sql(), query, currency), &mut *conn
                    ).await.map_err(PersistenceError::from)?;
                    validate_statistics_epoch(STATISTICS_SCHEMA_EPOCH, state.schema_epoch)?;
                    let coverage_complete = state.scan_complete() && state.personal_pending_count == 0;
                    let summary = diesel_async::RunQueryDsl::get_result::<SumRow>(
                        bind_usage!(format!("{whole_relation} SELECT {sum_fields} FROM data d"), query, currency), &mut *conn
                    ).await.map_err(PersistenceError::from)?.totals(currency)?;
                    let zero = cyder_domain::statistics::self_statistics::SelfStatisticsTotals {
                        wallet: cyder_domain::statistics::self_statistics::SelfStatisticsWalletTotals {
                            currency: Some(currency), ..Default::default()
                        }, ..Default::default()
                    };
                    let mut trend = vec![zero; query.buckets.len()];
                    let points = diesel_async::RunQueryDsl::load::<TrendRow>(bind_usage!(format!(
                        "{trend_relation} SELECT d.bucket_index,{sum_fields} FROM data d GROUP BY d.bucket_index ORDER BY d.bucket_index"
                    ), query, currency), &mut *conn).await.map_err(PersistenceError::from)?;
                    for row in points {
                        let index = usize::try_from(row.bucket_index).map_err(|_| integrity("negative display bucket"))?;
                        let point = trend.get_mut(index).ok_or_else(|| integrity("display bucket outside planned range"))?;
                        *point = row.total.totals(currency)?;
                    }
                    let mut pages = Vec::with_capacity(2);
                    for (logical, page) in [(false, query.physical_page), (true, query.logical_page)] {
                        let cte = group_cte(&whole_relation, logical);
                        let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                            bind_usage!(format!("{cte} SELECT CAST(COUNT(*) AS BIGINT) AS total FROM grouped"), query, currency), &mut *conn
                        ).await.map_err(PersistenceError::from)?.total;
                        let rows = diesel_async::RunQueryDsl::load::<GroupRow>(bind_usage!(format!(
                            "{cte} SELECT g.*,n.group_name FROM grouped g LEFT JOIN names n ON n.group_kind=g.group_kind AND n.group_id=g.group_id AND n.label_order=1 ORDER BY {},g.group_kind,g.group_id LIMIT $9 OFFSET $10",
                            request_count_order("g")
                        ), query, currency).bind::<BigInt, _>(page.limit).bind::<BigInt, _>(page.offset), &mut *conn)
                            .await.map_err(PersistenceError::from)?;
                        let items = rows.into_iter().map(|row| row.item(currency)).collect::<Result<Vec<_>, _>>()?;
                        pages.push(StatisticsSelfGroupsPage { items, total, page });
                    }
                    if coverage_complete {
                        let covered = summary.wallet.known_requests.checked_add(summary.wallet.unknown_requests)
                            .and_then(|count| count.checked_add(summary.wallet.pending_requests))
                            .ok_or_else(|| integrity("wallet coverage overflow"))?;
                        let requests = summary.requests.total_count().map_err(|_| integrity("request count overflow"))?;
                        if covered != requests || summary.wallet.pending_requests != 0 {
                            return Err(integrity("completed personal coverage does not match request count"));
                        }
                    }
                    let snapshot_revision = format!("e{}:u{}:s{}:d{}:p{}:a{}", state.schema_epoch,
                        query.user_id, state.status, state.data_updated_at.unwrap_or(0), state.pending_count, state.awaiting_usd_count);
                    let logical = pages.pop().unwrap();
                    let physical = pages.pop().unwrap();
                    Ok(StatisticsSelfUsageSnapshot {
                        projection: state.projection(), snapshot_revision, coverage_complete,
                        wallet_currency: currency, totals: summary, trend, physical, logical,
                    })
                }).await
            })
        })).await
    }

    pub async fn self_history_options(
        database: &DatabaseRuntime,
        query: StatisticsSelfHistoryOptionsQuery,
    ) -> Result<StatisticsSelfHistoryOptionsPage, PersistenceError> {
        Self::self_history_options_inner(database, query, ReadHook::default()).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn self_history_options_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsSelfHistoryOptionsQuery,
        barrier: StatisticsSelfReadBarrier,
    ) -> Result<StatisticsSelfHistoryOptionsPage, PersistenceError> {
        Self::self_history_options_inner(database, query, barrier.into()).await
    }

    async fn self_history_options_inner(
        database: &DatabaseRuntime,
        query: StatisticsSelfHistoryOptionsQuery,
        hook: ReadHook,
    ) -> Result<StatisticsSelfHistoryOptionsPage, PersistenceError> {
        query.validate()?;
        if statistics_epoch(database) != STATISTICS_SCHEMA_EPOCH {
            return Err(integrity("personal history requires the current schema"));
        }
        let cte = history::options_cte(query.kind);
        let search = history::search_pattern(&query.search);
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<StatisticsSelfHistoryOptionsPage, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn
                        ).await.map_err(PersistenceError::from)?;
                    }
                    let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                        bind_history!(format!("{cte} SELECT CAST(COUNT(*) AS BIGINT) AS total FROM named"), query, &search), &mut *conn
                    ).await.map_err(PersistenceError::from)?.total;
                    hook.after_first_read().await;
                    let rows = diesel_async::RunQueryDsl::load::<OptionRow>(
                        bind_history!(format!("{cte} SELECT id,name FROM named ORDER BY id,name LIMIT $5 OFFSET $6"), query, &search)
                            .bind::<BigInt, _>(query.page.limit).bind::<BigInt, _>(query.page.offset), &mut *conn
                    ).await.map_err(PersistenceError::from)?;
                    let items = rows.into_iter().map(|row| row.item(query.kind)).collect::<Result<Vec<_>, _>>()?;
                    Ok(StatisticsSelfHistoryOptionsPage { items, total, page: query.page })
                }).await
            })
        })).await
    }
}
