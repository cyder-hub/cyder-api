//! User-bound home statistics. Lifetime totals use day/minute projections and
//! indexed edge facts; today's series reads only the User's minute rollups.

use cyder_domain::statistics::{
    MoneyMetric, RequestTotals, StatisticsFilters, SumCount, TokenTotals,
};

use super::{
    DatabaseRuntime, PersistenceError, StatisticsBucketRange, StatisticsMoneyKind,
    StatisticsMoneyTotals, StatisticsProjectionStatus, StatisticsRepository, read::ReadPlan,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfTotals {
    pub requests: RequestTotals,
    pub usage: TokenTotals,
    pub wallet_currency: String,
    pub wallet: StatisticsMoneyTotals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfHome {
    pub projection: StatisticsProjectionStatus,
    pub lifetime: StatisticsSelfTotals,
    pub today: StatisticsSelfTotals,
    pub trend: Vec<StatisticsSelfTotals>,
}

fn invalid(message: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(message.to_owned()))
}

fn arithmetic(error: impl std::fmt::Display) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("self statistics arithmetic: {error}")))
}

fn count(value: i64) -> Result<u64, PersistenceError> {
    u64::try_from(value).map_err(|_| invalid("negative self statistics rollup"))
}

fn rollup_requests(
    row: &super::StatisticsRequestRollup,
) -> Result<RequestTotals, PersistenceError> {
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
        return Err(invalid("self request rollup count mismatch"));
    }
    Ok(totals)
}

fn selected_wallet(
    totals: std::collections::BTreeMap<String, StatisticsMoneyTotals>,
    currency: &str,
) -> Result<StatisticsMoneyTotals, PersistenceError> {
    if totals.keys().any(|key| key != currency) {
        return Err(invalid("User wallet projection currency mismatch"));
    }
    Ok(totals.get(currency).copied().unwrap_or_default())
}

async fn exact(
    database: &DatabaseRuntime,
    start: i64,
    end: i64,
    filters: StatisticsFilters,
    currency: &str,
) -> Result<StatisticsSelfTotals, PersistenceError> {
    let requests =
        StatisticsRepository::request_exact_totals(database, start, end, filters).await?;
    let usage = StatisticsRepository::usage_exact_totals(database, start, end, filters).await?;
    let wallet = selected_wallet(
        StatisticsRepository::money_exact_totals(
            database,
            start,
            end,
            filters,
            MoneyMetric::WalletDebit,
        )
        .await?,
        currency,
    )?;
    Ok(StatisticsSelfTotals {
        requests,
        usage,
        wallet_currency: currency.to_owned(),
        wallet,
    })
}

fn bucket_index(
    buckets: &[StatisticsBucketRange],
    timestamp: i64,
) -> Result<usize, PersistenceError> {
    let index = buckets.partition_point(|bucket| bucket.end_ms <= timestamp);
    if buckets
        .get(index)
        .is_none_or(|bucket| bucket.start_ms > timestamp)
    {
        return Err(invalid("self statistics rollup outside display range"));
    }
    Ok(index)
}

impl StatisticsRepository {
    /// The User ID is mandatory. The read never opens global lifetime,
    /// resources, ranks, or unscoped request facts.
    pub async fn self_home(
        database: &DatabaseRuntime,
        user_id: i64,
        currency: &str,
        from_ms: i64,
        to_ms: i64,
        buckets: Vec<StatisticsBucketRange>,
    ) -> Result<StatisticsSelfHome, PersistenceError> {
        if user_id <= 0
            || currency.is_empty()
            || from_ms < 0
            || to_ms <= from_ms
            || buckets.is_empty()
            || buckets.first().unwrap().start_ms != from_ms
            || buckets.last().unwrap().end_ms != to_ms
            || buckets
                .windows(2)
                .any(|pair| pair[0].end_ms != pair[1].start_ms)
            || buckets
                .iter()
                .any(|bucket| bucket.start_ms >= bucket.end_ms)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid self statistics range".into(),
            )));
        }
        let filters = StatisticsFilters {
            user_id: Some(user_id),
            ..Default::default()
        };
        let projection = Self::projection_status(database).await?;
        // All lifetime reads are scoped to current and retained Key ownership.
        let lifetime = exact(database, 0, to_ms, filters, currency).await?;
        let today = exact(database, from_ms, to_ms, filters, currency).await?;
        let mut trend = vec![
            StatisticsSelfTotals {
                requests: RequestTotals::default(),
                usage: TokenTotals::default(),
                wallet_currency: currency.to_owned(),
                wallet: StatisticsMoneyTotals::default(),
            };
            buckets.len()
        ];
        let plan = ReadPlan::new(from_ms, to_ms)?;
        // Five-minute display boundaries are minute-aligned in configured
        // modern timezones. A historical subminute timezone is rejected instead
        // of silently misallocating a minute projection between buckets.
        if buckets
            .iter()
            .skip(1)
            .any(|bucket| bucket.start_ms % 60_000 != 0)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "unaligned self statistics bucket".into(),
            )));
        }
        let full_start =
            from_ms.div_euclid(60_000) * 60_000 + if from_ms % 60_000 == 0 { 0 } else { 60_000 };
        let full_end = to_ms.div_euclid(60_000) * 60_000;
        if full_start < full_end {
            for row in
                Self::request_rollups_filtered(database, full_start, full_end, false, filters)
                    .await?
            {
                let index = bucket_index(&buckets, row.bucket_start_ms)?;
                trend[index]
                    .requests
                    .merge(rollup_requests(&row)?)
                    .map_err(arithmetic)?;
            }
            for row in
                Self::usage_rollups_filtered(database, full_start, full_end, false, filters).await?
            {
                let index = bucket_index(&buckets, row.bucket_start_ms)?;
                trend[index]
                    .usage
                    .merge(row.totals()?)
                    .map_err(arithmetic)?;
            }
            for row in Self::money_rollups_filtered(
                database,
                full_start,
                full_end,
                false,
                filters,
                StatisticsMoneyKind::WalletDebit,
            )
            .await?
            {
                if row.source_currency_code != currency {
                    return Err(invalid("User wallet projection currency mismatch"));
                }
                let index = bucket_index(&buckets, row.bucket_start_ms)?;
                trend[index].wallet.add(row.wallet_totals()?)?;
            }
        }
        for (start, end) in plan.edges {
            let index = bucket_index(&buckets, start)?;
            let edge = exact(database, start, end, filters, currency).await?;
            trend[index]
                .requests
                .merge(edge.requests)
                .map_err(arithmetic)?;
            trend[index].usage.merge(edge.usage).map_err(arithmetic)?;
            trend[index].wallet.add(edge.wallet)?;
        }
        Ok(StatisticsSelfHome {
            projection,
            lifetime,
            today,
            trend,
        })
    }
}
