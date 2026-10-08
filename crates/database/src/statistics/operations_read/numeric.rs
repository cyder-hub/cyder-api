//! Aggregate stored families in the database, with wide integer reconstruction
//! for counts as well as quantities. Rollup rows never leave the database.

use super::{PersistenceError, integrity};
use cyder_domain::statistics::{
    CacheRatio, KnownQuantity, TokenTotals, operations::OperationsRequestCounts,
    quality::QualityOutputRate,
};
use diesel::{
    QueryableByName,
    backend::Backend,
    deserialize::{FromSql, Result as SqlResult},
    row::NamedRow,
    sql_types::BigInt,
};

const COUNTS: [(&str, &str); 19] = [
    ("r", "success_count"),
    ("r", "error_count"),
    ("r", "cancelled_count"),
    ("r", "output_rate_valid_count"),
    ("r", "output_rate_missing_count"),
    ("r", "output_rate_na_count"),
    ("r", "invalid_timing_count"),
    ("r", "upstream_429_count"),
    ("r", "upstream_availability_failure_count"),
    ("u", "component_count"),
    ("u", "uncached_known_count"),
    ("u", "uncached_unknown_count"),
    ("u", "cache_write_known_count"),
    ("u", "cache_write_unknown_count"),
    ("u", "cache_read_known_count"),
    ("u", "cache_read_unknown_count"),
    ("u", "output_known_count"),
    ("u", "output_unknown_count"),
    ("u", "cache_ratio_valid_count"),
];
const WIDE: [(&str, &str); 8] = [
    ("r", "output_rate_tokens"),
    ("r", "output_rate_interval_ms"),
    ("u", "uncached_sum"),
    ("u", "cache_write_sum"),
    ("u", "cache_read_sum"),
    ("u", "output_sum"),
    ("u", "cache_ratio_read_sum"),
    ("u", "cache_ratio_input_sum"),
];

/// A single grouped result; SUM limbs may carry and are checked on decode.
pub(super) struct NumericAggregate {
    counts: [[i64; 4]; 19],
    wide: [[i64; 8]; 8],
}

impl<DB> QueryableByName<DB> for NumericAggregate
where
    DB: Backend,
    i64: FromSql<BigInt, DB>,
{
    fn build<'a>(row: &impl NamedRow<'a, DB>) -> SqlResult<Self> {
        let mut counts = [[0; 4]; 19];
        let mut wide = [[0; 8]; 8];
        for (index, (_, name)) in COUNTS.into_iter().enumerate() {
            counts[index] = super::decode::raw_limbs(row, name)?;
        }
        for (index, (_, name)) in WIDE.into_iter().enumerate() {
            wide[index] = super::decode::raw_limbs(row, name)?;
        }
        Ok(Self { counts, wide })
    }
}

pub(super) fn fields(explicit_status: bool) -> String {
    fields_mode(explicit_status, true)
}
pub(super) fn fields_mode(explicit_status: bool, packed: bool) -> String {
    let counts = COUNTS.into_iter().map(|(alias, name)| {
        let expression = if !explicit_status && name.starts_with("output_rate_") {
            format!("CASE WHEN k.status='SUCCESS' THEN {alias}.{name} ELSE 0 END")
        } else {
            format!("{alias}.{name}")
        };
        super::decode::count_expression(&expression, name, packed)
    });
    let wide = WIDE.into_iter().map(|(alias, name)| {
        super::decode::wide_expression(
            alias,
            name,
            packed,
            !explicit_status && name.starts_with("output_rate_"),
        )
    });
    counts.chain(wide).collect::<Vec<_>>().join(",")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsNumericTotals {
    pub requests: OperationsRequestCounts,
    pub component_count: u64,
    pub tokens: TokenTotals,
    pub output_rate: QualityOutputRate,
    pub invalid_timing_count: u64,
    pub upstream_429_count: u64,
    pub upstream_availability_failure_count: u64,
}

impl NumericAggregate {
    pub(super) fn totals(self) -> Result<StatisticsOperationsNumericTotals, PersistenceError> {
        let mut c = [0_u64; 19];
        let mut w = [0_u128; 8];
        for (index, value) in self.counts.into_iter().enumerate() {
            c[index] = u64::try_from(super::super::wide::sum_limbs(value).map_err(integrity)?)
                .map_err(|_| integrity("count overflow"))?;
        }
        for (index, value) in self.wide.into_iter().enumerate() {
            w[index] = super::super::wide::sum_limbs(value).map_err(integrity)?;
        }
        let requests = OperationsRequestCounts {
            success: c[0],
            error: c[1],
            cancelled: c[2],
        };
        requests.total().map_err(integrity)?;
        Ok(StatisticsOperationsNumericTotals {
            requests,
            component_count: c[9],
            tokens: TokenTotals {
                uncached_input: KnownQuantity {
                    known_sum: w[2],
                    known_samples: c[10],
                    unknown_samples: c[11],
                },
                cache_write_input: KnownQuantity {
                    known_sum: w[3],
                    known_samples: c[12],
                    unknown_samples: c[13],
                },
                cache_read_input: KnownQuantity {
                    known_sum: w[4],
                    known_samples: c[14],
                    unknown_samples: c[15],
                },
                output: KnownQuantity {
                    known_sum: w[5],
                    known_samples: c[16],
                    unknown_samples: c[17],
                },
                cache_ratio: CacheRatio {
                    read_tokens: w[6],
                    total_input_tokens: w[7],
                    valid_components: c[18],
                },
            },
            output_rate: QualityOutputRate {
                output_tokens: w[0],
                interval_ms: w[1],
                valid_samples: c[3],
                missing_samples: c[4],
                not_applicable_samples: c[5],
            },
            invalid_timing_count: c[6],
            upstream_429_count: c[7],
            upstream_availability_failure_count: c[8],
        })
    }
}
