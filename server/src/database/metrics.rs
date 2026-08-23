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
use crate::controller::BaseError;
use crate::db_object;
use crate::usage::{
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
            BaseError::DatabaseFatal(Some(format!("metrics {field} known sum overflow")))
        })?;
        self.known_count = self
            .known_count
            .checked_add(other.known_count)
            .ok_or_else(|| {
                BaseError::DatabaseFatal(Some(format!("metrics {field} known count overflow")))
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
                BaseError::DatabaseFatal(Some(format!(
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
                    BaseError::DatabaseFatal(Some(format!(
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
        sum.checked_add(value)
            .ok_or_else(|| BaseError::DatabaseFatal(Some(format!("metrics {label} overflow"))))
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
                BaseError::DatabaseFatal(Some(format!(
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
                BaseError::DatabaseFatal(Some(format!(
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

pub async fn ingest_metric_rollups(
    database: &DatabaseRuntime,
    marker: &MetricIngestedRequestRecord,
    request_rollups: &[MetricRequestRollupMinute],
    http_status_rollups: &[MetricHttpStatusRollupMinute],
) -> DbResult<bool> {
    let marker = marker.clone();
    let request_rollups = request_rollups.to_vec();
    let http_status_rollups = http_status_rollups.to_vec();
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    use diesel_async::AsyncConnection;
                    conn.transaction(async move |conn| {
                        let query = diesel::insert_into(metric_ingested_request_record::table)
                            .values(MetricIngestedRequestRecordDb::to_db(&marker))
                            .on_conflict(metric_ingested_request_record::dsl::request_record_id)
                            .do_nothing();
                        let inserted = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                BaseError::DatabaseFatal(Some(format!(
                                    "Failed to insert metrics ingest marker for request_record {}: {}",
                                    marker.request_record_id, error
                                )))
                            })?;
                        if inserted == 0 {
                            return Ok(false);
                        }
                        for delta in &request_rollups {
                            upsert_request_rollup_delta_async_in_tx!(conn, delta)?;
                        }
                        for delta in &http_status_rollups {
                            upsert_http_status_rollup_delta_async_in_tx!(conn, delta)?;
                        }
                        Ok(true)
                    })
                    .await
                })
            })
        })
        .await
}

pub async fn delete_metrics_data_in_range(
    database: &DatabaseRuntime,
    marker_start_time_ms: i64,
    marker_end_time_ms: i64,
    rollup_start_time_ms: i64,
    rollup_end_time_ms: i64,
) -> DbResult<MetricsRepairDeleteSummary> {
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    use diesel_async::AsyncConnection;
                    conn.transaction(async move |conn| {
                        let status_query = diesel::delete(
                            metric_http_status_rollup_minute::table
                                .filter(
                                    metric_http_status_rollup_minute::dsl::bucket_start_ms
                                        .ge(rollup_start_time_ms),
                                )
                                .filter(
                                    metric_http_status_rollup_minute::dsl::bucket_start_ms
                                        .lt(rollup_end_time_ms),
                                ),
                        );
                        let deleted_http_status_rollups =
                            diesel_async::RunQueryDsl::execute(status_query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to delete HTTP status metrics rollups {}..{}: {}",
                                        rollup_start_time_ms, rollup_end_time_ms, error
                                    )))
                                })?;
                        let request_query = diesel::delete(
                            metric_request_rollup_minute::table
                                .filter(
                                    metric_request_rollup_minute::dsl::bucket_start_ms
                                        .ge(rollup_start_time_ms),
                                )
                                .filter(
                                    metric_request_rollup_minute::dsl::bucket_start_ms
                                        .lt(rollup_end_time_ms),
                                ),
                        );
                        let deleted_request_rollups =
                            diesel_async::RunQueryDsl::execute(request_query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to delete request metrics rollups {}..{}: {}",
                                        rollup_start_time_ms, rollup_end_time_ms, error
                                    )))
                                })?;
                        let marker_query = diesel::delete(
                            metric_ingested_request_record::table
                                .filter(
                                    metric_ingested_request_record::dsl::received_at
                                        .ge(marker_start_time_ms),
                                )
                                .filter(
                                    metric_ingested_request_record::dsl::received_at
                                        .lt(marker_end_time_ms),
                                ),
                        );
                        let deleted_ingest_markers =
                            diesel_async::RunQueryDsl::execute(marker_query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to delete metrics ingest markers {}..{}: {}",
                                        marker_start_time_ms, marker_end_time_ms, error
                                    )))
                                })?;
                        Ok(MetricsRepairDeleteSummary {
                            deleted_ingest_markers,
                            deleted_request_rollups,
                            deleted_http_status_rollups,
                        })
                    })
                    .await
                })
            })
        })
        .await
}

pub async fn count_ingested_request_record_markers(database: &DatabaseRuntime) -> DbResult<i64> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let query = metric_ingested_request_record::table.count();
                    diesel_async::RunQueryDsl::get_result::<i64>(query, &mut **conn)
                        .await
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to count metrics ingest markers: {}",
                                error
                            )))
                        })
                })
            })
        })
        .await
}

pub async fn count_uningested_request_records_in_range(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
) -> DbResult<i64> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let result = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let query = sql_query(
                            "SELECT COUNT(*) AS count
                             FROM request_record rr
                             LEFT JOIN metric_ingested_request_record marker
                               ON marker.request_record_id = rr.record_id
                             WHERE rr.received_at >= $1
                               AND rr.received_at < $2
                               AND marker.request_record_id IS NULL",
                        )
                        .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(end_time_ms);
                        diesel_async::RunQueryDsl::get_result::<CountRow>(query, &mut **conn).await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let query = sql_query(
                            "SELECT COUNT(*) AS count
                             FROM request_record rr
                             LEFT JOIN metric_ingested_request_record marker
                               ON marker.request_record_id = rr.record_id
                             WHERE rr.received_at >= ?
                               AND rr.received_at < ?
                               AND marker.request_record_id IS NULL",
                        )
                        .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(end_time_ms);
                        diesel_async::RunQueryDsl::get_result::<CountRow>(query, &mut **conn).await
                    }
                };
                result.map(|row| row.count).map_err(|error| {
                    BaseError::DatabaseFatal(Some(format!(
                        "Failed to count uningested RequestRecords {}..{}: {}",
                        start_time_ms, end_time_ms, error
                    )))
                })
            })
        })
        .await
}

pub async fn list_uningested_request_record_ids(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    limit: i64,
) -> DbResult<Vec<ReconciliationRequestRecordRef>> {
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let result = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let query = sql_query(
                            "SELECT rr.record_id AS record_id, rr.received_at AS received_at
                             FROM request_record rr
                             LEFT JOIN metric_ingested_request_record marker
                               ON marker.request_record_id = rr.record_id
                             WHERE rr.received_at >= $1
                               AND rr.received_at < $2
                               AND marker.request_record_id IS NULL
                             ORDER BY rr.received_at ASC, rr.record_id ASC
                             LIMIT $3",
                        )
                        .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(limit);
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            query,
                            &mut **conn,
                        )
                        .await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let query = sql_query(
                            "SELECT rr.record_id AS record_id, rr.received_at AS received_at
                             FROM request_record rr
                             LEFT JOIN metric_ingested_request_record marker
                               ON marker.request_record_id = rr.record_id
                             WHERE rr.received_at >= ?
                               AND rr.received_at < ?
                               AND marker.request_record_id IS NULL
                             ORDER BY rr.received_at ASC, rr.record_id ASC
                             LIMIT ?",
                        )
                        .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(limit);
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            query,
                            &mut **conn,
                        )
                        .await
                    }
                };
                result.map_err(|error| {
                    BaseError::DatabaseFatal(Some(format!(
                        "Failed to list uningested RequestRecords {}..{}: {}",
                        start_time_ms, end_time_ms, error
                    )))
                })
            })
        })
        .await
}

pub async fn list_request_record_ids_in_range_after(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    after_received_at: i64,
    after_request_record_id: i64,
    limit: i64,
) -> DbResult<Vec<ReconciliationRequestRecordRef>> {
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let result = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let query = sql_query(
                            "SELECT rr.record_id AS record_id, rr.received_at AS received_at
                             FROM request_record rr
                             WHERE rr.received_at >= $1
                               AND rr.received_at < $2
                               AND (
                                   rr.received_at > $3
                                   OR (rr.received_at = $3 AND rr.record_id > $4)
                               )
                             ORDER BY rr.received_at ASC, rr.record_id ASC
                             LIMIT $5",
                        )
                        .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(after_received_at)
                        .bind::<diesel::sql_types::BigInt, _>(after_request_record_id)
                        .bind::<diesel::sql_types::BigInt, _>(limit);
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            query,
                            &mut **conn,
                        )
                        .await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let query = sql_query(
                            "SELECT rr.record_id AS record_id, rr.received_at AS received_at
                             FROM request_record rr
                             WHERE rr.received_at >= ?
                               AND rr.received_at < ?
                               AND (
                                   rr.received_at > ?
                                   OR (rr.received_at = ? AND rr.record_id > ?)
                               )
                             ORDER BY rr.received_at ASC, rr.record_id ASC
                             LIMIT ?",
                        )
                        .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                        .bind::<diesel::sql_types::BigInt, _>(after_received_at)
                        .bind::<diesel::sql_types::BigInt, _>(after_received_at)
                        .bind::<diesel::sql_types::BigInt, _>(after_request_record_id)
                        .bind::<diesel::sql_types::BigInt, _>(limit);
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            query,
                            &mut **conn,
                        )
                        .await
                    }
                };
                result.map_err(|error| {
                    BaseError::DatabaseFatal(Some(format!(
                        "Failed to list RequestRecords {}..{} after {}:{}: {}",
                        start_time_ms,
                        end_time_ms,
                        after_received_at,
                        after_request_record_id,
                        error
                    )))
                })
            })
        })
        .await
}

pub async fn query_request_window_aggregates(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: Option<&str>,
    scope_id_filter: Option<&str>,
) -> DbResult<Vec<MetricRequestWindowAggregate>> {
    let scope_type_filter = scope_type_filter.map(str::to_string);
    let scope_id_filter = scope_id_filter.map(str::to_string);
    let rows = database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = metric_request_rollup_minute::table
                        .filter(
                            metric_request_rollup_minute::dsl::bucket_start_ms.ge(start_time_ms),
                        )
                        .filter(metric_request_rollup_minute::dsl::bucket_start_ms.lt(end_time_ms))
                        .into_boxed();
                    if let Some(scope_type_filter) = scope_type_filter.as_deref() {
                        query = query.filter(
                            metric_request_rollup_minute::dsl::scope_type.eq(scope_type_filter),
                        );
                    }
                    if let Some(scope_id_filter) = scope_id_filter.as_deref() {
                        query = query.filter(
                            metric_request_rollup_minute::dsl::scope_id.eq(scope_id_filter),
                        );
                    }
                    let query = query.select(MetricRequestRollupMinuteDb::as_select());
                    diesel_async::RunQueryDsl::load::<MetricRequestRollupMinuteDb>(
                        query,
                        &mut **conn,
                    )
                    .await
                    .map(|rows| {
                        rows.into_iter()
                            .map(MetricRequestRollupMinuteDb::from_db)
                            .collect::<Vec<_>>()
                    })
                    .map_err(|error| {
                        BaseError::DatabaseFatal(Some(format!(
                            "Failed to query request metrics window {}..{}: {}",
                            start_time_ms, end_time_ms, error
                        )))
                    })
                })
            })
        })
        .await?;
    Ok(aggregate_request_rows(rows))
}

pub async fn list_request_rollup_minutes(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: Option<&str>,
    scope_id_filter: Option<&str>,
) -> DbResult<Vec<MetricRequestRollupMinute>> {
    let scope_type_filter = scope_type_filter.map(str::to_string);
    let scope_id_filter = scope_id_filter.map(str::to_string);
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = metric_request_rollup_minute::table
                        .filter(
                            metric_request_rollup_minute::dsl::bucket_start_ms.ge(start_time_ms),
                        )
                        .filter(metric_request_rollup_minute::dsl::bucket_start_ms.lt(end_time_ms))
                        .into_boxed();
                    if let Some(scope_type_filter) = scope_type_filter.as_deref() {
                        query = query.filter(
                            metric_request_rollup_minute::dsl::scope_type.eq(scope_type_filter),
                        );
                    }
                    if let Some(scope_id_filter) = scope_id_filter.as_deref() {
                        query = query.filter(
                            metric_request_rollup_minute::dsl::scope_id.eq(scope_id_filter),
                        );
                    }
                    let query = query
                        .order(metric_request_rollup_minute::dsl::bucket_start_ms.asc())
                        .select(MetricRequestRollupMinuteDb::as_select());
                    diesel_async::RunQueryDsl::load::<MetricRequestRollupMinuteDb>(
                        query,
                        &mut **conn,
                    )
                    .await
                    .map(|rows| {
                        rows.into_iter()
                            .map(MetricRequestRollupMinuteDb::from_db)
                            .collect()
                    })
                    .map_err(|error| {
                        BaseError::DatabaseFatal(Some(format!(
                            "Failed to list request metrics rollup minutes {}..{}: {}",
                            start_time_ms, end_time_ms, error
                        )))
                    })
                })
            })
        })
        .await
}

pub async fn query_http_status_breakdown(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: &str,
    scope_id_filter: &str,
) -> DbResult<Vec<MetricHttpStatusCount>> {
    let scope_type_filter = scope_type_filter.to_string();
    let scope_id_filter = scope_id_filter.to_string();
    let rows = database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let query = metric_http_status_rollup_minute::table
                        .filter(
                            metric_http_status_rollup_minute::dsl::bucket_start_ms
                                .ge(start_time_ms),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::bucket_start_ms.lt(end_time_ms),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::scope_type
                                .eq(&scope_type_filter),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::scope_id.eq(&scope_id_filter),
                        )
                        .select(MetricHttpStatusRollupMinuteDb::as_select());
                    diesel_async::RunQueryDsl::load::<MetricHttpStatusRollupMinuteDb>(
                        query,
                        &mut **conn,
                    )
                    .await
                    .map(|rows| {
                        rows.into_iter()
                            .map(MetricHttpStatusRollupMinuteDb::from_db)
                            .collect::<Vec<_>>()
                    })
                    .map_err(|error| {
                        BaseError::DatabaseFatal(Some(format!(
                            "Failed to query HTTP status metrics window {}..{} for {}:{}: {}",
                            start_time_ms, end_time_ms, scope_type_filter, scope_id_filter, error
                        )))
                    })
                })
            })
        })
        .await?;
    let mut by_status = BTreeMap::<i32, i64>::new();
    for row in rows {
        *by_status.entry(row.http_status).or_default() += row.count;
    }
    let mut result = by_status
        .into_iter()
        .map(|(status_code, count)| MetricHttpStatusCount { status_code, count })
        .collect::<Vec<_>>();
    result.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.status_code.cmp(&right.status_code))
    });
    Ok(result)
}

pub async fn list_http_status_rollup_minutes(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: &str,
    scope_id_filter: Option<&str>,
) -> DbResult<Vec<MetricHttpStatusRollupMinute>> {
    let scope_type_filter = scope_type_filter.to_string();
    let scope_id_filter = scope_id_filter.map(str::to_string);
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = metric_http_status_rollup_minute::table
                        .filter(
                            metric_http_status_rollup_minute::dsl::bucket_start_ms
                                .ge(start_time_ms),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::bucket_start_ms.lt(end_time_ms),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::scope_type
                                .eq(&scope_type_filter),
                        )
                        .into_boxed();
                    if let Some(scope_id_filter) = scope_id_filter.as_deref() {
                        query = query.filter(
                            metric_http_status_rollup_minute::dsl::scope_id.eq(scope_id_filter),
                        );
                    }
                    let query = query.select(MetricHttpStatusRollupMinuteDb::as_select());
                    diesel_async::RunQueryDsl::load::<MetricHttpStatusRollupMinuteDb>(
                        query,
                        &mut **conn,
                    )
                    .await
                    .map(|rows| {
                        rows.into_iter()
                            .map(MetricHttpStatusRollupMinuteDb::from_db)
                            .collect()
                    })
                    .map_err(|error| {
                        BaseError::DatabaseFatal(Some(format!(
                            "Failed to list HTTP status metrics window {}..{} for {}: {}",
                            start_time_ms, end_time_ms, scope_type_filter, error
                        )))
                    })
                })
            })
        })
        .await
}

fn aggregate_request_rows(
    rows: Vec<MetricRequestRollupMinute>,
) -> Vec<MetricRequestWindowAggregate> {
    let mut by_scope = BTreeMap::<(String, String), MetricRequestWindowAggregate>::new();
    for row in rows {
        let entry = by_scope
            .entry((row.scope_type.clone(), row.scope_id.clone()))
            .or_insert_with(|| MetricRequestWindowAggregate {
                scope_type: row.scope_type.clone(),
                scope_id: row.scope_id.clone(),
                scope_label: row.scope_label.clone(),
                ..Default::default()
            });
        if row.scope_label.is_some() {
            entry.scope_label = row.scope_label;
        }
        entry.request_count += row.request_count;
        entry.success_count += row.success_count;
        entry.error_count += row.error_count;
        entry.cancelled_count += row.cancelled_count;
        entry.time_to_first_response_body_sum_ms += row.time_to_first_response_body_sum_ms;
        entry.time_to_first_response_body_count += row.time_to_first_response_body_count;
        entry.ttft_sum_ms += row.ttft_sum_ms;
        entry.ttft_count += row.ttft_count;
        entry.total_latency_sum_ms += row.total_latency_sum_ms;
        entry.total_latency_count += row.total_latency_count;
        entry.token_uncached_input_sum += row.token_uncached_input_sum;
        entry.token_uncached_input_known_count += row.token_uncached_input_known_count;
        entry.token_cache_write_sum += row.token_cache_write_sum;
        entry.token_cache_write_known_count += row.token_cache_write_known_count;
        entry.token_cache_read_sum += row.token_cache_read_sum;
        entry.token_cache_read_known_count += row.token_cache_read_known_count;
        entry.token_output_sum += row.token_output_sum;
        entry.token_output_known_count += row.token_output_known_count;
        entry.request_meter_sum += row.request_meter_sum;
        entry.request_meter_known_count += row.request_meter_known_count;
        entry.image_input_count_sum += row.image_input_count_sum;
        entry.image_input_count_known_count += row.image_input_count_known_count;
        entry.image_output_count_sum += row.image_output_count_sum;
        entry.image_output_count_known_count += row.image_output_count_known_count;
        entry.reasoning_output_tokens_sum += row.reasoning_output_tokens_sum;
        entry.reasoning_output_tokens_known_count += row.reasoning_output_tokens_known_count;
        entry.image_input_tokens_sum += row.image_input_tokens_sum;
        entry.image_input_tokens_known_count += row.image_input_tokens_known_count;
        entry.image_output_tokens_sum += row.image_output_tokens_sum;
        entry.image_output_tokens_known_count += row.image_output_tokens_known_count;
        entry.usage_fact_count += row.usage_fact_count;
        entry.usage_complete_count += row.usage_complete_count;
        entry.usage_partial_count += row.usage_partial_count;
        entry.usage_non_final_count += row.usage_non_final_count;
        entry.token_usage_gap_count += row.token_usage_gap_count;
        if row.request_count > 0 {
            update_latest_ms(&mut entry.last_request_at, row.bucket_start_ms);
        }
        if row.success_count > 0 {
            update_latest_ms(&mut entry.last_success_at, row.bucket_start_ms);
        }
        if row.error_count + row.cancelled_count > 0 {
            update_latest_ms(&mut entry.last_error_at, row.bucket_start_ms);
        }
    }

    by_scope.into_values().collect()
}

fn update_latest_ms(target: &mut Option<i64>, candidate: i64) {
    *target = Some(target.map_or(candidate, |current| current.max(candidate)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::TestDatabase;
    use crate::usage::{
        UsageEvidenceSource, UsageFinality, UsageObservation, UsageProducerProfile,
    };

    #[test]
    fn partial_usage_aggregate_preserves_known_zero_and_gap_evidence() {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        observation
            .observe_meter(
                UsageMeter::TokenUncachedInput,
                7,
                UsageEvidenceSource::ProviderReported,
            )
            .expect("known input should be valid");
        observation
            .observe_meter(
                UsageMeter::TokenOutput,
                0,
                UsageEvidenceSource::ProviderReported,
            )
            .expect("known zero output should be valid");
        let fact = UsageFact::freeze(observation, UsageFinality::NonFinal)
            .expect("partial usage should freeze")
            .fact;

        let aggregate = MetricUsageAggregate::from_usage_fact(Some(&fact))
            .expect("partial usage should aggregate");
        assert_eq!(aggregate.token_uncached_input.known_sum, 7);
        assert_eq!(aggregate.token_uncached_input.known_count, 1);
        assert_eq!(aggregate.token_output.known_sum, 0);
        assert_eq!(aggregate.token_output.known_count, 1);
        assert_eq!(aggregate.token_cache_read.known_count, 0);
        assert_eq!(aggregate.usage_fact_count, 1);
        assert_eq!(aggregate.usage_partial_count, 1);
        assert_eq!(aggregate.usage_non_final_count, 1);
        assert_eq!(aggregate.token_usage_gap_count, 1);
        assert_eq!(aggregate.known_input_token_lower_bound, 7);
        assert_eq!(aggregate.known_token_lower_bound, 7);

        assert_eq!(
            MetricUsageAggregate::from_usage_fact(None).expect("missing usage should aggregate"),
            MetricUsageAggregate::default(),
        );
    }

    async fn insert_marker_parents(database: &TestDatabase, ids: &[i64]) {
        for id in ids {
            let request_id = format!("00000000-0000-4000-8000-{id:012x}");
            database
                .execute_sqlite_batch(format!(
                    "INSERT INTO request_record (
                        record_id, request_id,
                        api_key_id, api_key_name, api_key_prefix, api_key_last4,
                        operation, downstream_protocol, stream_mode, downstream_method,
                        upstream_outcome, actual_response_mode, downstream_http_status,
                        status, terminal_stage, visibility,
                        received_at, completed_at, total_duration_ms
                     ) VALUES (
                        {id}, '{request_id}',
                        1, 'metrics key', 'cyde', 'last',
                        'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                        'NOT_DISPATCHED', 'NON_STREAMING', 200,
                        'SUCCESS', 'downstream_send', 'headers_committed',
                        1000, 1001, 1
                     );"
                ))
                .await
                .expect("metric marker parent RequestRecord should insert");
        }
    }

    fn request_delta(
        bucket_start_ms: i64,
        scope_type: &str,
        scope_id: &str,
    ) -> MetricRequestRollupMinute {
        MetricRequestRollupMinute {
            bucket_start_ms,
            scope_type: scope_type.to_string(),
            scope_id: scope_id.to_string(),
            scope_label: (scope_type != "global").then(|| format!("{scope_type}:{scope_id}")),
            request_count: 1,
            success_count: 1,
            error_count: 0,
            cancelled_count: 0,
            time_to_first_response_body_sum_ms: 100,
            time_to_first_response_body_count: 1,
            ttft_sum_ms: 80,
            ttft_count: 1,
            total_latency_sum_ms: 250,
            total_latency_count: 1,
            token_uncached_input_sum: 10,
            token_uncached_input_known_count: 1,
            token_cache_write_sum: 0,
            token_cache_write_known_count: 1,
            token_cache_read_sum: 0,
            token_cache_read_known_count: 1,
            token_output_sum: 20,
            token_output_known_count: 1,
            request_meter_sum: 1,
            request_meter_known_count: 1,
            image_input_count_sum: 0,
            image_input_count_known_count: 1,
            image_output_count_sum: 0,
            image_output_count_known_count: 0,
            reasoning_output_tokens_sum: 3,
            reasoning_output_tokens_known_count: 1,
            image_input_tokens_sum: 0,
            image_input_tokens_known_count: 0,
            image_output_tokens_sum: 0,
            image_output_tokens_known_count: 0,
            usage_fact_count: 1,
            usage_complete_count: 1,
            usage_partial_count: 0,
            usage_non_final_count: 0,
            token_usage_gap_count: 0,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[tokio::test]
    async fn ingest_marker_is_idempotent() {
        let context = TestDatabase::new_sqlite_default("metrics-marker.sqlite").await;
        let database = context.runtime();
        insert_marker_parents(&context, &[42]).await;
        let marker = MetricIngestedRequestRecord {
            request_record_id: 42,
            received_at: 1_000,
            completed_at: 1_500,
            ingested_at: 2_000,
        };

        assert!(
            ingest_metric_rollups(&database, &marker, &[], &[])
                .await
                .unwrap()
        );
        assert!(
            !ingest_metric_rollups(&database, &marker, &[], &[])
                .await
                .unwrap()
        );
        assert_eq!(
            count_ingested_request_record_markers(&database)
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn request_rollup_deltas_accumulate_by_scope() {
        let context = TestDatabase::new_sqlite_default("metrics-rollup.sqlite").await;
        let database = context.runtime();
        insert_marker_parents(&context, &[1, 2]).await;
        let mut second = request_delta(60_000, "provider", "7");
        second.success_count = 0;
        second.error_count = 0;
        second.cancelled_count = 1;
        second.updated_at = 2;

        let first = request_delta(60_000, "provider", "7");
        for (request_record_id, delta) in [(1, first), (2, second)] {
            assert!(
                ingest_metric_rollups(
                    &database,
                    &MetricIngestedRequestRecord {
                        request_record_id,
                        received_at: 60_000,
                        completed_at: 60_250,
                        ingested_at: 120_000,
                    },
                    &[delta],
                    &[],
                )
                .await
                .unwrap()
            );
        }

        let aggregates =
            query_request_window_aggregates(&database, 0, 120_000, Some("provider"), Some("7"))
                .await
                .unwrap();
        assert_eq!(aggregates.len(), 1);
        assert_eq!(aggregates[0].request_count, 2);
        assert_eq!(aggregates[0].success_count, 1);
        assert_eq!(aggregates[0].error_count, 0);
        assert_eq!(aggregates[0].cancelled_count, 1);
        assert_eq!(aggregates[0].time_to_first_response_body_sum_ms, 200);
        assert_eq!(aggregates[0].ttft_sum_ms, 160);
        assert_eq!(aggregates[0].ttft_count, 2);
        assert_eq!(aggregates[0].total_latency_count, 2);
        assert_eq!(aggregates[0].token_uncached_input_sum, 20);
        assert_eq!(aggregates[0].token_output_sum, 40);
        assert_eq!(aggregates[0].usage_fact_count, 2);
    }

    #[tokio::test]
    async fn request_rollup_window_preserves_independent_latency_sample_counts() {
        let context = TestDatabase::new_sqlite_default("metrics-weighted-window.sqlite").await;
        let database = context.runtime();
        insert_marker_parents(&context, &[1, 2]).await;
        let first = request_delta(60_000, "global", "global");
        let mut second = request_delta(120_000, "global", "global");
        second.time_to_first_response_body_sum_ms = 300;
        second.time_to_first_response_body_count = 3;
        second.ttft_sum_ms = 600;
        second.ttft_count = 3;
        second.total_latency_sum_ms = 900;
        second.total_latency_count = 3;

        for (request_record_id, delta) in [(1, first), (2, second)] {
            ingest_metric_rollups(
                &database,
                &MetricIngestedRequestRecord {
                    request_record_id,
                    received_at: delta.bucket_start_ms,
                    completed_at: delta.bucket_start_ms + 1,
                    ingested_at: 180_000,
                },
                &[delta],
                &[],
            )
            .await
            .unwrap();
        }

        let aggregate =
            query_request_window_aggregates(&database, 0, 180_000, Some("global"), None)
                .await
                .unwrap()
                .into_iter()
                .next()
                .expect("global aggregate");
        assert_eq!(aggregate.time_to_first_response_body_sum_ms, 400);
        assert_eq!(aggregate.time_to_first_response_body_count, 4);
        assert_eq!(aggregate.ttft_sum_ms, 680);
        assert_eq!(aggregate.ttft_count, 4);
        assert_eq!(aggregate.total_latency_sum_ms, 1_150);
        assert_eq!(aggregate.total_latency_count, 4);
        assert_eq!(
            aggregate.time_to_first_response_body_sum_ms as f64
                / aggregate.time_to_first_response_body_count as f64,
            100.0
        );
        assert_eq!(
            aggregate.ttft_sum_ms as f64 / aggregate.ttft_count as f64,
            170.0
        );
        assert_eq!(
            aggregate.total_latency_sum_ms as f64 / aggregate.total_latency_count as f64,
            287.5
        );
    }

    #[tokio::test]
    async fn http_status_queries_aggregate_and_sort() {
        let context = TestDatabase::new_sqlite_default("metrics-http-status.sqlite").await;
        let database = context.runtime();
        insert_marker_parents(&context, &[1]).await;
        let http_status_rollups = [
            MetricHttpStatusRollupMinute {
                bucket_start_ms: 60_000,
                scope_type: "provider".to_string(),
                scope_id: "7".to_string(),
                http_status: 500,
                count: 1,
                created_at: 1,
                updated_at: 1,
            },
            MetricHttpStatusRollupMinute {
                bucket_start_ms: 120_000,
                scope_type: "provider".to_string(),
                scope_id: "7".to_string(),
                http_status: 429,
                count: 3,
                created_at: 1,
                updated_at: 1,
            },
            MetricHttpStatusRollupMinute {
                bucket_start_ms: 120_000,
                scope_type: "provider".to_string(),
                scope_id: "7".to_string(),
                http_status: 500,
                count: 2,
                created_at: 1,
                updated_at: 1,
            },
        ];
        ingest_metric_rollups(
            &database,
            &MetricIngestedRequestRecord {
                request_record_id: 1,
                received_at: 60_000,
                completed_at: 60_250,
                ingested_at: 180_000,
            },
            &[],
            &http_status_rollups,
        )
        .await
        .unwrap();

        let statuses = query_http_status_breakdown(&database, 0, 180_000, "provider", "7")
            .await
            .unwrap();
        assert_eq!(
            statuses,
            vec![
                MetricHttpStatusCount {
                    status_code: 429,
                    count: 3,
                },
                MetricHttpStatusCount {
                    status_code: 500,
                    count: 3,
                },
            ]
        );
    }
}
