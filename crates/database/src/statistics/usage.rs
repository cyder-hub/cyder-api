use std::collections::BTreeMap;

use cyder_domain::statistics::{
    CacheRatio, KnownQuantity, StatisticsArithmeticError, StatisticsFilters, TokenTotals,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Nullable, Text},
};

use super::{
    ComponentPolicyRow, DatabaseRuntime, DatabaseWorkload, FingerprintRow, PersistenceError,
    ReadScope, StatisticsIngestOutcome, StatisticsRepository, async_db_execute, read::ReadPlan,
};

fn personal_tokens(leaves: &[UsageLeafRow]) -> Result<TokenTotals, PersistenceError> {
    use cyder_domain::{
        statistics::self_statistics::{
            SelfStatisticsUsageQuantity, SelfStatisticsUsageRole, self_token_totals,
        },
        usage::v2::{
            TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD, UsageCache, UsageQuantitySource,
            UsageQuantityValue, UsageUnknownReason,
        },
    };
    let quantities = leaves
        .iter()
        .map(|row| {
            let mut key = match row.direction.as_str() {
                "INPUT" => TOKEN_INPUT_STANDARD,
                "OUTPUT" => TOKEN_OUTPUT_STANDARD,
                _ => {
                    return Err(PersistenceError::DatabaseFatal(Some(
                        "invalid personal token direction".into(),
                    )));
                }
            };
            key.cache = match row.cache_kind.as_str() {
                "UNCACHED" => UsageCache::Uncached,
                "READ" => UsageCache::Read,
                "WRITE" => UsageCache::Write,
                "NOT_APPLICABLE" => UsageCache::NotApplicable,
                _ => UsageCache::Aggregate,
            };
            let value = match (row.availability.as_str(), row.quantity) {
                ("KNOWN", Some(quantity)) if quantity >= 0 => UsageQuantityValue::Known {
                    quantity: quantity as u64,
                    source: UsageQuantitySource::ProviderReported,
                },
                ("UNKNOWN", None) => UsageQuantityValue::Unknown {
                    reason: UsageUnknownReason::NotObserved,
                },
                ("NOT_APPLICABLE", None) => UsageQuantityValue::NotApplicable,
                _ => {
                    return Err(PersistenceError::DatabaseFatal(Some(
                        "invalid personal token availability".into(),
                    )));
                }
            };
            Ok(SelfStatisticsUsageQuantity {
                component_ordinal: u16::try_from(row.component_ordinal).map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "invalid personal component ordinal".into(),
                    ))
                })?,
                key,
                role: SelfStatisticsUsageRole::Chargeable,
                value,
            })
        })
        .collect::<Result<Vec<_>, PersistenceError>>()?;
    self_token_totals(quantities).map_err(super::self_projection::integrity)
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct StatisticsUsageRollup {
    #[diesel(sql_type = BigInt)]
    pub bucket_start_ms: i64,
    #[diesel(sql_type = Text)]
    pub scope_type: String,
    #[diesel(sql_type = BigInt)]
    pub scope_id: i64,
    #[diesel(sql_type = BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type = Text)]
    pub protocol: String,
    #[diesel(sql_type = Text)]
    pub operation: String,
    #[diesel(sql_type = Text)]
    pub policy: String,
    #[diesel(sql_type = BigInt)]
    pub uncached_sum: i64,
    #[diesel(sql_type = BigInt)]
    pub uncached_known_count: i64,
    #[diesel(sql_type = BigInt)]
    pub uncached_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_write_sum: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_write_known_count: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_write_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_read_known_count: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_read_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    pub output_sum: i64,
    #[diesel(sql_type = BigInt)]
    pub output_known_count: i64,
    #[diesel(sql_type = BigInt)]
    pub output_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_ratio_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_ratio_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    pub cache_ratio_valid_count: i64,
}

impl StatisticsUsageRollup {
    pub(super) fn totals(&self) -> Result<TokenTotals, PersistenceError> {
        usage_totals_from_sum(UsageSumRow {
            uncached_sum: self.uncached_sum,
            uncached_known_count: self.uncached_known_count,
            uncached_unknown_count: self.uncached_unknown_count,
            cache_write_sum: self.cache_write_sum,
            cache_write_known_count: self.cache_write_known_count,
            cache_write_unknown_count: self.cache_write_unknown_count,
            cache_read_sum: self.cache_read_sum,
            cache_read_known_count: self.cache_read_known_count,
            cache_read_unknown_count: self.cache_read_unknown_count,
            output_sum: self.output_sum,
            output_known_count: self.output_known_count,
            output_unknown_count: self.output_unknown_count,
            cache_ratio_read_sum: self.cache_ratio_read_sum,
            cache_ratio_input_sum: self.cache_ratio_input_sum,
            cache_ratio_valid_count: self.cache_ratio_valid_count,
        })
    }
}

#[derive(QueryableByName)]
pub(super) struct UsageSumRow {
    #[diesel(sql_type = BigInt)]
    uncached_sum: i64,
    #[diesel(sql_type = BigInt)]
    uncached_known_count: i64,
    #[diesel(sql_type = BigInt)]
    uncached_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_known_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_known_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    output_sum: i64,
    #[diesel(sql_type = BigInt)]
    output_known_count: i64,
    #[diesel(sql_type = BigInt)]
    output_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count: i64,
}

#[derive(QueryableByName)]
struct UsageLeafRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    availability: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    quantity: Option<i64>,
}

#[derive(QueryableByName)]
pub(super) struct PartialUsageLeafRow {
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    availability: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    quantity: Option<i64>,
}

#[derive(QueryableByName)]
pub(super) struct UsageTrendRow {
    #[diesel(sql_type = BigInt)]
    bucket_index: i64,
    #[diesel(sql_type = BigInt)]
    uncached_sum: i64,
    #[diesel(sql_type = BigInt)]
    uncached_known_count: i64,
    #[diesel(sql_type = BigInt)]
    uncached_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_known_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_known_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    output_sum: i64,
    #[diesel(sql_type = BigInt)]
    output_known_count: i64,
    #[diesel(sql_type = BigInt)]
    output_unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count: i64,
}

#[derive(QueryableByName)]
pub(super) struct UsageTrendLeafRow {
    #[diesel(sql_type = BigInt)]
    bucket_index: i64,
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    availability: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    quantity: Option<i64>,
}

#[derive(Default)]
struct ComponentLeaves {
    values: [Option<Option<u64>>; 4],
}

impl ComponentLeaves {
    fn add(&mut self, row: UsageLeafRow) -> Result<(), PersistenceError> {
        let index = match (row.direction.as_str(), row.cache_kind.as_str()) {
            ("INPUT", "UNCACHED") => 0,
            ("INPUT", "WRITE") => 1,
            ("INPUT", "READ") => 2,
            ("OUTPUT", "NOT_APPLICABLE") => 3,
            _ => return Ok(()),
        };
        if row.availability == "NOT_APPLICABLE" {
            return Ok(());
        }
        if self.values[index].is_some() {
            return Err(PersistenceError::DatabaseFatal(Some(
                "duplicate statistics token leaf".into(),
            )));
        }
        let value = match row.availability.as_str() {
            "KNOWN" => Some(
                u64::try_from(row.quantity.ok_or_else(|| {
                    PersistenceError::DatabaseFatal(Some("known token has no quantity".into()))
                })?)
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some("negative token quantity".into()))
                })?,
            ),
            "UNKNOWN" if row.quantity.is_none() => None,
            _ => {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "invalid token availability".into(),
                )));
            }
        };
        self.values[index] = Some(value);
        Ok(())
    }

    fn totals(&self) -> Result<TokenTotals, PersistenceError> {
        let mut totals = TokenTotals::default();
        for (index, leaf) in self.values.iter().enumerate() {
            let Some(value) = leaf else {
                continue;
            };
            match index {
                0 => totals.uncached_input.add(*value),
                1 => totals.cache_write_input.add(*value),
                2 => totals.cache_read_input.add(*value),
                _ => totals.output.add(*value),
            }
            .map_err(arithmetic)?;
        }
        if let (Some(Some(uncached)), Some(Some(write)), Some(Some(read))) =
            (self.values[0], self.values[1], self.values[2])
        {
            totals
                .cache_ratio
                .add_component(Some(uncached), Some(write), Some(read))
                .map_err(arithmetic)?;
        }
        Ok(totals)
    }
}

fn arithmetic(error: StatisticsArithmeticError) -> PersistenceError {
    PersistenceError::InternalServerError(Some(format!("statistics usage arithmetic: {error}")))
}

fn amount(value: u128) -> Result<i64, PersistenceError> {
    i64::try_from(value).map_err(|_| arithmetic(StatisticsArithmeticError::Overflow))
}

fn count(value: u64) -> Result<i64, PersistenceError> {
    i64::try_from(value).map_err(|_| arithmetic(StatisticsArithmeticError::Overflow))
}

pub(super) const USAGE_NUMERIC_COLUMNS: [&str; 15] = [
    "uncached_sum",
    "uncached_known_count",
    "uncached_unknown_count",
    "cache_write_sum",
    "cache_write_known_count",
    "cache_write_unknown_count",
    "cache_read_sum",
    "cache_read_known_count",
    "cache_read_unknown_count",
    "output_sum",
    "output_known_count",
    "output_unknown_count",
    "cache_ratio_read_sum",
    "cache_ratio_input_sum",
    "cache_ratio_valid_count",
];

async fn sum_usage_rollups(
    database: &DatabaseRuntime,
    from_ms: i64,
    to_ms: i64,
    daily: bool,
    filters: StatisticsFilters,
) -> Result<TokenTotals, PersistenceError> {
    let scope = ReadScope::new(filters)?;
    let table = if daily {
        "statistics_usage_day"
    } else {
        "statistics_usage_minute"
    };
    let fields = USAGE_NUMERIC_COLUMNS
        .into_iter()
        .map(|field| format!("COALESCE(CAST(SUM({field}) AS BIGINT),0) AS {field}"))
        .collect::<Vec<_>>()
        .join(",");
    let policy_sql = scope.policy_sql();
    let key_sql = scope.api_key_index_sql("");
    let row = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        async_db_execute!(connection as conn, no_models, {
            let query = format!("SELECT {fields} FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7){policy_sql}");
            diesel_async::RunQueryDsl::get_result::<UsageSumRow>(diesel::sql_query(query)
                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                .bind::<Nullable<Text>,_>(scope.protocol)
                .bind::<Nullable<Text>,_>(scope.operation), &mut **conn)
                .await.map_err(PersistenceError::from)
        })
    })).await?;
    usage_totals_from_sum(row)
}

pub(super) fn usage_totals_from_sum(row: UsageSumRow) -> Result<TokenTotals, PersistenceError> {
    let known = |sum: i64,
                 known_count: i64,
                 unknown_count: i64|
     -> Result<KnownQuantity, PersistenceError> {
        Ok(KnownQuantity {
            known_sum: u128::try_from(sum).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("negative statistics token sum".into()))
            })?,
            known_samples: u64::try_from(known_count).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("negative statistics token count".into()))
            })?,
            unknown_samples: u64::try_from(unknown_count).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("negative statistics token count".into()))
            })?,
        })
    };
    Ok(TokenTotals {
        uncached_input: known(
            row.uncached_sum,
            row.uncached_known_count,
            row.uncached_unknown_count,
        )?,
        cache_write_input: known(
            row.cache_write_sum,
            row.cache_write_known_count,
            row.cache_write_unknown_count,
        )?,
        cache_read_input: known(
            row.cache_read_sum,
            row.cache_read_known_count,
            row.cache_read_unknown_count,
        )?,
        output: known(
            row.output_sum,
            row.output_known_count,
            row.output_unknown_count,
        )?,
        cache_ratio: CacheRatio {
            read_tokens: u128::try_from(row.cache_ratio_read_sum).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("negative cache ratio sum".into()))
            })?,
            total_input_tokens: u128::try_from(row.cache_ratio_input_sum).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("negative cache ratio sum".into()))
            })?,
            valid_components: u64::try_from(row.cache_ratio_valid_count).map_err(|_| {
                PersistenceError::DatabaseFatal(Some("negative cache ratio count".into()))
            })?,
        },
    })
}

pub(super) fn partial_usage_totals(
    rows: Vec<PartialUsageLeafRow>,
) -> Result<TokenTotals, PersistenceError> {
    let mut by_component = BTreeMap::<(i64, i64), ComponentLeaves>::new();
    for row in rows {
        by_component
            .entry((row.request_record_id, row.component_ordinal))
            .or_default()
            .add(UsageLeafRow {
                component_ordinal: row.component_ordinal,
                direction: row.direction,
                cache_kind: row.cache_kind,
                availability: row.availability,
                quantity: row.quantity,
            })?;
    }
    let mut totals = TokenTotals::default();
    for component in by_component.values() {
        totals.merge(component.totals()?).map_err(arithmetic)?;
    }
    Ok(totals)
}

pub(super) fn usage_trend_totals(
    row: UsageTrendRow,
) -> Result<(i64, TokenTotals), PersistenceError> {
    let index = row.bucket_index;
    let total = usage_totals_from_sum(UsageSumRow {
        uncached_sum: row.uncached_sum,
        uncached_known_count: row.uncached_known_count,
        uncached_unknown_count: row.uncached_unknown_count,
        cache_write_sum: row.cache_write_sum,
        cache_write_known_count: row.cache_write_known_count,
        cache_write_unknown_count: row.cache_write_unknown_count,
        cache_read_sum: row.cache_read_sum,
        cache_read_known_count: row.cache_read_known_count,
        cache_read_unknown_count: row.cache_read_unknown_count,
        output_sum: row.output_sum,
        output_known_count: row.output_known_count,
        output_unknown_count: row.output_unknown_count,
        cache_ratio_read_sum: row.cache_ratio_read_sum,
        cache_ratio_input_sum: row.cache_ratio_input_sum,
        cache_ratio_valid_count: row.cache_ratio_valid_count,
    })?;
    Ok((index, total))
}

pub(super) fn usage_trend_leaf_totals(
    rows: Vec<UsageTrendLeafRow>,
) -> Result<BTreeMap<i64, TokenTotals>, PersistenceError> {
    let mut grouped = BTreeMap::<i64, Vec<PartialUsageLeafRow>>::new();
    for row in rows {
        grouped
            .entry(row.bucket_index)
            .or_default()
            .push(PartialUsageLeafRow {
                request_record_id: row.request_record_id,
                component_ordinal: row.component_ordinal,
                direction: row.direction,
                cache_kind: row.cache_kind,
                availability: row.availability,
                quantity: row.quantity,
            });
    }
    grouped
        .into_iter()
        .map(|(index, rows)| Ok((index, partial_usage_totals(rows)?)))
        .collect()
}
impl StatisticsRepository {
    pub async fn usage_exact_totals(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        filters: StatisticsFilters,
    ) -> Result<TokenTotals, PersistenceError> {
        let plan = ReadPlan::new(from_ms, to_ms)?;
        let scope = ReadScope::new(filters)?;
        let key_sql = scope.request_key_index_sql("r.");
        let mut totals = TokenTotals::default();
        for (start, end) in plan.edges {
            let key_sql = key_sql.clone();
            let rows = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let query = format!("SELECT q.request_record_id,q.component_ordinal,q.direction,q.cache_kind,q.availability,q.quantity FROM request_record r JOIN request_usage_quantity q ON q.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) AND q.measure='TOKEN' AND q.modality='TEXT' AND q.purpose='STANDARD' AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY q.request_record_id,q.component_ordinal,q.quantity_ordinal");
                    diesel_async::RunQueryDsl::load::<PartialUsageLeafRow>(diesel::sql_query(query)
                        .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                        .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                        .bind::<Nullable<Text>,_>(scope.protocol)
                        .bind::<Nullable<Text>,_>(scope.operation)
                        .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                        .bind::<BigInt,_>(scope.policy_mask), &mut **conn).await.map_err(PersistenceError::from)
                })
            })).await?;
            totals
                .merge(partial_usage_totals(rows)?)
                .map_err(arithmetic)?;
        }
        for (start, end, daily) in plan
            .minutes
            .into_iter()
            .map(|(start, end)| (start, end, false))
            .chain(plan.day.into_iter().map(|(start, end)| (start, end, true)))
        {
            totals
                .merge(sum_usage_rollups(database, start, end, daily, filters).await?)
                .map_err(arithmetic)?;
        }
        Ok(totals)
    }

    pub async fn usage_rollups_filtered(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        daily: bool,
        filters: StatisticsFilters,
    ) -> Result<Vec<StatisticsUsageRollup>, PersistenceError> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics usage range".into(),
            )));
        }
        let scope = ReadScope::new(filters)?;
        let table = if daily {
            "statistics_usage_day"
        } else {
            "statistics_usage_minute"
        };
        let policy_sql = scope.policy_sql();
        let key_sql = scope.api_key_index_sql("");
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let query = format!("SELECT bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,uncached_sum,uncached_known_count,uncached_unknown_count,cache_write_sum,cache_write_known_count,cache_write_unknown_count,cache_read_sum,cache_read_known_count,cache_read_unknown_count,output_sum,output_known_count,output_unknown_count,cache_ratio_read_sum,cache_ratio_input_sum,cache_ratio_valid_count FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7){policy_sql} ORDER BY bucket_start_ms,api_key_id,protocol,operation,policy");
                diesel_async::RunQueryDsl::load::<StatisticsUsageRollup>(diesel::sql_query(query)
                    .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                    .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                    .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                    .bind::<Nullable<Text>,_>(scope.protocol)
                    .bind::<Nullable<Text>,_>(scope.operation), &mut **conn)
                    .await.map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn ingest_usage(
        database: &DatabaseRuntime,
        request_record_id: i64,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError> {
        if request_record_id <= 0 || ingested_at < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics usage ingest identity".into(),
            )));
        }
        super::ingest_batch::ingest_selected(
            database,
            request_record_id,
            super::ingest_batch::Family::Usage,
            ingested_at,
        )
        .await
    }
    pub(super) async fn ingest_usage_on_connection<C>(
        conn: &mut C,
        context: &mut super::ingest_context::IngestContext,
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
        let source = context.request(conn).await?;
        if let Some(outcome) = context.check_marker(
            "USAGE",
            "NONE",
            &source.evidence_content_sha256,
            &source.evidence_content_sha256,
        )? {
            return Ok(outcome);
        }
        crate::statistics::ingest_batch::check_budget()?;
        let claimed = diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("UPDATE statistics_ingest_state SET status='INGESTED',ingested_at=$1 WHERE request_record_id=$2 AND family='USAGE' AND amount_kind='NONE' AND schema_epoch={statistics_epoch} AND status='PENDING' AND source_fingerprint=$3")).bind::<BigInt,_>(ingested_at).bind::<BigInt,_>(request_record_id).bind::<Binary,_>(&source.evidence_content_sha256), &mut *conn).await.map_err(PersistenceError::from)?;
        let inserted = if claimed > 0 {
            claimed
        } else {
            crate::statistics::ingest_batch::check_budget()?;
            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES($1,'USAGE','NONE',{statistics_epoch},$2,'INGESTED',$3) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING")).bind::<BigInt,_>(request_record_id).bind::<Binary,_>(&source.evidence_content_sha256).bind::<BigInt,_>(ingested_at), &mut *conn).await.map_err(PersistenceError::from)?
        };
        if inserted == 0 {
            crate::statistics::ingest_batch::check_budget()?;
            let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(diesel::sql_query(format!("SELECT source_fingerprint FROM statistics_ingest_state WHERE request_record_id=$1 AND family='USAGE' AND amount_kind='NONE' AND schema_epoch={statistics_epoch}")).bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
            return if existing.source_fingerprint == source.evidence_content_sha256 {
                Ok(StatisticsIngestOutcome::Existing)
            } else {
                Err(PersistenceError::DatabaseDup(Some(
                    "statistics usage source fingerprint conflict".into(),
                )))
            };
        }
        if statistics_epoch == super::STATISTICS_SCHEMA_EPOCH {
            let operations = context.operations(conn).await?;
            super::operations_projection::write_usage(conn, operations, ingested_at).await?;
        }
        crate::statistics::ingest_batch::check_budget()?;
        let components = diesel_async::RunQueryDsl::load::<ComponentPolicyRow>(diesel::sql_query("SELECT e.component_ordinal,e.provider_id,e.model_id,p.current_name AS provider_name,e.public_name AS model_name,c.billing_mode FROM request_execution_component e JOIN provider p ON p.id=e.provider_id LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE e.request_record_id=$1 ORDER BY e.component_ordinal").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
        crate::statistics::ingest_batch::check_budget()?;
        let leaves = diesel_async::RunQueryDsl::load::<UsageLeafRow>(diesel::sql_query("SELECT component_ordinal,direction,cache_kind,availability,quantity FROM request_usage_quantity WHERE request_record_id=$1 AND measure='TOKEN' AND modality='TEXT' AND purpose='STANDARD' AND observation_scope='COMPONENT' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') ORDER BY component_ordinal,quantity_ordinal").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
        if statistics_epoch >= 2 {
            let personal = context.personal(conn).await?;
            let delta = super::self_projection::usage_delta(personal_tokens(&leaves)?);
            super::self_projection::write_delta(conn, &personal, delta, ingested_at).await?;
        }
        let mut by_component: BTreeMap<i64, ComponentLeaves> = BTreeMap::new();
        for row in leaves {
            by_component
                .entry(row.component_ordinal)
                .or_default()
                .add(row)?;
        }
        let mut by_scope: BTreeMap<(&'static str, i64, String), TokenTotals> = BTreeMap::new();
        let mut lifetime = TokenTotals::default();
        for component in components {
            let Some(leaves) = by_component.remove(&component.component_ordinal) else {
                continue;
            };
            let totals = leaves.totals()?;
            lifetime.merge(totals).map_err(arithmetic)?;
            let policy = component.billing_mode.unwrap_or_else(|| "NO_POLICY".into());
            for (scope_type, scope_id) in [
                ("GLOBAL", 0),
                ("PROVIDER", component.provider_id),
                ("MODEL", component.model_id),
            ] {
                by_scope
                    .entry((scope_type, scope_id, policy.clone()))
                    .or_default()
                    .merge(totals)
                    .map_err(arithmetic)?;
            }
        }
        if !by_component.is_empty() {
            return Err(PersistenceError::DatabaseFatal(Some(
                "orphan token component for statistics".into(),
            )));
        }
        let minute = source.received_at - source.received_at.rem_euclid(60_000);
        let day = source.received_at - source.received_at.rem_euclid(86_400_000);
        for ((scope_type, scope_id, policy), totals) in by_scope {
            let values = [
                amount(totals.uncached_input.known_sum)?,
                count(totals.uncached_input.known_samples)?,
                count(totals.uncached_input.unknown_samples)?,
                amount(totals.cache_write_input.known_sum)?,
                count(totals.cache_write_input.known_samples)?,
                count(totals.cache_write_input.unknown_samples)?,
                amount(totals.cache_read_input.known_sum)?,
                count(totals.cache_read_input.known_samples)?,
                count(totals.cache_read_input.unknown_samples)?,
                amount(totals.output.known_sum)?,
                count(totals.output.known_samples)?,
                count(totals.output.unknown_samples)?,
                amount(totals.cache_ratio.read_tokens)?,
                amount(totals.cache_ratio.total_input_tokens)?,
                count(totals.cache_ratio.valid_components)?,
            ];
            for (table, bucket) in [
                ("statistics_usage_minute", minute),
                ("statistics_usage_day", day),
            ] {
                use super::ingest_batch::accumulator::{Metadata, Row, Value};
                Row::new(
                    table,
                    vec![
                        ("bucket_start_ms", Value::Integer(bucket)),
                        ("scope_type", Value::Text(scope_type.into())),
                        ("scope_id", Value::Integer(scope_id)),
                        ("api_key_id", Value::Integer(source.api_key_id)),
                        ("protocol", Value::Text(source.downstream_protocol.clone())),
                        ("operation", Value::Text(source.operation.clone())),
                        ("policy", Value::Text(policy.clone())),
                    ],
                    USAGE_NUMERIC_COLUMNS.into_iter().zip(values).collect(),
                    vec![],
                    Metadata::Legacy {
                        label: None,
                        created: ingested_at,
                        updated: ingested_at,
                    },
                )?
                .apply(conn)
                .await?;
            }
        }
        super::ingest_batch::accumulator::lifetime(
            conn,
            [
                0,
                0,
                0,
                0,
                amount(lifetime.uncached_input.known_sum)?,
                amount(lifetime.cache_write_input.known_sum)?,
                amount(lifetime.cache_read_input.known_sum)?,
                amount(lifetime.output.known_sum)?,
                amount(lifetime.cache_ratio.read_tokens)?,
                amount(lifetime.cache_ratio.total_input_tokens)?,
                count(lifetime.cache_ratio.valid_components)?,
            ],
            ingested_at,
        )
        .await?;
        Ok(StatisticsIngestOutcome::Inserted)
    }
}
