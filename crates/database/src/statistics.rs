//! Retained-fact statistics projections. Request participation is folded once
//! per scope before any component usage or money contribution is applied.

use std::collections::BTreeMap;

use cyder_domain::{
    cost::accounting::RetainedAccountingPolicy,
    enums::DownstreamProtocol,
    statistics::{CostFilter, PolicySignature, StatisticsFilters, WalletFilter},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Nullable, Text},
};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

mod ingest_batch;
#[cfg(any(test, feature = "test-support"))]
pub use ingest_batch::StatisticsBatchTestOptions;
pub use ingest_batch::{
    StatisticsBatchContinuation, StatisticsBatchControl, StatisticsBatchRequestResult,
    StatisticsBatchResult,
};
pub mod ingest_budget;
mod ingest_context;
mod money;
mod operations_projection;
mod options;
pub(crate) use operations_projection::statement::Statement as StatisticsStatement;
#[cfg(any(test, feature = "test-support"))]
pub use operations_projection::*;
mod operations_read;
pub use operations_read::*;
mod read;
mod recovery;
pub(crate) mod summary;
pub use summary::StatisticsSummaryInitialization;
#[cfg(any(test, feature = "test-support"))]
pub use summary::{StatisticsSummaryStartupProbe, StatisticsSummaryTestOptions};
mod self_home;
mod self_projection;
mod self_usage;
pub use self_usage::*;
mod snapshot;
mod usage;
mod wide;
pub use money::{StatisticsMoneyKind, StatisticsMoneyRollup, StatisticsMoneyTotals};
pub use options::{StatisticsEntityKind, StatisticsEntityOption, StatisticsOptionsPage};
pub use recovery::{
    StatisticsPendingItem, StatisticsPendingRequest, StatisticsProjectionStatus,
    StatisticsRebuildProgress, StatisticsRequestCursor,
};
pub use self_home::{StatisticsSelfHome, StatisticsSelfTotals};
pub use snapshot::{
    StatisticsBucketRange, StatisticsMoneyRank, StatisticsMoneyRankCoverage,
    StatisticsMoneyRankLists, StatisticsRequestRank, StatisticsRequestRankLists,
    StatisticsRequestSnapshot, StatisticsResourceCounts, StatisticsTokenRank,
    StatisticsTokenRankLists, StatisticsUserMoneyRank, StatisticsUserRankLists,
    StatisticsUserRequestRank, StatisticsUserResourceCounts, StatisticsUserTokenRank,
    StatisticsUserView,
};
pub use usage::StatisticsUsageRollup;

/// All runtime statistics marker writers and readers share this epoch.
/// Change only together with the registered projection migration and writers.
pub const STATISTICS_SCHEMA_EPOCH: i64 = 3;

pub(crate) fn statistics_epoch(_database: &DatabaseRuntime) -> i64 {
    #[cfg(any(test, feature = "test-support"))]
    {
        let epoch = _database.historical_statistics_epoch();
        if epoch > 0 {
            return epoch;
        }
    }
    STATISTICS_SCHEMA_EPOCH
}

/// Rebuild excludes current writers; USD and family writers share a request
/// lock so several SELECTs observe one immutable base plus complete appends.
/// SQLite's write_transaction already acquires its IMMEDIATE writer lock.
pub(crate) async fn lock_projection_source<C>(
    conn: &mut C,
    id: i64,
    postgres: bool,
) -> Result<(), PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<BigInt>,
    i64: diesel::serialize::ToSql<BigInt, C::Backend>,
{
    if postgres {
        diesel_async::RunQueryDsl::execute(
            diesel::sql_query("SELECT id FROM statistics_rebuild_state WHERE id=1 FOR SHARE"),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        diesel_async::RunQueryDsl::execute(
            diesel::sql_query("SELECT record_id FROM request_record WHERE record_id=$1 FOR UPDATE")
                .bind::<BigInt, _>(id),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
    }
    Ok(())
}

pub(super) fn validate_statistics_epoch(
    expected_epoch: i64,
    epoch: i64,
) -> Result<(), PersistenceError> {
    if epoch == expected_epoch {
        Ok(())
    } else {
        Err(PersistenceError::DatabaseFatal(Some(
            "unsupported statistics schema epoch".into(),
        )))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatisticsIngestOutcome {
    Inserted,
    Existing,
    Pending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsLifetime {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub uncached_input_sum: i64,
    pub cache_write_input_sum: i64,
    pub cache_read_input_sum: i64,
    pub output_sum: i64,
    pub cache_ratio_read_sum: i64,
    pub cache_ratio_input_sum: i64,
    pub cache_ratio_valid_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsRequestRollup {
    pub bucket_start_ms: i64,
    pub scope_type: String,
    pub scope_id: i64,
    pub api_key_id: i64,
    pub protocol: String,
    pub operation: String,
    pub policy_signature: i64,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub duration_sum_ms: i64,
    pub duration_count: i64,
    pub ttft_sum_ms: i64,
    pub ttft_count: i64,
    pub scope_label: String,
}

#[derive(QueryableByName)]
struct RequestRollupRow {
    #[diesel(sql_type = BigInt)]
    bucket_start_ms: i64,
    #[diesel(sql_type = Text)]
    scope_type: String,
    #[diesel(sql_type = BigInt)]
    scope_id: i64,
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = Text)]
    protocol: String,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = BigInt)]
    policy_signature: i64,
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
    #[diesel(sql_type = Text)]
    scope_label: String,
}

impl From<RequestRollupRow> for StatisticsRequestRollup {
    fn from(row: RequestRollupRow) -> Self {
        Self {
            bucket_start_ms: row.bucket_start_ms,
            scope_type: row.scope_type,
            scope_id: row.scope_id,
            api_key_id: row.api_key_id,
            protocol: row.protocol,
            operation: row.operation,
            policy_signature: row.policy_signature,
            request_count: row.request_count,
            success_count: row.success_count,
            error_count: row.error_count,
            cancelled_count: row.cancelled_count,
            duration_sum_ms: row.duration_sum_ms,
            duration_count: row.duration_count,
            ttft_sum_ms: row.ttft_sum_ms,
            ttft_count: row.ttft_count,
            scope_label: row.scope_label,
        }
    }
}

#[derive(Clone, QueryableByName)]
struct RequestSourceRow {
    #[diesel(sql_type = BigInt)]
    record_id: i64,
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = Text)]
    downstream_protocol: String,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = BigInt)]
    received_at: i64,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
    #[diesel(sql_type = Binary)]
    evidence_content_sha256: Vec<u8>,
}

#[derive(QueryableByName)]
struct ComponentPolicyRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    provider_name: String,
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    billing_mode: Option<String>,
}

#[derive(QueryableByName)]
struct FingerprintRow {
    #[diesel(sql_type = Binary)]
    source_fingerprint: Vec<u8>,
}

#[derive(QueryableByName)]
struct LifetimeRow {
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
    #[diesel(sql_type = BigInt)]
    uncached_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    output_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count: i64,
}

impl From<LifetimeRow> for StatisticsLifetime {
    fn from(row: LifetimeRow) -> Self {
        Self {
            request_count: row.request_count,
            success_count: row.success_count,
            error_count: row.error_count,
            cancelled_count: row.cancelled_count,
            uncached_input_sum: row.uncached_input_sum,
            cache_write_input_sum: row.cache_write_input_sum,
            cache_read_input_sum: row.cache_read_input_sum,
            output_sum: row.output_sum,
            cache_ratio_read_sum: row.cache_ratio_read_sum,
            cache_ratio_input_sum: row.cache_ratio_input_sum,
            cache_ratio_valid_count: row.cache_ratio_valid_count,
        }
    }
}

pub struct StatisticsRepository;

#[derive(Clone, Copy)]
struct ReadScope {
    scope_type: &'static str,
    scope_id: i64,
    user_id: Option<i64>,
    api_key_id: Option<i64>,
    protocol: Option<&'static str>,
    operation: Option<&'static str>,
    policy_mask: i64,
}

impl ReadScope {
    fn new(filters: StatisticsFilters) -> Result<Self, PersistenceError> {
        let filters = filters
            .validate()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let (scope_type, scope_id) = if let Some(model_id) = filters.model_id {
            ("MODEL", model_id)
        } else if let Some(provider_id) = filters.provider_id {
            ("PROVIDER", provider_id)
        } else {
            ("GLOBAL", 0)
        };
        let protocol = filters.protocol.map(|value| match value {
            DownstreamProtocol::Openai => "OPENAI",
            DownstreamProtocol::Responses => "RESPONSES",
            DownstreamProtocol::Anthropic => "ANTHROPIC",
            DownstreamProtocol::Gemini => "GEMINI",
        });
        let policy_mask = if filters.wallet == WalletFilter::All && filters.cost == CostFilter::All
        {
            0
        } else {
            i64::from(PolicySignature::matching_mask(filters.wallet, filters.cost))
        };
        Ok(Self {
            scope_type,
            scope_id,
            user_id: filters.user_id,
            api_key_id: filters.api_key_id,
            protocol,
            operation: filters.operation.map(|value| value.as_str()),
            policy_mask,
        })
    }

    fn policy_sql(&self) -> String {
        const POLICIES: [&str; 6] = [
            "'FREE'",
            "'METERED'",
            "'VALUATION_ONLY'",
            "'WALLET_ONLY'",
            "'COST_ONLY'",
            "'WALLET_AND_COST'",
        ];
        if self.policy_mask == 0 {
            return String::new();
        }
        let allowed = POLICIES
            .into_iter()
            .enumerate()
            .filter_map(|(index, value)| (self.policy_mask & (1 << index) != 0).then_some(value))
            .collect::<Vec<_>>()
            .join(",");
        format!(" AND policy IN ({allowed})")
    }

    fn api_key_index_sql(&self, table_alias: &str) -> String {
        let mut predicate = self
            .api_key_id
            .map(|id| format!(" AND {table_alias}api_key_id={id}"))
            .unwrap_or_default();
        if let Some(user_id) = self.user_id {
            predicate.push_str(&format!(
                " AND {table_alias}api_key_id IN (SELECT id FROM api_key WHERE user_id={user_id})"
            ));
        }
        predicate
    }

    fn request_key_index_sql(&self, table_alias: &str) -> String {
        let mut predicate = self
            .api_key_id
            .map(|id| format!(" AND {table_alias}api_key_id={id}"))
            .unwrap_or_default();
        if let Some(user_id) = self.user_id {
            predicate.push_str(&format!(" AND {table_alias}user_id={user_id}"));
        }
        predicate
    }
}

impl StatisticsRepository {
    pub async fn request_rollups_filtered(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        daily: bool,
        filters: StatisticsFilters,
    ) -> Result<Vec<StatisticsRequestRollup>, PersistenceError> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics request range".into(),
            )));
        }
        let scope = ReadScope::new(filters)?;
        let table = if daily {
            "statistics_request_day"
        } else {
            "statistics_request_minute"
        };
        let key_sql = scope.api_key_index_sql("");
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let query = format!("SELECT bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature,request_count,success_count,error_count,cancelled_count,duration_sum_ms,duration_count,ttft_sum_ms,ttft_count,scope_label FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7) AND ($8=0 OR (policy_signature & $8)<>0) ORDER BY bucket_start_ms,api_key_id,protocol,operation,policy_signature");
                diesel_async::RunQueryDsl::load::<RequestRollupRow>(diesel::sql_query(query)
                    .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                    .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                    .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                    .bind::<Nullable<Text>,_>(scope.protocol)
                    .bind::<Nullable<Text>,_>(scope.operation)
                    .bind::<BigInt,_>(scope.policy_mask), &mut **conn)
                    .await.map(|rows| rows.into_iter().map(Into::into).collect()).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn request_rollups(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        daily: bool,
    ) -> Result<Vec<StatisticsRequestRollup>, PersistenceError> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics request range".into(),
            )));
        }
        let table = if daily {
            "statistics_request_day"
        } else {
            "statistics_request_minute"
        };
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let query = format!("SELECT bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature,request_count,success_count,error_count,cancelled_count,duration_sum_ms,duration_count,ttft_sum_ms,ttft_count,scope_label FROM {table} WHERE bucket_start_ms>=$1 AND bucket_start_ms<$2 ORDER BY bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature");
                diesel_async::RunQueryDsl::load::<RequestRollupRow>(diesel::sql_query(query).bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut **conn)
                    .await.map(|rows| rows.into_iter().map(Into::into).collect()).map_err(PersistenceError::from)
            })
        })).await
    }
    pub async fn lifetime(
        database: &DatabaseRuntime,
    ) -> Result<StatisticsLifetime, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<LifetimeRow>(diesel::sql_query("SELECT request_count,success_count,error_count,cancelled_count,uncached_input_sum,cache_write_input_sum,cache_read_input_sum,output_sum,cache_ratio_read_sum,cache_ratio_input_sum,cache_ratio_valid_count FROM statistics_lifetime WHERE id=1"), &mut **conn)
                    .await.map(Into::into).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn ingest_request_participation(
        database: &DatabaseRuntime,
        request_record_id: i64,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError> {
        if request_record_id <= 0 || ingested_at < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics ingest identity".into(),
            )));
        }
        ingest_batch::ingest_selected(
            database,
            request_record_id,
            ingest_batch::Family::Request,
            ingested_at,
        )
        .await
    }
    pub(in crate::statistics) async fn ingest_request_on_connection<C>(
        conn: &mut C,
        context: &mut ingest_context::IngestContext,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError>
    where
        C: diesel_async::AsyncConnection + Send,
        C::Backend: 'static
            + diesel::backend::DieselReserveSpecialization
            + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
        i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
        String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
        bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
    {
        let request_record_id = context.request_record_id();
        let statistics_epoch = context.statistics_epoch();
        let mut source = context.request(conn).await?;
        if source.record_id != request_record_id
            || source.received_at < 0
            || (statistics_epoch < STATISTICS_SCHEMA_EPOCH
                && (source.total_duration_ms < 0
                    || source.first_token_after_ms.is_some_and(|v| v < 0)))
        {
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid request timing for statistics".into(),
            )));
        }
        if let Some(outcome) = context.check_marker(
            "REQUEST",
            "NONE",
            &source.evidence_content_sha256,
            &source.evidence_content_sha256,
        )? {
            return Ok(outcome);
        }
        crate::statistics::ingest_batch::check_budget()?;
        let claimed = diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("UPDATE statistics_ingest_state SET status='INGESTED',ingested_at=$1 WHERE request_record_id=$2 AND family='REQUEST' AND amount_kind='NONE' AND schema_epoch={statistics_epoch} AND status='PENDING' AND source_fingerprint=$3")).bind::<BigInt,_>(ingested_at).bind::<BigInt,_>(request_record_id).bind::<Binary,_>(&source.evidence_content_sha256), &mut *conn).await.map_err(PersistenceError::from)?;
        let inserted = if claimed > 0 {
            claimed
        } else {
            crate::statistics::ingest_batch::check_budget()?;
            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES($1,'REQUEST','NONE',{statistics_epoch},$2,'INGESTED',$3) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING")).bind::<BigInt,_>(request_record_id).bind::<Binary,_>(&source.evidence_content_sha256).bind::<BigInt,_>(ingested_at), &mut *conn).await.map_err(PersistenceError::from)?
        };
        if inserted == 0 {
            crate::statistics::ingest_batch::check_budget()?;
            let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(diesel::sql_query(format!("SELECT source_fingerprint FROM statistics_ingest_state WHERE request_record_id=$1 AND family='REQUEST' AND amount_kind='NONE' AND schema_epoch={statistics_epoch}")).bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
            return if existing.source_fingerprint == source.evidence_content_sha256 {
                Ok(StatisticsIngestOutcome::Existing)
            } else {
                Err(PersistenceError::DatabaseDup(Some(
                    "statistics request source fingerprint conflict".into(),
                )))
            };
        }
        let mut duration_count = 1_i64;
        if statistics_epoch == STATISTICS_SCHEMA_EPOCH {
            let operations = context.operations(conn).await?;
            operations_projection::write_request(conn, operations, ingested_at).await?;
            let duration = operations
                .source()
                .quality
                .total_duration
                .histogram
                .snapshot()
                .min_ms;
            duration_count = i64::from(duration.is_some());
            source.total_duration_ms = duration
                .map(i64::try_from)
                .transpose()
                .map_err(|_| operations_projection::integrity("duration overflow"))?
                .unwrap_or(0);
            source.first_token_after_ms = operations
                .source()
                .quality
                .ttft
                .histogram
                .snapshot()
                .min_ms
                .map(i64::try_from)
                .transpose()
                .map_err(|_| operations_projection::integrity("TTFT overflow"))?;
        }
        if statistics_epoch >= 2 {
            let personal = context.personal(conn).await?;
            self_projection::write_delta(conn, &personal, personal.request_delta()?, ingested_at)
                .await?;
        }
        crate::statistics::ingest_batch::check_budget()?;
        let components = diesel_async::RunQueryDsl::load::<ComponentPolicyRow>(diesel::sql_query("SELECT e.component_ordinal,e.provider_id,e.model_id,pv.name AS provider_name,e.public_name AS model_name,c.billing_mode FROM request_execution_component e JOIN provider_version pv ON pv.id=e.provider_version_id LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE e.request_record_id=$1 ORDER BY e.component_ordinal").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
        let mut scopes: BTreeMap<(&'static str, i64), (String, PolicySignature)> = BTreeMap::new();
        scopes.insert(
            ("GLOBAL", 0),
            ("All requests".into(), PolicySignature::default()),
        );
        for component in components {
            if component.component_ordinal < 0 {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "invalid component ordinal for statistics".into(),
                )));
            }
            let policy = component
                .billing_mode
                .as_deref()
                .map(RetainedAccountingPolicy::from_storage)
                .transpose()
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "invalid retained statistics policy".into(),
                    ))
                })?;
            for (scope_type, scope_id, label) in [
                ("GLOBAL", 0, "All requests".to_string()),
                ("PROVIDER", component.provider_id, component.provider_name),
                ("MODEL", component.model_id, component.model_name),
            ] {
                let entry = scopes
                    .entry((scope_type, scope_id))
                    .or_insert_with(|| (label, PolicySignature::default()));
                if let Some(policy) = policy {
                    entry.1.add(policy);
                }
            }
        }
        let (success, error, cancelled) = match source.status.as_str() {
            "SUCCESS" => (1_i64, 0_i64, 0_i64),
            "ERROR" => (0, 1, 0),
            "CANCELLED" => (0, 0, 1),
            _ => {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "unknown terminal statistics status".into(),
                )));
            }
        };
        let minute = source.received_at - source.received_at.rem_euclid(60_000);
        let day = source.received_at - source.received_at.rem_euclid(86_400_000);
        for ((scope_type, scope_id), (label, signature)) in scopes {
            for (table, bucket) in [
                ("statistics_request_minute", minute),
                ("statistics_request_day", day),
            ] {
                use ingest_batch::accumulator::{Metadata, Row, Value};
                Row::new(
                    table,
                    vec![
                        ("bucket_start_ms", Value::Integer(bucket)),
                        ("scope_type", Value::Text(scope_type.into())),
                        ("scope_id", Value::Integer(scope_id)),
                        ("api_key_id", Value::Integer(source.api_key_id)),
                        ("protocol", Value::Text(source.downstream_protocol.clone())),
                        ("operation", Value::Text(source.operation.clone())),
                        (
                            "policy_signature",
                            Value::Integer(i64::from(signature.bits())),
                        ),
                    ],
                    vec![
                        ("request_count", 1),
                        ("success_count", success),
                        ("error_count", error),
                        ("cancelled_count", cancelled),
                        ("duration_sum_ms", source.total_duration_ms),
                        ("duration_count", duration_count),
                        ("ttft_sum_ms", source.first_token_after_ms.unwrap_or(0)),
                        (
                            "ttft_count",
                            i64::from(source.first_token_after_ms.is_some()),
                        ),
                    ],
                    vec![],
                    Metadata::Legacy {
                        label: Some(label.clone()),
                        created: ingested_at,
                        updated: ingested_at,
                    },
                )?
                .apply(conn)
                .await?;
            }
        }
        ingest_batch::accumulator::lifetime(
            conn,
            [1, success, error, cancelled, 0, 0, 0, 0, 0, 0, 0],
            ingested_at,
        )
        .await?;
        Ok(StatisticsIngestOutcome::Inserted)
    }
}
