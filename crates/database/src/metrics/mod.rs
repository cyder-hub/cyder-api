use std::collections::BTreeMap;

use diesel::QueryableByName;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    DbResult,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};
use crate::{db_object_no_default, error::PersistenceError};
use cyder_domain::usage::{
    UsageCompleteness, UsageDetail, UsageFact, UsageFinality, UsageMeter, UsageValue,
};

pub const METRIC_BUCKET_MS: i64 = 60_000;
pub const METRIC_RECONCILIATION_BATCH_MAX: usize = 5_000;

db_object_no_default! {
    #[derive(Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = metric_ingested_request_record)]
    #[diesel(primary_key(request_record_id))]
    pub struct MetricIngestedRequestRecord {
        pub request_record_id: i64,
        pub ingested_at: i64,
    }

    #[derive(Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = metric_request_rollup_minute)]
    #[diesel(primary_key(bucket_start_ms, scope_type, scope_id))]
    pub struct MetricRequestRollupMinute {
        pub bucket_start_ms: i64,
        pub scope_type: String,
        pub scope_id: String,
        pub scope_label: Option<String>,
        pub label_received_at: Option<i64>,
        pub label_request_record_id: Option<i64>,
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
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = metric_usage_rollup_minute)]
    #[diesel(primary_key(bucket_start_ms, scope_type, scope_id))]
    pub struct MetricUsageRollupMinute {
        pub bucket_start_ms: i64,
        pub scope_type: String,
        pub scope_id: String,
        pub token_uncached_input_sum: i64,
        pub token_uncached_input_known_count: i64,
        pub token_cache_write_sum: i64,
        pub token_cache_write_known_count: i64,
        pub token_cache_read_sum: i64,
        pub token_cache_read_known_count: i64,
        pub token_output_sum: i64,
        pub token_output_known_count: i64,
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
        pub usage_partial_count: i64,
        pub usage_non_final_count: i64,
        pub token_usage_gap_count: i64,
    }

    #[derive(Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = metric_http_status_rollup_minute)]
    #[diesel(primary_key(bucket_start_ms, scope_type, scope_id, http_status))]
    pub struct MetricHttpStatusRollupMinute {
        pub bucket_start_ms: i64,
        pub scope_type: String,
        pub scope_id: String,
        pub http_status: i32,
        pub count: i64,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricRequestWindowAggregate {
    pub scope_type: String,
    pub scope_id: String,
    pub scope_label: Option<String>,
    pub label_received_at: Option<i64>,
    pub label_request_record_id: Option<i64>,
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
    pub usage: MetricUsageAggregate,
    pub last_request_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct MetricRequestMinuteAggregate {
    pub request: MetricRequestRollupMinute,
    pub usage: MetricUsageAggregate,
}

impl std::ops::Deref for MetricRequestMinuteAggregate {
    type Target = MetricRequestRollupMinute;

    fn deref(&self) -> &Self::Target {
        &self.request
    }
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

impl MetricKnownUsageAggregate {
    pub(crate) fn checked_add_assign(&mut self, other: &Self, field: &'static str) -> DbResult<()> {
        self.known_sum = checked_metric_add(self.known_sum, other.known_sum, field)?;
        self.known_count = checked_metric_add(self.known_count, other.known_count, field)?;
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
        let meter = |kind| known(usage_fact.map(|fact| fact.meters().get(kind)));
        let detail = |kind| known(usage_fact.map(|fact| fact.details().get(kind)));
        let derived = usage_fact
            .map(UsageFact::derived_totals)
            .transpose()
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "failed to derive UsageFact aggregate: {error}"
                )))
            })?;
        let token_uncached_input = meter(UsageMeter::TokenUncachedInput);
        let token_cache_write = meter(UsageMeter::TokenCacheWrite);
        let token_cache_read = meter(UsageMeter::TokenCacheRead);
        let known_input_token_lower_bound = checked_metric_add(
            checked_metric_add(
                token_uncached_input.known_sum,
                token_cache_write.known_sum,
                "known_input_token_lower_bound",
            )?,
            token_cache_read.known_sum,
            "known_input_token_lower_bound",
        )?;
        Ok(Self {
            token_uncached_input,
            token_cache_write,
            token_cache_read,
            token_output: meter(UsageMeter::TokenOutput),
            request_count: meter(UsageMeter::RequestCount),
            image_input_count: meter(UsageMeter::ImageInputCount),
            image_output_count: meter(UsageMeter::ImageOutputCount),
            reasoning_output_tokens: detail(UsageDetail::ReasoningOutputTokens),
            image_input_tokens: detail(UsageDetail::ImageInputTokens),
            image_output_tokens: detail(UsageDetail::ImageOutputTokens),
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
            known_input_token_lower_bound,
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
            .checked_add_assign(&other.reasoning_output_tokens, "reasoning.output_tokens")?;
        self.image_input_tokens
            .checked_add_assign(&other.image_input_tokens, "image.input_tokens")?;
        self.image_output_tokens
            .checked_add_assign(&other.image_output_tokens, "image.output_tokens")?;
        self.usage_fact_count = checked_metric_add(
            self.usage_fact_count,
            other.usage_fact_count,
            "usage_fact_count",
        )?;
        self.usage_complete_count = checked_metric_add(
            self.usage_complete_count,
            other.usage_complete_count,
            "usage_complete_count",
        )?;
        self.usage_partial_count = checked_metric_add(
            self.usage_partial_count,
            other.usage_partial_count,
            "usage_partial_count",
        )?;
        self.usage_non_final_count = checked_metric_add(
            self.usage_non_final_count,
            other.usage_non_final_count,
            "usage_non_final_count",
        )?;
        self.token_usage_gap_count = checked_metric_add(
            self.token_usage_gap_count,
            other.token_usage_gap_count,
            "token_usage_gap_count",
        )?;
        self.known_input_token_lower_bound = checked_metric_add(
            self.known_input_token_lower_bound,
            other.known_input_token_lower_bound,
            "known_input_token_lower_bound",
        )?;
        self.known_token_lower_bound = checked_metric_add(
            self.known_token_lower_bound,
            other.known_token_lower_bound,
            "known_token_lower_bound",
        )?;
        Ok(())
    }
}

impl MetricUsageRollupMinute {
    pub fn to_aggregate(&self) -> DbResult<MetricUsageAggregate> {
        let known_input_token_lower_bound = checked_metric_add(
            checked_metric_add(
                self.token_uncached_input_sum,
                self.token_cache_write_sum,
                "known_input_token_lower_bound",
            )?,
            self.token_cache_read_sum,
            "known_input_token_lower_bound",
        )?;
        let known_token_lower_bound = checked_metric_add(
            known_input_token_lower_bound,
            self.token_output_sum,
            "known_token_lower_bound",
        )?;
        let usage_complete_count = self
            .usage_fact_count
            .checked_sub(self.usage_partial_count)
            .filter(|value| *value >= 0)
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "metrics usage_partial_count exceeds usage_fact_count".to_string(),
                ))
            })?;
        let known = |sum, count| MetricKnownUsageAggregate {
            known_sum: sum,
            known_count: count,
        };
        Ok(MetricUsageAggregate {
            token_uncached_input: known(
                self.token_uncached_input_sum,
                self.token_uncached_input_known_count,
            ),
            token_cache_write: known(
                self.token_cache_write_sum,
                self.token_cache_write_known_count,
            ),
            token_cache_read: known(self.token_cache_read_sum, self.token_cache_read_known_count),
            token_output: known(self.token_output_sum, self.token_output_known_count),
            request_count: known(self.usage_fact_count, self.usage_fact_count),
            image_input_count: known(
                self.image_input_count_sum,
                self.image_input_count_known_count,
            ),
            image_output_count: known(
                self.image_output_count_sum,
                self.image_output_count_known_count,
            ),
            reasoning_output_tokens: known(
                self.reasoning_output_tokens_sum,
                self.reasoning_output_tokens_known_count,
            ),
            image_input_tokens: known(
                self.image_input_tokens_sum,
                self.image_input_tokens_known_count,
            ),
            image_output_tokens: known(
                self.image_output_tokens_sum,
                self.image_output_tokens_known_count,
            ),
            usage_fact_count: self.usage_fact_count,
            usage_complete_count,
            usage_partial_count: self.usage_partial_count,
            usage_non_final_count: self.usage_non_final_count,
            token_usage_gap_count: self.token_usage_gap_count,
            known_input_token_lower_bound,
            known_token_lower_bound,
        })
    }
}

pub(crate) fn checked_metric_add(left: i64, right: i64, field: &'static str) -> DbResult<i64> {
    if left < 0 || right < 0 {
        return Err(PersistenceError::DatabaseFatal(Some(format!(
            "metrics {field} contains a negative value"
        ))));
    }
    left.checked_add(right)
        .ok_or_else(|| PersistenceError::DatabaseFatal(Some(format!("metrics {field} overflow"))))
}

mod ingestion;
mod query;

pub use ingestion::{
    MetricsRepairDeleteSummary, ReconciliationRequestRecordRef,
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
