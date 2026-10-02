//! Wide nonnegative SQL aggregation without floating-point money or SQLite
//! SUM overflow at a signed 64-bit total. SQL sums four 16-bit limbs; the
//! domain values are reconstructed with checked u128/i128/u64 arithmetic.

use super::super::self_projection::SELF_NUMERIC_COLUMNS;
use crate::error::PersistenceError;
use cyder_domain::{
    credit::AccountCurrency,
    statistics::{
        CacheRatio, KnownQuantity, RequestTotals, TokenTotals,
        self_statistics::{SelfStatisticsTotals, SelfStatisticsWalletTotals},
    },
};
use diesel::{QueryableByName, sql_types::BigInt};

pub(super) fn read_columns() -> impl Iterator<Item = &'static str> {
    SELF_NUMERIC_COLUMNS
        .into_iter()
        .chain(["wallet_pending_count"])
}

pub(super) fn aggregate_fields(alias: &str) -> String {
    read_columns().flat_map(|column| {
        (0..4).map(move |limb| format!(
            "COALESCE(CAST(SUM(({alias}.{column} >> {}) & 65535) AS BIGINT),0) AS {column}_{limb}", limb * 16))
    }).collect::<Vec<_>>().join(",")
}

#[derive(QueryableByName)]
pub(super) struct AggregateRow {
    #[diesel(sql_type = BigInt)]
    request_count_0: i64,
    #[diesel(sql_type = BigInt)]
    request_count_1: i64,
    #[diesel(sql_type = BigInt)]
    request_count_2: i64,
    #[diesel(sql_type = BigInt)]
    request_count_3: i64,
    #[diesel(sql_type = BigInt)]
    success_count_0: i64,
    #[diesel(sql_type = BigInt)]
    success_count_1: i64,
    #[diesel(sql_type = BigInt)]
    success_count_2: i64,
    #[diesel(sql_type = BigInt)]
    success_count_3: i64,
    #[diesel(sql_type = BigInt)]
    error_count_0: i64,
    #[diesel(sql_type = BigInt)]
    error_count_1: i64,
    #[diesel(sql_type = BigInt)]
    error_count_2: i64,
    #[diesel(sql_type = BigInt)]
    error_count_3: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count_0: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count_1: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count_2: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count_3: i64,
    #[diesel(sql_type = BigInt)]
    uncached_sum_0: i64,
    #[diesel(sql_type = BigInt)]
    uncached_sum_1: i64,
    #[diesel(sql_type = BigInt)]
    uncached_sum_2: i64,
    #[diesel(sql_type = BigInt)]
    uncached_sum_3: i64,
    #[diesel(sql_type = BigInt)]
    uncached_known_count_0: i64,
    #[diesel(sql_type = BigInt)]
    uncached_known_count_1: i64,
    #[diesel(sql_type = BigInt)]
    uncached_known_count_2: i64,
    #[diesel(sql_type = BigInt)]
    uncached_known_count_3: i64,
    #[diesel(sql_type = BigInt)]
    uncached_unknown_count_0: i64,
    #[diesel(sql_type = BigInt)]
    uncached_unknown_count_1: i64,
    #[diesel(sql_type = BigInt)]
    uncached_unknown_count_2: i64,
    #[diesel(sql_type = BigInt)]
    uncached_unknown_count_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_sum_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_sum_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_sum_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_sum_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_known_count_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_known_count_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_known_count_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_known_count_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_unknown_count_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_unknown_count_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_unknown_count_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_write_unknown_count_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_sum_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_sum_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_sum_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_sum_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_known_count_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_known_count_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_known_count_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_known_count_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_unknown_count_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_unknown_count_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_unknown_count_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_read_unknown_count_3: i64,
    #[diesel(sql_type = BigInt)]
    output_sum_0: i64,
    #[diesel(sql_type = BigInt)]
    output_sum_1: i64,
    #[diesel(sql_type = BigInt)]
    output_sum_2: i64,
    #[diesel(sql_type = BigInt)]
    output_sum_3: i64,
    #[diesel(sql_type = BigInt)]
    output_known_count_0: i64,
    #[diesel(sql_type = BigInt)]
    output_known_count_1: i64,
    #[diesel(sql_type = BigInt)]
    output_known_count_2: i64,
    #[diesel(sql_type = BigInt)]
    output_known_count_3: i64,
    #[diesel(sql_type = BigInt)]
    output_unknown_count_0: i64,
    #[diesel(sql_type = BigInt)]
    output_unknown_count_1: i64,
    #[diesel(sql_type = BigInt)]
    output_unknown_count_2: i64,
    #[diesel(sql_type = BigInt)]
    output_unknown_count_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_read_sum_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_input_sum_3: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count_0: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count_1: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count_2: i64,
    #[diesel(sql_type = BigInt)]
    cache_ratio_valid_count_3: i64,
    #[diesel(sql_type = BigInt)]
    wallet_debit_picos_0: i64,
    #[diesel(sql_type = BigInt)]
    wallet_debit_picos_1: i64,
    #[diesel(sql_type = BigInt)]
    wallet_debit_picos_2: i64,
    #[diesel(sql_type = BigInt)]
    wallet_debit_picos_3: i64,
    #[diesel(sql_type = BigInt)]
    wallet_known_count_0: i64,
    #[diesel(sql_type = BigInt)]
    wallet_known_count_1: i64,
    #[diesel(sql_type = BigInt)]
    wallet_known_count_2: i64,
    #[diesel(sql_type = BigInt)]
    wallet_known_count_3: i64,
    #[diesel(sql_type = BigInt)]
    wallet_unknown_count_0: i64,
    #[diesel(sql_type = BigInt)]
    wallet_unknown_count_1: i64,
    #[diesel(sql_type = BigInt)]
    wallet_unknown_count_2: i64,
    #[diesel(sql_type = BigInt)]
    wallet_unknown_count_3: i64,
    #[diesel(sql_type = BigInt)]
    wallet_partial_count_0: i64,
    #[diesel(sql_type = BigInt)]
    wallet_partial_count_1: i64,
    #[diesel(sql_type = BigInt)]
    wallet_partial_count_2: i64,
    #[diesel(sql_type = BigInt)]
    wallet_partial_count_3: i64,
    #[diesel(sql_type = BigInt)]
    wallet_pending_count_0: i64,
    #[diesel(sql_type = BigInt)]
    wallet_pending_count_1: i64,
    #[diesel(sql_type = BigInt)]
    wallet_pending_count_2: i64,
    #[diesel(sql_type = BigInt)]
    wallet_pending_count_3: i64,
}

fn integrity(message: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("personal statistics integrity: {message}")))
}

fn wide(limbs: [i64; 4]) -> Result<u128, PersistenceError> {
    limbs
        .into_iter()
        .enumerate()
        .try_fold(0_u128, |sum, (index, limb)| {
            let limb = u128::try_from(limb).map_err(|_| integrity("negative aggregate limb"))?;
            let value = limb
                .checked_mul(1_u128 << (index * 16))
                .ok_or_else(|| integrity("aggregate overflow"))?;
            sum.checked_add(value)
                .ok_or_else(|| integrity("aggregate overflow"))
        })
}

fn count(value: u128) -> Result<u64, PersistenceError> {
    u64::try_from(value).map_err(|_| integrity("aggregate count overflow"))
}

impl AggregateRow {
    pub(super) fn totals(
        self,
        currency: AccountCurrency,
    ) -> Result<SelfStatisticsTotals, PersistenceError> {
        let request_count = wide([
            self.request_count_0,
            self.request_count_1,
            self.request_count_2,
            self.request_count_3,
        ])?;
        let success_count = wide([
            self.success_count_0,
            self.success_count_1,
            self.success_count_2,
            self.success_count_3,
        ])?;
        let error_count = wide([
            self.error_count_0,
            self.error_count_1,
            self.error_count_2,
            self.error_count_3,
        ])?;
        let cancelled_count = wide([
            self.cancelled_count_0,
            self.cancelled_count_1,
            self.cancelled_count_2,
            self.cancelled_count_3,
        ])?;
        let uncached_sum = wide([
            self.uncached_sum_0,
            self.uncached_sum_1,
            self.uncached_sum_2,
            self.uncached_sum_3,
        ])?;
        let uncached_known_count = wide([
            self.uncached_known_count_0,
            self.uncached_known_count_1,
            self.uncached_known_count_2,
            self.uncached_known_count_3,
        ])?;
        let uncached_unknown_count = wide([
            self.uncached_unknown_count_0,
            self.uncached_unknown_count_1,
            self.uncached_unknown_count_2,
            self.uncached_unknown_count_3,
        ])?;
        let cache_write_sum = wide([
            self.cache_write_sum_0,
            self.cache_write_sum_1,
            self.cache_write_sum_2,
            self.cache_write_sum_3,
        ])?;
        let cache_write_known_count = wide([
            self.cache_write_known_count_0,
            self.cache_write_known_count_1,
            self.cache_write_known_count_2,
            self.cache_write_known_count_3,
        ])?;
        let cache_write_unknown_count = wide([
            self.cache_write_unknown_count_0,
            self.cache_write_unknown_count_1,
            self.cache_write_unknown_count_2,
            self.cache_write_unknown_count_3,
        ])?;
        let cache_read_sum = wide([
            self.cache_read_sum_0,
            self.cache_read_sum_1,
            self.cache_read_sum_2,
            self.cache_read_sum_3,
        ])?;
        let cache_read_known_count = wide([
            self.cache_read_known_count_0,
            self.cache_read_known_count_1,
            self.cache_read_known_count_2,
            self.cache_read_known_count_3,
        ])?;
        let cache_read_unknown_count = wide([
            self.cache_read_unknown_count_0,
            self.cache_read_unknown_count_1,
            self.cache_read_unknown_count_2,
            self.cache_read_unknown_count_3,
        ])?;
        let output_sum = wide([
            self.output_sum_0,
            self.output_sum_1,
            self.output_sum_2,
            self.output_sum_3,
        ])?;
        let output_known_count = wide([
            self.output_known_count_0,
            self.output_known_count_1,
            self.output_known_count_2,
            self.output_known_count_3,
        ])?;
        let output_unknown_count = wide([
            self.output_unknown_count_0,
            self.output_unknown_count_1,
            self.output_unknown_count_2,
            self.output_unknown_count_3,
        ])?;
        let cache_ratio_read_sum = wide([
            self.cache_ratio_read_sum_0,
            self.cache_ratio_read_sum_1,
            self.cache_ratio_read_sum_2,
            self.cache_ratio_read_sum_3,
        ])?;
        let cache_ratio_input_sum = wide([
            self.cache_ratio_input_sum_0,
            self.cache_ratio_input_sum_1,
            self.cache_ratio_input_sum_2,
            self.cache_ratio_input_sum_3,
        ])?;
        let cache_ratio_valid_count = wide([
            self.cache_ratio_valid_count_0,
            self.cache_ratio_valid_count_1,
            self.cache_ratio_valid_count_2,
            self.cache_ratio_valid_count_3,
        ])?;
        let wallet_debit_picos = wide([
            self.wallet_debit_picos_0,
            self.wallet_debit_picos_1,
            self.wallet_debit_picos_2,
            self.wallet_debit_picos_3,
        ])?;
        let wallet_known_count = wide([
            self.wallet_known_count_0,
            self.wallet_known_count_1,
            self.wallet_known_count_2,
            self.wallet_known_count_3,
        ])?;
        let wallet_unknown_count = wide([
            self.wallet_unknown_count_0,
            self.wallet_unknown_count_1,
            self.wallet_unknown_count_2,
            self.wallet_unknown_count_3,
        ])?;
        let wallet_partial_count = wide([
            self.wallet_partial_count_0,
            self.wallet_partial_count_1,
            self.wallet_partial_count_2,
            self.wallet_partial_count_3,
        ])?;
        let wallet_pending_count = wide([
            self.wallet_pending_count_0,
            self.wallet_pending_count_1,
            self.wallet_pending_count_2,
            self.wallet_pending_count_3,
        ])?;
        let requests = RequestTotals {
            success_count: count(success_count)?,
            error_count: count(error_count)?,
            cancelled_count: count(cancelled_count)?,
            ..Default::default()
        };
        if u128::from(
            requests
                .total_count()
                .map_err(|_| integrity("request total overflow"))?,
        ) != request_count
        {
            return Err(integrity("request status counts do not conserve the total"));
        }
        let known = count(wallet_known_count)?;
        let unknown = count(wallet_unknown_count)?;
        let partial = count(wallet_partial_count)?;
        if partial > known {
            return Err(integrity(
                "partial debit coverage exceeds known debit coverage",
            ));
        }
        let pending = count(wallet_pending_count)?;
        Ok(SelfStatisticsTotals {
            requests,
            tokens: TokenTotals {
                uncached_input: KnownQuantity {
                    known_sum: uncached_sum,
                    known_samples: count(uncached_known_count)?,
                    unknown_samples: count(uncached_unknown_count)?,
                },
                cache_write_input: KnownQuantity {
                    known_sum: cache_write_sum,
                    known_samples: count(cache_write_known_count)?,
                    unknown_samples: count(cache_write_unknown_count)?,
                },
                cache_read_input: KnownQuantity {
                    known_sum: cache_read_sum,
                    known_samples: count(cache_read_known_count)?,
                    unknown_samples: count(cache_read_unknown_count)?,
                },
                output: KnownQuantity {
                    known_sum: output_sum,
                    known_samples: count(output_known_count)?,
                    unknown_samples: count(output_unknown_count)?,
                },
                cache_ratio: CacheRatio {
                    read_tokens: cache_ratio_read_sum,
                    total_input_tokens: cache_ratio_input_sum,
                    valid_components: count(cache_ratio_valid_count)?,
                },
            },
            wallet: SelfStatisticsWalletTotals {
                currency: Some(currency),
                known_debit_picos: i128::try_from(wallet_debit_picos)
                    .map_err(|_| integrity("wallet amount overflow"))?,
                known_requests: known,
                unknown_requests: unknown,
                partial_requests: partial,
                pending_requests: pending,
            },
        })
    }
}

// Raw limb sums can carry into the next limb. Normalize them before ordering
// paginated groups, so high request counts retain their exact numeric order.
pub(super) fn request_count_order(alias: &str) -> String {
    let low = format!("{alias}.request_count_0");
    let middle = format!("({alias}.request_count_1+({low}/65536))");
    let upper = format!("({alias}.request_count_2+({middle}/65536))");
    let high = format!("({alias}.request_count_3+({upper}/65536))");
    format!("{high} DESC,({upper}%65536) DESC,({middle}%65536) DESC,({low}%65536) DESC")
}
