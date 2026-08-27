use crate::database::DbResult;
use crate::database::error::PersistenceError;
use crate::database::metrics::{MetricKnownUsageAggregate, MetricUsageAggregate};
use crate::database::runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection};
use crate::db_object;
use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Tz;
use diesel::QueryableByName;
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Double, Nullable, Text};
use serde::Serialize;
use std::collections::BTreeMap;

db_object! {
    #[derive(Queryable, Selectable, Identifiable, Debug)]
    #[diesel(table_name = api_key)]
    pub struct StatApiKeyRow {
        pub id: i64,
    }
}

#[derive(Serialize, Debug, Default)]
pub struct SystemOverviewStats {
    pub providers_count: i64,
    pub models_count: i64,
    pub provider_keys_count: i64,
}

#[derive(Serialize, Debug, Default)]
pub struct TodayRequestRecordStats {
    pub requests_count: i64,
    pub usage: MetricUsageAggregate,
}

#[derive(Serialize, Debug, Default)]
pub struct DashboardOverviewStats {
    pub provider_count: i64,
    pub enabled_provider_count: i64,
    pub model_count: i64,
    pub enabled_model_count: i64,
    pub provider_key_count: i64,
    pub enabled_provider_key_count: i64,
    pub api_key_count: i64,
    pub enabled_api_key_count: i64,
}

#[derive(Serialize, Debug, Default)]
pub struct DashboardTodayStats {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub success_rate: Option<f64>,
    pub usage: MetricUsageAggregate,
    pub avg_time_to_first_response_body_ms: Option<f64>,
    pub time_to_first_response_body_sample_count: i64,
    pub avg_ttft_ms: Option<f64>,
    pub ttft_sample_count: i64,
    pub avg_total_latency_ms: Option<f64>,
    pub total_latency_sample_count: i64,
    pub active_provider_count: i64,
    pub active_model_count: i64,
    pub active_api_key_count: i64,
}

#[derive(Serialize, Debug, Default, Clone)]
pub struct DashboardTopModelItem {
    pub provider_id: i64,
    pub provider_key: String,
    pub model_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub request_count: i64,
    pub usage: MetricUsageAggregate,
}

#[derive(QueryableByName, Debug)]
struct TodayRequestSummaryRow {
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(embed)]
    usage: UsageAggregateSqlRow,
}

#[derive(QueryableByName, Debug, Clone)]
struct UsageAggregateSqlRow {
    #[diesel(sql_type = BigInt)]
    token_uncached_input_sum: i64,
    #[diesel(sql_type = BigInt)]
    token_uncached_input_known_count: i64,
    #[diesel(sql_type = BigInt)]
    token_cache_write_sum: i64,
    #[diesel(sql_type = BigInt)]
    token_cache_write_known_count: i64,
    #[diesel(sql_type = BigInt)]
    token_cache_read_sum: i64,
    #[diesel(sql_type = BigInt)]
    token_cache_read_known_count: i64,
    #[diesel(sql_type = BigInt)]
    token_output_sum: i64,
    #[diesel(sql_type = BigInt)]
    token_output_known_count: i64,
    #[diesel(sql_type = BigInt)]
    request_meter_sum: i64,
    #[diesel(sql_type = BigInt)]
    request_meter_known_count: i64,
    #[diesel(sql_type = BigInt)]
    image_input_count_sum: i64,
    #[diesel(sql_type = BigInt)]
    image_input_count_known_count: i64,
    #[diesel(sql_type = BigInt)]
    image_output_count_sum: i64,
    #[diesel(sql_type = BigInt)]
    image_output_count_known_count: i64,
    #[diesel(sql_type = BigInt)]
    reasoning_output_tokens_sum: i64,
    #[diesel(sql_type = BigInt)]
    reasoning_output_tokens_known_count: i64,
    #[diesel(sql_type = BigInt)]
    image_input_tokens_sum: i64,
    #[diesel(sql_type = BigInt)]
    image_input_tokens_known_count: i64,
    #[diesel(sql_type = BigInt)]
    image_output_tokens_sum: i64,
    #[diesel(sql_type = BigInt)]
    image_output_tokens_known_count: i64,
    #[diesel(sql_type = BigInt)]
    usage_fact_count: i64,
    #[diesel(sql_type = BigInt)]
    usage_complete_count: i64,
    #[diesel(sql_type = BigInt)]
    usage_partial_count: i64,
    #[diesel(sql_type = BigInt)]
    usage_non_final_count: i64,
    #[diesel(sql_type = BigInt)]
    token_usage_gap_count: i64,
}

#[derive(QueryableByName, Debug)]
struct DashboardTopModelBaseRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Nullable<Text>)]
    provider_key: Option<String>,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Nullable<Text>)]
    model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    real_model_name: Option<String>,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(embed)]
    usage: UsageAggregateSqlRow,
}

#[derive(QueryableByName, Debug)]
struct DashboardTodayAggregateRow {
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(embed)]
    usage: UsageAggregateSqlRow,
    #[diesel(sql_type = Nullable<Double>)]
    avg_time_to_first_response_body_ms: Option<f64>,
    #[diesel(sql_type = BigInt)]
    time_to_first_response_body_sample_count: i64,
    #[diesel(sql_type = Nullable<Double>)]
    avg_ttft_ms: Option<f64>,
    #[diesel(sql_type = BigInt)]
    ttft_sample_count: i64,
    #[diesel(sql_type = Nullable<Double>)]
    avg_total_latency_ms: Option<f64>,
    #[diesel(sql_type = BigInt)]
    total_latency_sample_count: i64,
    #[diesel(sql_type = BigInt)]
    active_provider_count: i64,
    #[diesel(sql_type = BigInt)]
    active_model_count: i64,
    #[diesel(sql_type = BigInt)]
    active_api_key_count: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageStatsGroupBy {
    Provider,
    Model,
    ApiKey,
}

#[derive(Debug)]
pub struct UsageStatsQueryItem {
    pub time: i64,
    pub group_id: i64,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub provider_key: Option<String>,
    pub model_name: Option<String>,
    pub real_model_name: Option<String>,
    pub api_key_name: Option<String>,
    pub group_label: String,
    pub group_detail: Option<String>,
    pub usage: MetricUsageAggregate,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub success_rate: Option<f64>,
    pub avg_time_to_first_response_body_ms: Option<f64>,
    pub time_to_first_response_body_sample_count: i64,
    pub avg_ttft_ms: Option<f64>,
    pub ttft_sample_count: i64,
    pub avg_total_latency_ms: Option<f64>,
    pub total_latency_sample_count: i64,
}

#[derive(QueryableByName, Debug)]
struct UsageStatsBaseRow {
    #[diesel(sql_type = BigInt)]
    time_bucket: i64,
    #[diesel(sql_type = BigInt)]
    group_id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    provider_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    model_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    api_key_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    provider_key: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    real_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    api_key_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    group_label: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    group_detail: Option<String>,
    #[diesel(embed)]
    usage: UsageAggregateSqlRow,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = Nullable<Double>)]
    time_to_first_response_body_sum_ms: Option<f64>,
    #[diesel(sql_type = BigInt)]
    time_to_first_response_body_sample_count: i64,
    #[diesel(sql_type = Nullable<Double>)]
    ttft_sum_ms: Option<f64>,
    #[diesel(sql_type = BigInt)]
    ttft_sample_count: i64,
    #[diesel(sql_type = Nullable<Double>)]
    total_latency_sum_ms: Option<f64>,
    #[diesel(sql_type = BigInt)]
    total_latency_sample_count: i64,
}

impl UsageAggregateSqlRow {
    fn try_into_domain(self) -> DbResult<MetricUsageAggregate> {
        let known_input_token_lower_bound = self
            .token_uncached_input_sum
            .checked_add(self.token_cache_write_sum)
            .and_then(|value| value.checked_add(self.token_cache_read_sum))
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "UsageFact aggregate known input token lower bound overflow".to_string(),
                ))
            })?;
        let known_token_lower_bound = known_input_token_lower_bound
            .checked_add(self.token_output_sum)
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "UsageFact aggregate known token lower bound overflow".to_string(),
                ))
            })?;
        Ok(MetricUsageAggregate {
            token_uncached_input: MetricKnownUsageAggregate {
                known_sum: self.token_uncached_input_sum,
                known_count: self.token_uncached_input_known_count,
            },
            token_cache_write: MetricKnownUsageAggregate {
                known_sum: self.token_cache_write_sum,
                known_count: self.token_cache_write_known_count,
            },
            token_cache_read: MetricKnownUsageAggregate {
                known_sum: self.token_cache_read_sum,
                known_count: self.token_cache_read_known_count,
            },
            token_output: MetricKnownUsageAggregate {
                known_sum: self.token_output_sum,
                known_count: self.token_output_known_count,
            },
            request_count: MetricKnownUsageAggregate {
                known_sum: self.request_meter_sum,
                known_count: self.request_meter_known_count,
            },
            image_input_count: MetricKnownUsageAggregate {
                known_sum: self.image_input_count_sum,
                known_count: self.image_input_count_known_count,
            },
            image_output_count: MetricKnownUsageAggregate {
                known_sum: self.image_output_count_sum,
                known_count: self.image_output_count_known_count,
            },
            reasoning_output_tokens: MetricKnownUsageAggregate {
                known_sum: self.reasoning_output_tokens_sum,
                known_count: self.reasoning_output_tokens_known_count,
            },
            image_input_tokens: MetricKnownUsageAggregate {
                known_sum: self.image_input_tokens_sum,
                known_count: self.image_input_tokens_known_count,
            },
            image_output_tokens: MetricKnownUsageAggregate {
                known_sum: self.image_output_tokens_sum,
                known_count: self.image_output_tokens_known_count,
            },
            usage_fact_count: self.usage_fact_count,
            usage_complete_count: self.usage_complete_count,
            usage_partial_count: self.usage_partial_count,
            usage_non_final_count: self.usage_non_final_count,
            token_usage_gap_count: self.token_usage_gap_count,
            known_input_token_lower_bound,
            known_token_lower_bound,
        })
    }

    fn checked_add_assign(&mut self, other: Self) -> DbResult<()> {
        macro_rules! add_field {
            ($field:ident) => {
                self.$field = self.$field.checked_add(other.$field).ok_or_else(|| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "UsageFact aggregate {} overflow",
                        stringify!($field)
                    )))
                })?;
            };
        }
        add_field!(token_uncached_input_sum);
        add_field!(token_uncached_input_known_count);
        add_field!(token_cache_write_sum);
        add_field!(token_cache_write_known_count);
        add_field!(token_cache_read_sum);
        add_field!(token_cache_read_known_count);
        add_field!(token_output_sum);
        add_field!(token_output_known_count);
        add_field!(request_meter_sum);
        add_field!(request_meter_known_count);
        add_field!(image_input_count_sum);
        add_field!(image_input_count_known_count);
        add_field!(image_output_count_sum);
        add_field!(image_output_count_known_count);
        add_field!(reasoning_output_tokens_sum);
        add_field!(reasoning_output_tokens_known_count);
        add_field!(image_input_tokens_sum);
        add_field!(image_input_tokens_known_count);
        add_field!(image_output_tokens_sum);
        add_field!(image_output_tokens_known_count);
        add_field!(usage_fact_count);
        add_field!(usage_complete_count);
        add_field!(usage_partial_count);
        add_field!(usage_non_final_count);
        add_field!(token_usage_gap_count);
        Ok(())
    }
}

fn usage_aggregate_select_sql(alias: &str) -> String {
    format!(
        "CAST(COALESCE(SUM({alias}.token_uncached_input_quantity), 0) AS BIGINT) AS token_uncached_input_sum,
         CAST(COUNT({alias}.token_uncached_input_quantity) AS BIGINT) AS token_uncached_input_known_count,
         CAST(COALESCE(SUM({alias}.token_cache_write_quantity), 0) AS BIGINT) AS token_cache_write_sum,
         CAST(COUNT({alias}.token_cache_write_quantity) AS BIGINT) AS token_cache_write_known_count,
         CAST(COALESCE(SUM({alias}.token_cache_read_quantity), 0) AS BIGINT) AS token_cache_read_sum,
         CAST(COUNT({alias}.token_cache_read_quantity) AS BIGINT) AS token_cache_read_known_count,
         CAST(COALESCE(SUM({alias}.token_output_quantity), 0) AS BIGINT) AS token_output_sum,
         CAST(COUNT({alias}.token_output_quantity) AS BIGINT) AS token_output_known_count,
         CAST(COALESCE(SUM({alias}.request_count_quantity), 0) AS BIGINT) AS request_meter_sum,
         CAST(COUNT({alias}.request_count_quantity) AS BIGINT) AS request_meter_known_count,
         CAST(COALESCE(SUM({alias}.image_input_count_quantity), 0) AS BIGINT) AS image_input_count_sum,
         CAST(COUNT({alias}.image_input_count_quantity) AS BIGINT) AS image_input_count_known_count,
         CAST(COALESCE(SUM({alias}.image_output_count_quantity), 0) AS BIGINT) AS image_output_count_sum,
         CAST(COUNT({alias}.image_output_count_quantity) AS BIGINT) AS image_output_count_known_count,
         CAST(COALESCE(SUM({alias}.reasoning_output_tokens_quantity), 0) AS BIGINT) AS reasoning_output_tokens_sum,
         CAST(COUNT({alias}.reasoning_output_tokens_quantity) AS BIGINT) AS reasoning_output_tokens_known_count,
         CAST(COALESCE(SUM({alias}.image_input_tokens_quantity), 0) AS BIGINT) AS image_input_tokens_sum,
         CAST(COUNT({alias}.image_input_tokens_quantity) AS BIGINT) AS image_input_tokens_known_count,
         CAST(COALESCE(SUM({alias}.image_output_tokens_quantity), 0) AS BIGINT) AS image_output_tokens_sum,
         CAST(COUNT({alias}.image_output_tokens_quantity) AS BIGINT) AS image_output_tokens_known_count,
         CAST(COUNT({alias}.request_record_id) AS BIGINT) AS usage_fact_count,
         CAST(COALESCE(SUM(CASE WHEN {alias}.completeness = 1 THEN 1 ELSE 0 END), 0) AS BIGINT) AS usage_complete_count,
         CAST(COALESCE(SUM(CASE WHEN {alias}.completeness = 0 THEN 1 ELSE 0 END), 0) AS BIGINT) AS usage_partial_count,
         CAST(COALESCE(SUM(CASE WHEN {alias}.finality = 0 THEN 1 ELSE 0 END), 0) AS BIGINT) AS usage_non_final_count,
         CAST(COALESCE(SUM(CASE WHEN {alias}.request_record_id IS NOT NULL AND (
             {alias}.finality = 0
             OR {alias}.token_uncached_input_source = 0
             OR {alias}.token_cache_write_source = 0
             OR {alias}.token_cache_read_source = 0
             OR {alias}.token_output_source = 0
         ) THEN 1 ELSE 0 END), 0) AS BIGINT) AS token_usage_gap_count"
    )
}

mod overview;
mod top_models;
mod usage;

pub use overview::{
    get_dashboard_overview_stats, get_dashboard_today_stats, get_system_overview_stats,
    get_today_request_record_stats,
};
pub use top_models::get_dashboard_top_models;
pub use usage::get_usage_stats_aggregates;
pub(crate) use usage::start_of_today_timestamp_ms;
#[cfg(test)]
mod tests;
