use cyder_domain::{
    enums::RequestRecordStatus,
    statistics::{RequestTotals, StatisticsArithmeticError, StatisticsFilters, SumCount},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

use super::{
    DatabaseRuntime, DatabaseWorkload, PersistenceError, ReadScope, StatisticsRepository,
    async_db_execute,
};

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone)]
pub(super) struct ReadPlan {
    pub edges: Vec<(i64, i64)>,
    pub minutes: Vec<(i64, i64)>,
    pub day: Option<(i64, i64)>,
}

impl ReadPlan {
    pub fn new(from_ms: i64, to_ms: i64) -> Result<Self, PersistenceError> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid exact statistics range".into(),
            )));
        }
        let first_full = from_ms.checked_add(MINUTE_MS - 1).ok_or_else(|| {
            PersistenceError::ParamInvalid(Some("statistics range overflow".into()))
        })? / MINUTE_MS
            * MINUTE_MS;
        let last_full = to_ms - to_ms.rem_euclid(MINUTE_MS);
        let mut edges = Vec::with_capacity(2);
        if from_ms < first_full {
            edges.push((from_ms, to_ms.min(first_full)));
        }
        if last_full >= first_full && last_full < to_ms {
            edges.push((last_full, to_ms));
        }
        let mut minutes = Vec::with_capacity(2);
        let mut day = None;
        let full_start = first_full;
        let full_end = last_full.max(full_start).min(to_ms);
        if full_start < full_end {
            let day_start = full_start.checked_add(DAY_MS - 1).ok_or_else(|| {
                PersistenceError::ParamInvalid(Some("statistics range overflow".into()))
            })? / DAY_MS
                * DAY_MS;
            let day_end = full_end - full_end.rem_euclid(DAY_MS);
            let left_end = day_start.min(full_end);
            if full_start < left_end {
                minutes.push((full_start, left_end));
            }
            if day_start < day_end {
                day = Some((day_start, day_end));
            }
            let right_start = day_end.max(left_end);
            if right_start < full_end {
                minutes.push((right_start, full_end));
            }
        }
        Ok(Self {
            edges,
            minutes,
            day,
        })
    }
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

fn arithmetic(error: StatisticsArithmeticError) -> PersistenceError {
    PersistenceError::InternalServerError(Some(format!("statistics request arithmetic: {error}")))
}

fn count(value: i64) -> Result<u64, PersistenceError> {
    u64::try_from(value).map_err(|_| {
        PersistenceError::DatabaseFatal(Some("negative statistics request count".into()))
    })
}

async fn sum_rollups(
    database: &DatabaseRuntime,
    from_ms: i64,
    to_ms: i64,
    daily: bool,
    filters: StatisticsFilters,
) -> Result<RequestTotals, PersistenceError> {
    let scope = ReadScope::new(filters)?;
    let table = if daily {
        "statistics_request_day"
    } else {
        "statistics_request_minute"
    };
    let key_sql = scope.api_key_index_sql("");
    let fields = [
        "request_count",
        "success_count",
        "error_count",
        "cancelled_count",
        "duration_sum_ms",
        "duration_count",
        "ttft_sum_ms",
        "ttft_count",
    ]
    .into_iter()
    .map(|field| format!("COALESCE(CAST(SUM({field}) AS BIGINT),0) AS {field}"))
    .collect::<Vec<_>>()
    .join(",");
    let row = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        async_db_execute!(connection as conn, no_models, {
            let query = format!("SELECT {fields} FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7) AND ($8=0 OR (policy_signature & $8)<>0)");
            diesel_async::RunQueryDsl::get_result::<RequestSumRow>(diesel::sql_query(query)
                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                .bind::<Nullable<Text>,_>(scope.protocol)
                .bind::<Nullable<Text>,_>(scope.operation)
                .bind::<BigInt,_>(scope.policy_mask), &mut **conn)
                .await.map_err(PersistenceError::from)
        })
    })).await?;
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
    if totals.total_count().map_err(arithmetic)? != count(row.request_count)? {
        return Err(PersistenceError::DatabaseFatal(Some(
            "statistics request rollup count mismatch".into(),
        )));
    }
    Ok(totals)
}

async fn fold_partial(
    database: &DatabaseRuntime,
    from_ms: i64,
    to_ms: i64,
    filters: StatisticsFilters,
    totals: &mut RequestTotals,
) -> Result<(), PersistenceError> {
    if to_ms <= from_ms {
        return Ok(());
    }
    let scope = ReadScope::new(filters)?;
    let key_sql = scope.request_key_index_sql("r.");
    let component_clause = " AND (($6='GLOBAL' AND $7=0 AND $8=0) OR EXISTS (SELECT 1 FROM request_execution_component e LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE e.request_record_id=r.record_id AND ($6<>'PROVIDER' OR e.provider_id=$7) AND ($6<>'MODEL' OR e.model_id=$7) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0)))";
    let rows = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        async_db_execute!(connection as conn, no_models, {
            let query = format!("SELECT r.status,r.total_duration_ms,r.first_token_after_ms FROM request_record r WHERE r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5){component_clause} ORDER BY r.received_at,r.record_id");
            diesel_async::RunQueryDsl::load::<PartialRequestRow>(diesel::sql_query(query)
                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                .bind::<Nullable<Text>,_>(scope.protocol)
                .bind::<Nullable<Text>,_>(scope.operation)
                .bind::<Text,_>(scope.scope_type)
                .bind::<BigInt,_>(scope.scope_id)
                .bind::<BigInt,_>(scope.policy_mask), &mut **conn)
                .await.map_err(PersistenceError::from)
        })
    })).await?;
    for row in rows {
        let status = match row.status.as_str() {
            "SUCCESS" => RequestRecordStatus::Success,
            "ERROR" => RequestRecordStatus::Error,
            "CANCELLED" => RequestRecordStatus::Cancelled,
            _ => {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "invalid terminal statistics status".into(),
                )));
            }
        };
        totals
            .add(status, row.total_duration_ms, row.first_token_after_ms)
            .map_err(arithmetic)?;
    }
    Ok(())
}

impl StatisticsRepository {
    /// Full UTC days use day projections, remaining complete minutes use minute
    /// projections, and only the two partial edge minutes touch indexed facts.
    pub async fn request_exact_totals(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        filters: StatisticsFilters,
    ) -> Result<RequestTotals, PersistenceError> {
        let plan = ReadPlan::new(from_ms, to_ms)?;
        ReadScope::new(filters)?;
        let mut totals = RequestTotals::default();
        for (start, end) in plan.edges {
            fold_partial(database, start, end, filters, &mut totals).await?;
        }
        for (start, end) in plan.minutes {
            totals
                .merge(sum_rollups(database, start, end, false, filters).await?)
                .map_err(arithmetic)?;
        }
        if let Some((start, end)) = plan.day {
            totals
                .merge(sum_rollups(database, start, end, true, filters).await?)
                .map_err(arithmetic)?;
        }
        Ok(totals)
    }
}
