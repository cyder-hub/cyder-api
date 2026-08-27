use std::collections::BTreeMap;

use diesel::prelude::*;
use diesel::upsert::excluded;
use diesel::{QueryableByName, sql_query};
use serde::{Deserialize, Serialize};

use super::{
    DbResult,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};
use crate::database::error::PersistenceError;
use crate::db_object;
use crate::domain::usage::{
    UsageCompleteness, UsageDetail, UsageFact, UsageFinality, UsageMeter, UsageValue,
};

db_object! {
    #[derive(Insertable, Queryable, Selectable, Debug, Clone, Serialize, Deserialize)]
    #[diesel(table_name = metric_ingested_request_record)]
    pub struct MetricIngestedRequestRecord {
        pub request_record_id: i64,
        pub received_at: i64,
        pub completed_at: i64,
        pub ingested_at: i64,
    }

    #[derive(Insertable, Queryable, Selectable, Debug, Clone, Serialize, Deserialize)]
    #[diesel(table_name = metric_request_rollup_minute)]
    #[diesel(primary_key(bucket_start_ms, scope_type, scope_id))]
    pub struct MetricRequestRollupMinute {
        pub bucket_start_ms: i64,
        pub scope_type: String,
        pub scope_id: String,
        pub scope_label: Option<String>,
        pub request_count: i64,
        pub success_count: i64,
        pub error_count: i64,
        pub cancelled_count: i64,
        pub time_to_first_response_body_sum_ms: i64,
        pub time_to_first_response_body_count: i64,
        pub ttft_sum_ms: i64,
        pub ttft_count: i64,
        pub total_latency_sum_ms: i64,
        pub total_latency_count: i64,
        pub token_uncached_input_sum: i64,
        pub token_uncached_input_known_count: i64,
        pub token_cache_write_sum: i64,
        pub token_cache_write_known_count: i64,
        pub token_cache_read_sum: i64,
        pub token_cache_read_known_count: i64,
        pub token_output_sum: i64,
        pub token_output_known_count: i64,
        pub request_meter_sum: i64,
        pub request_meter_known_count: i64,
        pub image_input_count_sum: i64,
        pub image_input_count_known_count: i64,
        pub image_output_count_sum: i64,
        pub image_output_count_known_count: i64,
        pub reasoning_output_tokens_sum: i64,
        pub reasoning_output_tokens_known_count: i64,
        pub image_input_tokens_sum: i64,
        pub image_input_tokens_known_count: i64,
        pub image_output_tokens_sum: i64,
        pub image_output_tokens_known_count: i64,
        pub usage_fact_count: i64,
        pub usage_complete_count: i64,
        pub usage_partial_count: i64,
        pub usage_non_final_count: i64,
        pub token_usage_gap_count: i64,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Insertable, Queryable, Selectable, Debug, Clone, Serialize, Deserialize)]
    #[diesel(table_name = metric_http_status_rollup_minute)]
    #[diesel(primary_key(bucket_start_ms, scope_type, scope_id, http_status))]
    pub struct MetricHttpStatusRollupMinute {
        pub bucket_start_ms: i64,
        pub scope_type: String,
        pub scope_id: String,
        pub http_status: i32,
        pub count: i64,
        pub created_at: i64,
        pub updated_at: i64,
    }

}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricRequestWindowAggregate {
    pub scope_type: String,
    pub scope_id: String,
    pub scope_label: Option<String>,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub time_to_first_response_body_sum_ms: i64,
    pub time_to_first_response_body_count: i64,
    pub ttft_sum_ms: i64,
    pub ttft_count: i64,
    pub total_latency_sum_ms: i64,
    pub total_latency_count: i64,
    pub token_uncached_input_sum: i64,
    pub token_uncached_input_known_count: i64,
    pub token_cache_write_sum: i64,
    pub token_cache_write_known_count: i64,
    pub token_cache_read_sum: i64,
    pub token_cache_read_known_count: i64,
    pub token_output_sum: i64,
    pub token_output_known_count: i64,
    pub request_meter_sum: i64,
    pub request_meter_known_count: i64,
    pub image_input_count_sum: i64,
    pub image_input_count_known_count: i64,
    pub image_output_count_sum: i64,
    pub image_output_count_known_count: i64,
    pub reasoning_output_tokens_sum: i64,
    pub reasoning_output_tokens_known_count: i64,
    pub image_input_tokens_sum: i64,
    pub image_input_tokens_known_count: i64,
    pub image_output_tokens_sum: i64,
    pub image_output_tokens_known_count: i64,
    pub usage_fact_count: i64,
    pub usage_complete_count: i64,
    pub usage_partial_count: i64,
    pub usage_non_final_count: i64,
    pub token_usage_gap_count: i64,
    pub last_request_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricHttpStatusCount {
    pub status_code: i32,
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricKnownUsageAggregate {
    pub known_sum: i64,
    pub known_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricUsageAggregate {
    pub token_uncached_input: MetricKnownUsageAggregate,
    pub token_cache_write: MetricKnownUsageAggregate,
    pub token_cache_read: MetricKnownUsageAggregate,
    pub token_output: MetricKnownUsageAggregate,
    pub request_count: MetricKnownUsageAggregate,
    pub image_input_count: MetricKnownUsageAggregate,
    pub image_output_count: MetricKnownUsageAggregate,
    pub reasoning_output_tokens: MetricKnownUsageAggregate,
    pub image_input_tokens: MetricKnownUsageAggregate,
    pub image_output_tokens: MetricKnownUsageAggregate,
    pub usage_fact_count: i64,
    pub usage_complete_count: i64,
    pub usage_partial_count: i64,
    pub usage_non_final_count: i64,
    pub token_usage_gap_count: i64,
    pub known_input_token_lower_bound: i64,
    pub known_token_lower_bound: i64,
}

macro_rules! metric_usage_aggregate_from_row {
    ($row:expr) => {{
        let known_input_token_lower_bound = checked_usage_sum(
            [
                $row.token_uncached_input_sum,
                $row.token_cache_write_sum,
                $row.token_cache_read_sum,
            ],
            "known input token lower bound",
        )?;
        let known_token_lower_bound = checked_usage_sum(
            [known_input_token_lower_bound, $row.token_output_sum],
            "known token lower bound",
        )?;
        Ok(MetricUsageAggregate {
            token_uncached_input: MetricKnownUsageAggregate {
                known_sum: $row.token_uncached_input_sum,
                known_count: $row.token_uncached_input_known_count,
            },
            token_cache_write: MetricKnownUsageAggregate {
                known_sum: $row.token_cache_write_sum,
                known_count: $row.token_cache_write_known_count,
            },
            token_cache_read: MetricKnownUsageAggregate {
                known_sum: $row.token_cache_read_sum,
                known_count: $row.token_cache_read_known_count,
            },
            token_output: MetricKnownUsageAggregate {
                known_sum: $row.token_output_sum,
                known_count: $row.token_output_known_count,
            },
            request_count: MetricKnownUsageAggregate {
                known_sum: $row.request_meter_sum,
                known_count: $row.request_meter_known_count,
            },
            image_input_count: MetricKnownUsageAggregate {
                known_sum: $row.image_input_count_sum,
                known_count: $row.image_input_count_known_count,
            },
            image_output_count: MetricKnownUsageAggregate {
                known_sum: $row.image_output_count_sum,
                known_count: $row.image_output_count_known_count,
            },
            reasoning_output_tokens: MetricKnownUsageAggregate {
                known_sum: $row.reasoning_output_tokens_sum,
                known_count: $row.reasoning_output_tokens_known_count,
            },
            image_input_tokens: MetricKnownUsageAggregate {
                known_sum: $row.image_input_tokens_sum,
                known_count: $row.image_input_tokens_known_count,
            },
            image_output_tokens: MetricKnownUsageAggregate {
                known_sum: $row.image_output_tokens_sum,
                known_count: $row.image_output_tokens_known_count,
            },
            usage_fact_count: $row.usage_fact_count,
            usage_complete_count: $row.usage_complete_count,
            usage_partial_count: $row.usage_partial_count,
            usage_non_final_count: $row.usage_non_final_count,
            token_usage_gap_count: $row.token_usage_gap_count,
            known_input_token_lower_bound,
            known_token_lower_bound,
        })
    }};
}

impl MetricRequestRollupMinute {
    pub fn usage_aggregate(&self) -> DbResult<MetricUsageAggregate> {
        metric_usage_aggregate_from_row!(self)
    }
}

impl MetricRequestWindowAggregate {
    pub fn usage_aggregate(&self) -> DbResult<MetricUsageAggregate> {
        metric_usage_aggregate_from_row!(self)
    }
}

impl MetricKnownUsageAggregate {
    fn checked_add_assign(&mut self, other: &Self, field: &'static str) -> DbResult<()> {
        self.known_sum = self.known_sum.checked_add(other.known_sum).ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some(format!("metrics {field} known sum overflow")))
        })?;
        self.known_count = self
            .known_count
            .checked_add(other.known_count)
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "metrics {field} known count overflow"
                )))
            })?;
        Ok(())
    }
}

impl MetricUsageAggregate {
    pub fn from_usage_fact(usage_fact: Option<&UsageFact>) -> DbResult<Self> {
        let known = |value: Option<UsageValue>| match value {
            Some(UsageValue::Known { quantity, .. }) => MetricKnownUsageAggregate {
                known_sum: quantity.get(),
                known_count: 1,
            },
            Some(UsageValue::NotApplicable | UsageValue::Unavailable) | None => {
                MetricKnownUsageAggregate::default()
            }
        };
        let derived = usage_fact
            .map(UsageFact::derived_totals)
            .transpose()
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "failed to derive UsageFact aggregate: {error}"
                )))
            })?;
        Ok(Self {
            token_uncached_input: known(
                usage_fact.map(|fact| fact.meters().get(UsageMeter::TokenUncachedInput)),
            ),
            token_cache_write: known(
                usage_fact.map(|fact| fact.meters().get(UsageMeter::TokenCacheWrite)),
            ),
            token_cache_read: known(
                usage_fact.map(|fact| fact.meters().get(UsageMeter::TokenCacheRead)),
            ),
            token_output: known(usage_fact.map(|fact| fact.meters().get(UsageMeter::TokenOutput))),
            request_count: known(
                usage_fact.map(|fact| fact.meters().get(UsageMeter::RequestCount)),
            ),
            image_input_count: known(
                usage_fact.map(|fact| fact.meters().get(UsageMeter::ImageInputCount)),
            ),
            image_output_count: known(
                usage_fact.map(|fact| fact.meters().get(UsageMeter::ImageOutputCount)),
            ),
            reasoning_output_tokens: known(
                usage_fact.map(|fact| fact.details().get(UsageDetail::ReasoningOutputTokens)),
            ),
            image_input_tokens: known(
                usage_fact.map(|fact| fact.details().get(UsageDetail::ImageInputTokens)),
            ),
            image_output_tokens: known(
                usage_fact.map(|fact| fact.details().get(UsageDetail::ImageOutputTokens)),
            ),
            usage_fact_count: i64::from(usage_fact.is_some()),
            usage_complete_count: i64::from(matches!(
                usage_fact.map(UsageFact::completeness),
                Some(UsageCompleteness::Complete)
            )),
            usage_partial_count: i64::from(matches!(
                usage_fact.map(UsageFact::completeness),
                Some(UsageCompleteness::Partial)
            )),
            usage_non_final_count: i64::from(matches!(
                usage_fact.map(UsageFact::finality),
                Some(UsageFinality::NonFinal)
            )),
            token_usage_gap_count: i64::from(
                derived
                    .as_ref()
                    .is_some_and(|totals| totals.token_usage_gap),
            ),
            known_input_token_lower_bound: derived
                .as_ref()
                .and_then(|totals| totals.total_input_tokens)
                .map_or_else(
                    || {
                        checked_usage_sum(
                            [
                                known(
                                    usage_fact.map(|fact| {
                                        fact.meters().get(UsageMeter::TokenUncachedInput)
                                    }),
                                )
                                .known_sum,
                                known(
                                    usage_fact
                                        .map(|fact| fact.meters().get(UsageMeter::TokenCacheWrite)),
                                )
                                .known_sum,
                                known(
                                    usage_fact
                                        .map(|fact| fact.meters().get(UsageMeter::TokenCacheRead)),
                                )
                                .known_sum,
                            ],
                            "known input token lower bound",
                        )
                    },
                    Ok,
                )?,
            known_token_lower_bound: derived
                .as_ref()
                .map_or(0, |totals| totals.known_token_lower_bound),
        })
    }

    pub fn checked_add_assign(&mut self, other: &Self) -> DbResult<()> {
        self.token_uncached_input
            .checked_add_assign(&other.token_uncached_input, "token.uncached_input")?;
        self.token_cache_write
            .checked_add_assign(&other.token_cache_write, "token.cache_write")?;
        self.token_cache_read
            .checked_add_assign(&other.token_cache_read, "token.cache_read")?;
        self.token_output
            .checked_add_assign(&other.token_output, "token.output")?;
        self.request_count
            .checked_add_assign(&other.request_count, "request.count")?;
        self.image_input_count
            .checked_add_assign(&other.image_input_count, "image.input_count")?;
        self.image_output_count
            .checked_add_assign(&other.image_output_count, "image.output_count")?;
        self.reasoning_output_tokens
            .checked_add_assign(&other.reasoning_output_tokens, "reasoning_output_tokens")?;
        self.image_input_tokens
            .checked_add_assign(&other.image_input_tokens, "image_input_tokens")?;
        self.image_output_tokens
            .checked_add_assign(&other.image_output_tokens, "image_output_tokens")?;
        macro_rules! add_counter {
            ($field:ident) => {
                self.$field = self.$field.checked_add(other.$field).ok_or_else(|| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "metrics {} overflow",
                        stringify!($field)
                    )))
                })?;
            };
        }
        add_counter!(usage_fact_count);
        add_counter!(usage_complete_count);
        add_counter!(usage_partial_count);
        add_counter!(usage_non_final_count);
        add_counter!(token_usage_gap_count);
        add_counter!(known_input_token_lower_bound);
        add_counter!(known_token_lower_bound);
        Ok(())
    }
}

fn checked_usage_sum<const N: usize>(values: [i64; N], label: &'static str) -> DbResult<i64> {
    values.into_iter().try_fold(0_i64, |sum, value| {
        sum.checked_add(value).ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some(format!("metrics {label} overflow")))
        })
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsRepairDeleteSummary {
    pub deleted_ingest_markers: usize,
    pub deleted_request_rollups: usize,
    pub deleted_http_status_rollups: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, QueryableByName)]
pub struct ReconciliationRequestRecordRef {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub record_id: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub received_at: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}

macro_rules! upsert_request_rollup_delta_async_in_tx {
    ($conn:expr, $delta:expr) => {{
        let query = diesel::insert_into(metric_request_rollup_minute::table)
            .values(MetricRequestRollupMinuteDb::to_db($delta))
            .on_conflict((
                metric_request_rollup_minute::dsl::bucket_start_ms,
                metric_request_rollup_minute::dsl::scope_type,
                metric_request_rollup_minute::dsl::scope_id,
            ))
            .do_update()
            .set((
                metric_request_rollup_minute::dsl::scope_label
                    .eq(excluded(metric_request_rollup_minute::dsl::scope_label)),
                metric_request_rollup_minute::dsl::request_count
                    .eq(metric_request_rollup_minute::dsl::request_count
                        + excluded(metric_request_rollup_minute::dsl::request_count)),
                metric_request_rollup_minute::dsl::success_count
                    .eq(metric_request_rollup_minute::dsl::success_count
                        + excluded(metric_request_rollup_minute::dsl::success_count)),
                metric_request_rollup_minute::dsl::error_count
                    .eq(metric_request_rollup_minute::dsl::error_count
                        + excluded(metric_request_rollup_minute::dsl::error_count)),
                metric_request_rollup_minute::dsl::cancelled_count
                    .eq(metric_request_rollup_minute::dsl::cancelled_count
                        + excluded(metric_request_rollup_minute::dsl::cancelled_count)),
                metric_request_rollup_minute::dsl::time_to_first_response_body_sum_ms.eq(
                    metric_request_rollup_minute::dsl::time_to_first_response_body_sum_ms
                        + excluded(
                            metric_request_rollup_minute::dsl::time_to_first_response_body_sum_ms,
                        ),
                ),
                metric_request_rollup_minute::dsl::time_to_first_response_body_count.eq(
                    metric_request_rollup_minute::dsl::time_to_first_response_body_count
                        + excluded(
                            metric_request_rollup_minute::dsl::time_to_first_response_body_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::ttft_sum_ms
                    .eq(metric_request_rollup_minute::dsl::ttft_sum_ms
                        + excluded(metric_request_rollup_minute::dsl::ttft_sum_ms)),
                metric_request_rollup_minute::dsl::ttft_count
                    .eq(metric_request_rollup_minute::dsl::ttft_count
                        + excluded(metric_request_rollup_minute::dsl::ttft_count)),
                metric_request_rollup_minute::dsl::total_latency_sum_ms
                    .eq(metric_request_rollup_minute::dsl::total_latency_sum_ms
                        + excluded(metric_request_rollup_minute::dsl::total_latency_sum_ms)),
                metric_request_rollup_minute::dsl::total_latency_count
                    .eq(metric_request_rollup_minute::dsl::total_latency_count
                        + excluded(metric_request_rollup_minute::dsl::total_latency_count)),
                metric_request_rollup_minute::dsl::token_uncached_input_sum
                    .eq(metric_request_rollup_minute::dsl::token_uncached_input_sum
                        + excluded(metric_request_rollup_minute::dsl::token_uncached_input_sum)),
                metric_request_rollup_minute::dsl::token_uncached_input_known_count.eq(
                    metric_request_rollup_minute::dsl::token_uncached_input_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::token_uncached_input_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::token_cache_write_sum
                    .eq(metric_request_rollup_minute::dsl::token_cache_write_sum
                        + excluded(metric_request_rollup_minute::dsl::token_cache_write_sum)),
                metric_request_rollup_minute::dsl::token_cache_write_known_count.eq(
                    metric_request_rollup_minute::dsl::token_cache_write_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::token_cache_write_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::token_cache_read_sum
                    .eq(metric_request_rollup_minute::dsl::token_cache_read_sum
                        + excluded(metric_request_rollup_minute::dsl::token_cache_read_sum)),
                metric_request_rollup_minute::dsl::token_cache_read_known_count.eq(
                    metric_request_rollup_minute::dsl::token_cache_read_known_count
                        + excluded(metric_request_rollup_minute::dsl::token_cache_read_known_count),
                ),
                metric_request_rollup_minute::dsl::token_output_sum
                    .eq(metric_request_rollup_minute::dsl::token_output_sum
                        + excluded(metric_request_rollup_minute::dsl::token_output_sum)),
                metric_request_rollup_minute::dsl::token_output_known_count
                    .eq(metric_request_rollup_minute::dsl::token_output_known_count
                        + excluded(metric_request_rollup_minute::dsl::token_output_known_count)),
                metric_request_rollup_minute::dsl::request_meter_sum
                    .eq(metric_request_rollup_minute::dsl::request_meter_sum
                        + excluded(metric_request_rollup_minute::dsl::request_meter_sum)),
                metric_request_rollup_minute::dsl::request_meter_known_count
                    .eq(metric_request_rollup_minute::dsl::request_meter_known_count
                        + excluded(metric_request_rollup_minute::dsl::request_meter_known_count)),
                metric_request_rollup_minute::dsl::image_input_count_sum
                    .eq(metric_request_rollup_minute::dsl::image_input_count_sum
                        + excluded(metric_request_rollup_minute::dsl::image_input_count_sum)),
                metric_request_rollup_minute::dsl::image_input_count_known_count.eq(
                    metric_request_rollup_minute::dsl::image_input_count_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::image_input_count_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::image_output_count_sum
                    .eq(metric_request_rollup_minute::dsl::image_output_count_sum
                        + excluded(metric_request_rollup_minute::dsl::image_output_count_sum)),
                metric_request_rollup_minute::dsl::image_output_count_known_count.eq(
                    metric_request_rollup_minute::dsl::image_output_count_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::image_output_count_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::reasoning_output_tokens_sum.eq(
                    metric_request_rollup_minute::dsl::reasoning_output_tokens_sum
                        + excluded(metric_request_rollup_minute::dsl::reasoning_output_tokens_sum),
                ),
                metric_request_rollup_minute::dsl::reasoning_output_tokens_known_count.eq(
                    metric_request_rollup_minute::dsl::reasoning_output_tokens_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::reasoning_output_tokens_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::image_input_tokens_sum
                    .eq(metric_request_rollup_minute::dsl::image_input_tokens_sum
                        + excluded(metric_request_rollup_minute::dsl::image_input_tokens_sum)),
                metric_request_rollup_minute::dsl::image_input_tokens_known_count.eq(
                    metric_request_rollup_minute::dsl::image_input_tokens_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::image_input_tokens_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::image_output_tokens_sum
                    .eq(metric_request_rollup_minute::dsl::image_output_tokens_sum
                        + excluded(metric_request_rollup_minute::dsl::image_output_tokens_sum)),
                metric_request_rollup_minute::dsl::image_output_tokens_known_count.eq(
                    metric_request_rollup_minute::dsl::image_output_tokens_known_count
                        + excluded(
                            metric_request_rollup_minute::dsl::image_output_tokens_known_count,
                        ),
                ),
                metric_request_rollup_minute::dsl::usage_fact_count
                    .eq(metric_request_rollup_minute::dsl::usage_fact_count
                        + excluded(metric_request_rollup_minute::dsl::usage_fact_count)),
                metric_request_rollup_minute::dsl::usage_complete_count
                    .eq(metric_request_rollup_minute::dsl::usage_complete_count
                        + excluded(metric_request_rollup_minute::dsl::usage_complete_count)),
                metric_request_rollup_minute::dsl::usage_partial_count
                    .eq(metric_request_rollup_minute::dsl::usage_partial_count
                        + excluded(metric_request_rollup_minute::dsl::usage_partial_count)),
                metric_request_rollup_minute::dsl::usage_non_final_count
                    .eq(metric_request_rollup_minute::dsl::usage_non_final_count
                        + excluded(metric_request_rollup_minute::dsl::usage_non_final_count)),
                metric_request_rollup_minute::dsl::token_usage_gap_count
                    .eq(metric_request_rollup_minute::dsl::token_usage_gap_count
                        + excluded(metric_request_rollup_minute::dsl::token_usage_gap_count)),
                metric_request_rollup_minute::dsl::updated_at
                    .eq(excluded(metric_request_rollup_minute::dsl::updated_at)),
            ));
        diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map(|_| ())
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to add request metrics delta for {}:{} bucket {}: {}",
                    $delta.scope_type, $delta.scope_id, $delta.bucket_start_ms, error
                )))
            })
    }};
}

macro_rules! upsert_http_status_rollup_delta_async_in_tx {
    ($conn:expr, $delta:expr) => {{
        let query = diesel::insert_into(metric_http_status_rollup_minute::table)
            .values(MetricHttpStatusRollupMinuteDb::to_db($delta))
            .on_conflict((
                metric_http_status_rollup_minute::dsl::bucket_start_ms,
                metric_http_status_rollup_minute::dsl::scope_type,
                metric_http_status_rollup_minute::dsl::scope_id,
                metric_http_status_rollup_minute::dsl::http_status,
            ))
            .do_update()
            .set((
                metric_http_status_rollup_minute::dsl::count
                    .eq(metric_http_status_rollup_minute::dsl::count
                        + excluded(metric_http_status_rollup_minute::dsl::count)),
                metric_http_status_rollup_minute::dsl::updated_at
                    .eq(excluded(metric_http_status_rollup_minute::dsl::updated_at)),
            ));
        diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map(|_| ())
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to add HTTP status metrics delta for {}:{} status {} bucket {}: {}",
                    $delta.scope_type,
                    $delta.scope_id,
                    $delta.http_status,
                    $delta.bucket_start_ms,
                    error
                )))
            })
    }};
}

mod ingestion;
mod query;

pub use ingestion::{
    count_ingested_request_record_markers, count_uningested_request_records_in_range,
    delete_metrics_data_in_range, ingest_metric_rollups, list_request_record_ids_in_range_after,
    list_uningested_request_record_ids,
};
pub use query::{
    list_http_status_rollup_minutes, list_request_rollup_minutes, query_http_status_breakdown,
    query_request_window_aggregates,
};
#[cfg(test)]
mod tests;
