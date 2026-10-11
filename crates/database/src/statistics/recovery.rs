//! Durable projection discovery and bounded history traversal. The cursor is
//! over retained request identity, never over the wall clock of a worker tick.

use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Nullable, Text},
};

use super::{
    DatabaseRuntime, DatabaseWorkload, PersistenceError, StatisticsIngestOutcome,
    StatisticsMoneyKind, StatisticsRepository, async_db_execute, statistics_epoch,
    validate_statistics_epoch,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsPendingItem {
    pub request_record_id: i64,
    pub family: String,
    pub amount_kind: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StatisticsRequestCursor {
    pub received_at: i64,
    pub request_record_id: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsPendingRequest {
    pub cursor: StatisticsRequestCursor,
    pub pending_count: usize,
    pub request_pending: bool,
}
#[derive(QueryableByName)]
struct PendingRequestRow {
    #[diesel(sql_type=BigInt)]
    received_at: i64,
    #[diesel(sql_type=BigInt)]
    request_record_id: i64,
    #[diesel(sql_type=BigInt)]
    pending_count: i64,
    #[diesel(sql_type=BigInt)]
    request_pending: i64,
}
#[derive(QueryableByName)]
struct RequestWatermarkRow {
    #[diesel(sql_type=BigInt)]
    received_at: i64,
    #[diesel(sql_type=BigInt)]
    request_record_id: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsRebuildProgress {
    pub scanned: usize,
    pub reached_upper_bound: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsProjectionStatus {
    pub rebuild_status: String,
    pub schema_epoch: i64,
    pub pending_count: i64,
    pub awaiting_usd_count: i64,
    pub cursor_received_at: Option<i64>,
    pub cursor_request_record_id: Option<i64>,
    pub upper_received_at: Option<i64>,
    pub upper_request_record_id: Option<i64>,
    pub last_success_at: Option<i64>,
    pub data_updated_at: Option<i64>,
}

impl StatisticsProjectionStatus {
    pub fn mode(&self) -> &'static str {
        if self.rebuild_status != "COMPLETED" {
            "BUILDING"
        } else if self.pending_count > 0 || self.awaiting_usd_count > 0 {
            "LAGGING"
        } else {
            "READY"
        }
    }
}

#[derive(QueryableByName)]
struct PendingRow {
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
    #[diesel(sql_type = Text)]
    family: String,
    #[diesel(sql_type = Text)]
    amount_kind: String,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(QueryableByName)]
struct ProjectionStatusRow {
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
    pending_count: i64,
    #[diesel(sql_type = BigInt)]
    awaiting_usd_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    data_updated_at: Option<i64>,
}

#[derive(QueryableByName)]
struct CursorRow {
    #[diesel(sql_type = BigInt)]
    received_at: i64,
    #[diesel(sql_type = BigInt)]
    record_id: i64,
    #[diesel(sql_type = Binary)]
    evidence_content_sha256: Vec<u8>,
}

#[derive(QueryableByName)]
struct RebuildRow {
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
}

impl StatisticsRepository {
    /// Pending requests are deduplicated before LIMIT. Six marker families per
    /// request keep 833 candidates within the existing 5000-marker work bound.
    pub async fn pending_requests_page(
        database: &DatabaseRuntime,
        after: Option<StatisticsRequestCursor>,
        upper: Option<StatisticsRequestCursor>,
        limit: usize,
    ) -> Result<Vec<StatisticsPendingRequest>, PersistenceError> {
        if !(1..=833).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid pending request limit".into(),
            )));
        }
        let epoch = statistics_epoch(database);
        let limit = limit as i64;
        database.run_db(DatabaseWorkload::Background,move|connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                let rows=diesel_async::RunQueryDsl::load::<PendingRequestRow>(diesel::sql_query("SELECT r.received_at,r.record_id AS request_record_id,COUNT(*) AS pending_count,CAST(MAX(CASE WHEN i.family='REQUEST' THEN 1 ELSE 0 END) AS BIGINT) AS request_pending FROM request_record r JOIN statistics_ingest_state i ON i.request_record_id=r.record_id WHERE i.schema_epoch=$1 AND i.status='PENDING' AND ($2 IS NULL OR r.received_at>$2 OR (r.received_at=$2 AND r.record_id>$3)) AND ($4 IS NULL OR r.received_at<$4 OR (r.received_at=$4 AND r.record_id<=$5)) GROUP BY r.received_at,r.record_id ORDER BY r.received_at,r.record_id LIMIT $6")
                    .bind::<BigInt,_>(epoch).bind::<Nullable<BigInt>,_>(after.map(|c|c.received_at)).bind::<Nullable<BigInt>,_>(after.map(|c|c.request_record_id)).bind::<Nullable<BigInt>,_>(upper.map(|c|c.received_at)).bind::<Nullable<BigInt>,_>(upper.map(|c|c.request_record_id)).bind::<BigInt,_>(limit),&mut **conn).await.map_err(PersistenceError::from)?;
                rows.into_iter().map(|r|{
                    if !(1..=6).contains(&r.pending_count) {return Err(PersistenceError::DatabaseFatal(Some("invalid pending marker count".into())));}
                    Ok(StatisticsPendingRequest{cursor:StatisticsRequestCursor{received_at:r.received_at,request_record_id:r.request_record_id},pending_count:r.pending_count as usize,request_pending:r.request_pending!=0})
                }).collect()
            })
        })).await
    }
    pub async fn request_discovery_watermark(
        database: &DatabaseRuntime,
    ) -> Result<Option<StatisticsRequestCursor>, PersistenceError> {
        database.run_db(DatabaseWorkload::Background,move|connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                diesel_async::RunQueryDsl::get_result::<RequestWatermarkRow>(diesel::sql_query("SELECT received_at,record_id AS request_record_id FROM request_record ORDER BY received_at DESC,record_id DESC LIMIT 1"),&mut **conn).await.optional().map(|r|r.map(|r|StatisticsRequestCursor{received_at:r.received_at,request_record_id:r.request_record_id})).map_err(PersistenceError::from)
            })
        })).await
    }
    pub async fn pending_items_for_request(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<StatisticsPendingItem>, PersistenceError> {
        if request_record_id <= 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics pending request".into(),
            )));
        }
        let statistics_epoch = statistics_epoch(database);
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::load::<PendingRow>(diesel::sql_query(format!("SELECT request_record_id,family,amount_kind FROM statistics_ingest_state WHERE request_record_id=$1 AND status='PENDING' AND schema_epoch={statistics_epoch} ORDER BY family,amount_kind"))
                    .bind::<BigInt,_>(request_record_id), &mut **conn).await.map(|rows| rows.into_iter().map(|row| StatisticsPendingItem {
                        request_record_id: row.request_record_id, family: row.family, amount_kind: row.amount_kind,
                    }).collect()).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn ingest_pending_item(
        database: &DatabaseRuntime,
        item: &StatisticsPendingItem,
        now: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError> {
        match (item.family.as_str(), item.amount_kind.as_str()) {
            ("REQUEST", "NONE") => {
                Self::ingest_request_participation(database, item.request_record_id, now).await
            }
            ("USAGE", "NONE") => Self::ingest_usage(database, item.request_record_id, now).await,
            ("MONEY", "VALUATION_SOURCE") => {
                Self::ingest_money_source(
                    database,
                    item.request_record_id,
                    StatisticsMoneyKind::Valuation,
                    now,
                )
                .await
            }
            ("MONEY", "WALLET_SOURCE") => {
                Self::ingest_money_source(
                    database,
                    item.request_record_id,
                    StatisticsMoneyKind::WalletDebit,
                    now,
                )
                .await
            }
            ("MONEY", "VALUATION_USD") => {
                Self::ingest_money_usd(
                    database,
                    item.request_record_id,
                    StatisticsMoneyKind::Valuation,
                    now,
                )
                .await
            }
            ("MONEY", "WALLET_USD") => {
                Self::ingest_money_usd(
                    database,
                    item.request_record_id,
                    StatisticsMoneyKind::WalletDebit,
                    now,
                )
                .await
            }
            _ => Err(PersistenceError::DatabaseFatal(Some(
                "unknown statistics pending kind".into(),
            ))),
        }
    }

    pub async fn pending_items(
        database: &DatabaseRuntime,
        limit: usize,
    ) -> Result<Vec<StatisticsPendingItem>, PersistenceError> {
        if !(1..=5_000).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics pending limit".into(),
            )));
        }
        let limit = i64::try_from(limit).unwrap_or(5_000);
        let statistics_epoch = statistics_epoch(database);
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::load::<PendingRow>(diesel::sql_query(format!("SELECT request_record_id,family,amount_kind FROM statistics_ingest_state WHERE status='PENDING' AND schema_epoch={statistics_epoch} ORDER BY ingested_at,request_record_id,family,amount_kind LIMIT $1"))
                    .bind::<BigInt,_>(limit), &mut **conn).await.map(|rows| rows.into_iter().map(|row| StatisticsPendingItem {
                        request_record_id: row.request_record_id, family: row.family, amount_kind: row.amount_kind,
                    }).collect()).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn projection_status(
        database: &DatabaseRuntime,
    ) -> Result<StatisticsProjectionStatus, PersistenceError> {
        let statistics_epoch = statistics_epoch(database);
        let summary_enabled = database.statistics_summary_enabled();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                if summary_enabled {
                    let rows = diesel_async::RunQueryDsl::load::<super::operations_read::state::StateRow>(super::operations_read::state::Query::<false>, &mut **conn).await.map_err(PersistenceError::from)?;
                    let state = super::operations_read::state::State::decode(rows)?;
                    validate_statistics_epoch(statistics_epoch, state.schema_epoch)?;
                    return Ok(state.projection_status());
                }
                #[cfg(any(test, feature = "test-support"))]
                {
                let state = diesel_async::RunQueryDsl::get_result::<ProjectionStatusRow>(diesel::sql_query("SELECT s.schema_epoch,s.status,s.upper_received_at,s.upper_request_record_id,s.cursor_received_at,s.cursor_request_record_id,s.last_success_at,(SELECT COUNT(*) FROM statistics_ingest_state i WHERE i.status='PENDING' AND i.schema_epoch=s.schema_epoch) AS pending_count,(SELECT COUNT(*) FROM statistics_ingest_state i WHERE i.status='AWAITING_USD' AND i.schema_epoch=s.schema_epoch) AS awaiting_usd_count,(SELECT MAX(i.ingested_at) FROM statistics_ingest_state i WHERE i.status IN ('INGESTED','AWAITING_USD') AND i.schema_epoch=s.schema_epoch) AS data_updated_at FROM statistics_rebuild_state s WHERE s.id=1"), &mut **conn).await.map_err(PersistenceError::from)?;
                validate_statistics_epoch(statistics_epoch, state.schema_epoch)?;
                Ok(StatisticsProjectionStatus {
                    rebuild_status: state.status, schema_epoch: state.schema_epoch,
                    pending_count: state.pending_count, awaiting_usd_count: state.awaiting_usd_count,
                    cursor_received_at: state.cursor_received_at,
                    cursor_request_record_id: state.cursor_request_record_id,
                    upper_received_at: state.upper_received_at,
                    upper_request_record_id: state.upper_request_record_id,
                    last_success_at: state.last_success_at,
                    data_updated_at: state.data_updated_at,
                })
                }
                #[cfg(not(any(test, feature = "test-support")))]
                Err(PersistenceError::DatabaseFatal(Some("current statistics summary unavailable".into())))
            })
        })).await
    }

    /// Clears only rebuildable projections. It does not touch retained facts,
    /// wallet balances, old metrics, or immutable USD evidence.
    pub async fn start_full_rebuild(
        database: &DatabaseRuntime,
        now: i64,
    ) -> Result<(), PersistenceError> {
        if now < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics rebuild time".into(),
            )));
        }
        let statistics_epoch = statistics_epoch(database);
        let summary_enabled = database.statistics_summary_enabled();
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<_, PersistenceError, _>(async move |conn| {
                    if statistics_epoch == super::STATISTICS_SCHEMA_EPOCH {
                        let lock = if postgres {"SELECT id FROM statistics_rebuild_state WHERE id=1 FOR UPDATE"} else {"UPDATE statistics_rebuild_state SET updated_at=updated_at WHERE id=1"};
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(lock), &mut *conn).await.map_err(PersistenceError::from)?;
                        if summary_enabled { super::summary::prelock_shards(conn,&(0..16).collect::<Vec<_>>(),postgres).await?; }
                        for table in ["statistics_operations_money_state","statistics_operations_key"] {diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("DELETE FROM {table}")), &mut *conn).await.map_err(PersistenceError::from)?;}
                    }

                    let state = diesel_async::RunQueryDsl::get_result::<RebuildRow>(diesel::sql_query("SELECT schema_epoch,status,upper_received_at,upper_request_record_id,cursor_received_at,cursor_request_record_id,last_success_at FROM statistics_rebuild_state WHERE id=1"), &mut *conn).await.map_err(PersistenceError::from)?;
                    validate_statistics_epoch(statistics_epoch, state.schema_epoch)?;
                    if statistics_epoch >= 2 {
                        for table in ["statistics_self_minute", "statistics_self_day"] {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("DELETE FROM {table}")), &mut *conn).await.map_err(PersistenceError::from)?;
                        }
                    }
                    for table in ["statistics_request_minute","statistics_request_day","statistics_usage_minute","statistics_usage_day","statistics_money_minute","statistics_money_day","statistics_ingest_state"] {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("DELETE FROM {table}")), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE statistics_lifetime SET request_count=0,success_count=0,error_count=0,cancelled_count=0,uncached_input_sum=0,cache_write_input_sum=0,cache_read_input_sum=0,output_sum=0,cache_ratio_read_sum=0,cache_ratio_input_sum=0,cache_ratio_valid_count=0,updated_at=$1 WHERE id=1")
                        .bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE statistics_rebuild_state SET status='IDLE',upper_received_at=NULL,upper_request_record_id=NULL,cursor_received_at=NULL,cursor_request_record_id=NULL,last_success_at=NULL,updated_at=$1 WHERE id=1")
                        .bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                    Ok(())
                }).await
            })
        })).await
    }

    /// One transaction discovers at most 500 retained requests and persists
    /// their missing work markers together with the keyset cursor.
    pub async fn scan_rebuild_batch(
        database: &DatabaseRuntime,
        limit: usize,
        now: i64,
    ) -> Result<StatisticsRebuildProgress, PersistenceError> {
        if !(1..=500).contains(&limit) || now < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics rebuild batch".into(),
            )));
        }
        let limit = i64::try_from(limit).unwrap_or(500);
        let statistics_epoch = statistics_epoch(database);
        let summary_enabled = database.statistics_summary_enabled();
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<_, PersistenceError, _>(async move |conn| {
                    if statistics_epoch == super::STATISTICS_SCHEMA_EPOCH {
                        let lock = if postgres {"SELECT id FROM statistics_rebuild_state WHERE id=1 FOR UPDATE"} else {"UPDATE statistics_rebuild_state SET updated_at=updated_at WHERE id=1"};
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(lock), &mut *conn).await.map_err(PersistenceError::from)?;
                        if summary_enabled { super::summary::prelock_shards(conn,&(0..16).collect::<Vec<_>>(),postgres).await?; }
                    }

                    let mut state = diesel_async::RunQueryDsl::get_result::<RebuildRow>(diesel::sql_query("SELECT schema_epoch,status,upper_received_at,upper_request_record_id,cursor_received_at,cursor_request_record_id,last_success_at FROM statistics_rebuild_state WHERE id=1"), &mut *conn).await.map_err(PersistenceError::from)?;
                    validate_statistics_epoch(statistics_epoch, state.schema_epoch)?;
                    if state.status == "COMPLETED" {
                        return Ok(StatisticsRebuildProgress { scanned: 0, reached_upper_bound: true });
                    }
                    if state.status == "IDLE" {
                        let upper = diesel_async::RunQueryDsl::get_result::<CursorRow>(diesel::sql_query("SELECT received_at,record_id,evidence_content_sha256 FROM request_record ORDER BY received_at DESC,record_id DESC LIMIT 1"), &mut *conn).await.optional().map_err(PersistenceError::from)?;
                        let Some(upper) = upper else {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE statistics_rebuild_state SET status='COMPLETED',last_success_at=$1,updated_at=$1 WHERE id=1").bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                            return Ok(StatisticsRebuildProgress { scanned: 0, reached_upper_bound: true });
                        };
                        state.upper_received_at = Some(upper.received_at);
                        state.upper_request_record_id = Some(upper.record_id);
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE statistics_rebuild_state SET status='RUNNING',upper_received_at=$1,upper_request_record_id=$2,cursor_received_at=NULL,cursor_request_record_id=NULL,updated_at=$3 WHERE id=1")
                            .bind::<BigInt,_>(upper.received_at).bind::<BigInt,_>(upper.record_id).bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    let upper_time = state.upper_received_at.ok_or_else(|| PersistenceError::DatabaseFatal(Some("statistics rebuild upper time missing".into())))?;
                    let upper_id = state.upper_request_record_id.ok_or_else(|| PersistenceError::DatabaseFatal(Some("statistics rebuild upper id missing".into())))?;
                    let rows = diesel_async::RunQueryDsl::load::<CursorRow>(diesel::sql_query("SELECT received_at,record_id,evidence_content_sha256 FROM request_record WHERE (received_at<$1 OR (received_at=$1 AND record_id<=$2)) AND ($3 IS NULL OR received_at>$3 OR (received_at=$3 AND record_id>$4)) ORDER BY received_at,record_id LIMIT $5")
                        .bind::<BigInt,_>(upper_time).bind::<BigInt,_>(upper_id)
                        .bind::<Nullable<BigInt>,_>(state.cursor_received_at)
                        .bind::<Nullable<BigInt>,_>(state.cursor_request_record_id)
                        .bind::<BigInt,_>(limit), &mut *conn).await.map_err(PersistenceError::from)?;
                    for row in &rows {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES($1,'REQUEST','NONE',{statistics_epoch},$2,'PENDING',$3),($1,'USAGE','NONE',{statistics_epoch},$2,'PENDING',$3) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                            .bind::<BigInt,_>(row.record_id).bind::<Binary,_>(&row.evidence_content_sha256).bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) SELECT request_record_id,'MONEY','VALUATION_SOURCE',{statistics_epoch},canonical_sha256,'PENDING',$1 FROM cost_fact WHERE request_record_id=$2 ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                            .bind::<BigInt,_>(now).bind::<BigInt,_>(row.record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                        if statistics_epoch >= 2 {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES($1,'MONEY','WALLET_SOURCE',{statistics_epoch},$2,'PENDING',$3) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                                .bind::<BigInt,_>(row.record_id).bind::<Binary,_>(&row.evidence_content_sha256).bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                        } else {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) SELECT s.request_record_id,'MONEY','WALLET_SOURCE',{statistics_epoch},f.canonical_sha256,'PENDING',$1 FROM credit_settlement s JOIN cost_fact f ON f.request_record_id=s.request_record_id LEFT JOIN credit_transaction t ON t.request_record_id=s.request_record_id AND t.kind='COST_DEBIT' WHERE s.request_record_id=$2 AND (t.id IS NOT NULL OR (s.status='SETTLED' AND s.converted_amount_picos=0)) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                            .bind::<BigInt,_>(now).bind::<BigInt,_>(row.record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                        }
                        for (fact_kind,marker_kind) in [("VALUATION","VALUATION_USD"),("WALLET_DEBIT","WALLET_USD")] {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) SELECT request_record_id,'MONEY',$1,{statistics_epoch},input_fingerprint,'PENDING',$2 FROM cost_usd_fact WHERE request_record_id=$3 AND amount_kind=$4 ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                                .bind::<Text,_>(marker_kind).bind::<BigInt,_>(now).bind::<BigInt,_>(row.record_id).bind::<Text,_>(fact_kind), &mut *conn).await.map_err(PersistenceError::from)?;
                        }
                    }
                    let reached = rows.len() < usize::try_from(limit).unwrap_or(500) || rows.last().is_some_and(|row| (row.received_at,row.record_id)==(upper_time,upper_id));
                    let cursor = rows.last().map(|row| (row.received_at,row.record_id)).unwrap_or((upper_time,upper_id));
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE statistics_rebuild_state SET status='RUNNING',cursor_received_at=$1,cursor_request_record_id=$2,updated_at=$3 WHERE id=1")
                        .bind::<BigInt,_>(cursor.0).bind::<BigInt,_>(cursor.1).bind::<BigInt,_>(now), &mut *conn).await.map_err(PersistenceError::from)?;
                    Ok(StatisticsRebuildProgress { scanned: rows.len(), reached_upper_bound: reached })
                }).await
            })
        })).await
    }

    pub async fn complete_rebuild_if_drained(
        database: &DatabaseRuntime,
        now: i64,
    ) -> Result<bool, PersistenceError> {
        if now < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics completion time".into(),
            )));
        }
        let statistics_epoch = statistics_epoch(database);
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("UPDATE statistics_rebuild_state SET status='COMPLETED',last_success_at=$1,updated_at=$1 WHERE id=1 AND schema_epoch={statistics_epoch} AND status='RUNNING' AND cursor_received_at=upper_received_at AND cursor_request_record_id=upper_request_record_id AND NOT EXISTS(SELECT 1 FROM statistics_ingest_state WHERE status='PENDING' AND schema_epoch={statistics_epoch})"))
                    .bind::<BigInt,_>(now), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(changed>0)
            })
        })).await
    }
}
