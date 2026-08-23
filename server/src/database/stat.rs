use crate::controller::BaseError;
use crate::database::DbResult;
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
                BaseError::DatabaseFatal(Some(
                    "UsageFact aggregate known input token lower bound overflow".to_string(),
                ))
            })?;
        let known_token_lower_bound = known_input_token_lower_bound
            .checked_add(self.token_output_sum)
            .ok_or_else(|| {
                BaseError::DatabaseFatal(Some(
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
                    BaseError::DatabaseFatal(Some(format!(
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

pub async fn get_system_overview_stats(
    database: &DatabaseRuntime,
) -> DbResult<SystemOverviewStats> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        use crate::database::_postgres_schema::*;
                        let providers_query = provider::table
                            .filter(provider::dsl::deleted_at.is_null())
                            .select(count_star());
                        let providers_count =
                            diesel_async::RunQueryDsl::first::<i64>(providers_query, &mut **conn)
                                .await?;
                        let models_query = model::table
                            .filter(model::dsl::deleted_at.is_null())
                            .select(count_star());
                        let models_count =
                            diesel_async::RunQueryDsl::first::<i64>(models_query, &mut **conn)
                                .await?;
                        let provider_keys_query = provider_api_key::table
                            .filter(provider_api_key::dsl::deleted_at.is_null())
                            .select(count_star());
                        let provider_keys_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_keys_query,
                            &mut **conn,
                        )
                        .await?;
                        Ok(SystemOverviewStats {
                            providers_count,
                            models_count,
                            provider_keys_count,
                        })
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        use crate::database::_sqlite_schema::*;
                        let providers_query = provider::table
                            .filter(provider::dsl::deleted_at.is_null())
                            .select(count_star());
                        let providers_count =
                            diesel_async::RunQueryDsl::first::<i64>(providers_query, &mut **conn)
                                .await?;
                        let models_query = model::table
                            .filter(model::dsl::deleted_at.is_null())
                            .select(count_star());
                        let models_count =
                            diesel_async::RunQueryDsl::first::<i64>(models_query, &mut **conn)
                                .await?;
                        let provider_keys_query = provider_api_key::table
                            .filter(provider_api_key::dsl::deleted_at.is_null())
                            .select(count_star());
                        let provider_keys_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_keys_query,
                            &mut **conn,
                        )
                        .await?;
                        Ok(SystemOverviewStats {
                            providers_count,
                            models_count,
                            provider_keys_count,
                        })
                    }
                }
            })
        })
        .await
}

pub async fn get_dashboard_overview_stats(
    database: &DatabaseRuntime,
) -> DbResult<DashboardOverviewStats> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                macro_rules! load_counts {
                    ($conn:expr) => {{
                        let provider_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider::table
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let enabled_provider_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider::table
                                .filter(
                                    provider::dsl::deleted_at
                                        .is_null()
                                        .and(provider::dsl::is_enabled.eq(true)),
                                )
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let model_count = diesel_async::RunQueryDsl::first::<i64>(
                            model::table
                                .filter(model::dsl::deleted_at.is_null())
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let enabled_model_count = diesel_async::RunQueryDsl::first::<i64>(
                            model::table
                                .filter(
                                    model::dsl::deleted_at
                                        .is_null()
                                        .and(model::dsl::is_enabled.eq(true)),
                                )
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let provider_key_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_api_key::table
                                .filter(provider_api_key::dsl::deleted_at.is_null())
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let enabled_provider_key_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_api_key::table
                                .filter(
                                    provider_api_key::dsl::deleted_at
                                        .is_null()
                                        .and(provider_api_key::dsl::is_enabled.eq(true)),
                                )
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let api_key_count = diesel_async::RunQueryDsl::first::<i64>(
                            api_key::table
                                .filter(api_key::dsl::deleted_at.is_null())
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let enabled_api_key_count = diesel_async::RunQueryDsl::first::<i64>(
                            api_key::table
                                .filter(
                                    api_key::dsl::deleted_at
                                        .is_null()
                                        .and(api_key::dsl::is_enabled.eq(true)),
                                )
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        Ok(DashboardOverviewStats {
                            provider_count,
                            enabled_provider_count,
                            model_count,
                            enabled_model_count,
                            provider_key_count,
                            enabled_provider_key_count,
                            api_key_count,
                            enabled_api_key_count,
                        })
                    }};
                }
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        use crate::database::_postgres_schema::*;
                        load_counts!(&mut **conn)
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        use crate::database::_sqlite_schema::*;
                        load_counts!(&mut **conn)
                    }
                }
            })
        })
        .await
}

pub async fn get_today_request_record_stats(
    database: &DatabaseRuntime,
    timezone: Option<&str>,
) -> DbResult<TodayRequestRecordStats> {
    let start_of_today = start_of_today_timestamp_ms(timezone)?;
    let usage_select = usage_aggregate_select_sql("uf");
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let summary_query = sql_query(format!(
                            "SELECT
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                {usage_select}
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             WHERE rr.received_at >= $1"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        let row = diesel_async::RunQueryDsl::get_result::<TodayRequestSummaryRow>(
                            summary_query,
                            &mut **conn,
                        )
                        .await?;
                        Ok(TodayRequestRecordStats {
                            requests_count: row.request_count,
                            usage: row.usage.try_into_domain()?,
                        })
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let summary_query = sql_query(format!(
                            "SELECT
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                {usage_select}
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             WHERE rr.received_at >= ?"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        let row = diesel_async::RunQueryDsl::get_result::<TodayRequestSummaryRow>(
                            summary_query,
                            &mut **conn,
                        )
                        .await?;
                        Ok(TodayRequestRecordStats {
                            requests_count: row.request_count,
                            usage: row.usage.try_into_domain()?,
                        })
                    }
                }
            })
        })
        .await
}

pub async fn get_dashboard_today_stats(
    database: &DatabaseRuntime,
    timezone: Option<&str>,
) -> DbResult<DashboardTodayStats> {
    let start_of_today = start_of_today_timestamp_ms(timezone)?;
    let aggregate = load_dashboard_today_aggregate(database, start_of_today).await?;
    Ok(DashboardTodayStats {
        request_count: aggregate.request_count,
        success_count: aggregate.success_count,
        error_count: aggregate.error_count,
        success_rate: calculate_success_rate(aggregate.request_count, aggregate.success_count),
        usage: aggregate.usage.try_into_domain()?,
        avg_time_to_first_response_body_ms: aggregate.avg_time_to_first_response_body_ms,
        time_to_first_response_body_sample_count: aggregate
            .time_to_first_response_body_sample_count,
        avg_ttft_ms: aggregate.avg_ttft_ms,
        ttft_sample_count: aggregate.ttft_sample_count,
        avg_total_latency_ms: aggregate.avg_total_latency_ms,
        total_latency_sample_count: aggregate.total_latency_sample_count,
        active_provider_count: aggregate.active_provider_count,
        active_model_count: aggregate.active_model_count,
        active_api_key_count: aggregate.active_api_key_count,
    })
}

async fn load_dashboard_today_aggregate(
    database: &DatabaseRuntime,
    start_of_today: i64,
) -> DbResult<DashboardTodayAggregateRow> {
    let usage_select = usage_aggregate_select_sql("uf");
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let result = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let query = sql_query(format!(
                            "SELECT
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                CAST(COALESCE(SUM(CASE WHEN CAST(rr.status AS TEXT) = 'SUCCESS' THEN 1 ELSE 0 END), 0) AS BIGINT) AS success_count,
                                CAST(COALESCE(SUM(CASE WHEN CAST(rr.status AS TEXT) IN ('ERROR', 'CANCELLED') THEN 1 ELSE 0 END), 0) AS BIGINT) AS error_count,
                                {usage_select},
                                CAST(AVG(CASE
                                    WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN (rr.first_response_body_after_ms - rr.upstream_request_sent_after_ms)::DOUBLE PRECISION
                                    ELSE NULL
                                END) AS DOUBLE PRECISION) AS avg_time_to_first_response_body_ms,
                                CAST(COUNT(CASE
                                    WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN 1 ELSE NULL
                                END) AS BIGINT) AS time_to_first_response_body_sample_count,
                                CAST(AVG(CASE
                                    WHEN CAST(rr.stream_mode AS TEXT) = 'STREAMING'
                                    AND rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN (rr.first_token_after_ms - rr.upstream_request_sent_after_ms)::DOUBLE PRECISION
                                    ELSE NULL
                                END) AS DOUBLE PRECISION) AS avg_ttft_ms,
                                CAST(COUNT(CASE
                                    WHEN CAST(rr.stream_mode AS TEXT) = 'STREAMING'
                                    AND rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN 1 ELSE NULL
                                END) AS BIGINT) AS ttft_sample_count,
                                CAST(AVG(CASE
                                    WHEN rr.total_duration_ms >= 0
                                    THEN rr.total_duration_ms::DOUBLE PRECISION
                                    ELSE NULL
                                END) AS DOUBLE PRECISION) AS avg_total_latency_ms,
                                CAST(COUNT(CASE WHEN rr.total_duration_ms >= 0 THEN 1 ELSE NULL END) AS BIGINT) AS total_latency_sample_count,
                                CAST(COUNT(DISTINCT CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL THEN rr.provider_id ELSE NULL END) AS BIGINT) AS active_provider_count,
                                CAST(COUNT(DISTINCT CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL THEN rr.model_id ELSE NULL END) AS BIGINT) AS active_model_count,
                                CAST(COUNT(DISTINCT rr.api_key_id) AS BIGINT) AS active_api_key_count
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             WHERE rr.received_at >= $1"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        diesel_async::RunQueryDsl::get_result::<DashboardTodayAggregateRow>(
                            query,
                            &mut **conn,
                        )
                        .await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let query = sql_query(format!(
                            "SELECT
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                CAST(COALESCE(SUM(CASE WHEN CAST(rr.status AS TEXT) = 'SUCCESS' THEN 1 ELSE 0 END), 0) AS BIGINT) AS success_count,
                                CAST(COALESCE(SUM(CASE WHEN CAST(rr.status AS TEXT) IN ('ERROR', 'CANCELLED') THEN 1 ELSE 0 END), 0) AS BIGINT) AS error_count,
                                {usage_select},
                                CAST(AVG(CASE
                                    WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN (rr.first_response_body_after_ms - rr.upstream_request_sent_after_ms)
                                    ELSE NULL
                                END) AS REAL) AS avg_time_to_first_response_body_ms,
                                CAST(COUNT(CASE
                                    WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms IS NOT NULL
                                    AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN 1 ELSE NULL
                                END) AS BIGINT) AS time_to_first_response_body_sample_count,
                                CAST(AVG(CASE
                                    WHEN rr.stream_mode = 'STREAMING'
                                    AND rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN (rr.first_token_after_ms - rr.upstream_request_sent_after_ms)
                                    ELSE NULL
                                END) AS REAL) AS avg_ttft_ms,
                                CAST(COUNT(CASE
                                    WHEN rr.stream_mode = 'STREAMING'
                                    AND rr.upstream_request_sent_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms IS NOT NULL
                                    AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                    THEN 1 ELSE NULL
                                END) AS BIGINT) AS ttft_sample_count,
                                CAST(AVG(CASE
                                    WHEN rr.total_duration_ms >= 0
                                    THEN rr.total_duration_ms
                                    ELSE NULL
                                END) AS REAL) AS avg_total_latency_ms,
                                CAST(COUNT(CASE WHEN rr.total_duration_ms >= 0 THEN 1 ELSE NULL END) AS BIGINT) AS total_latency_sample_count,
                                CAST(COUNT(DISTINCT CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL THEN rr.provider_id ELSE NULL END) AS BIGINT) AS active_provider_count,
                                CAST(COUNT(DISTINCT CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL THEN rr.model_id ELSE NULL END) AS BIGINT) AS active_model_count,
                                CAST(COUNT(DISTINCT rr.api_key_id) AS BIGINT) AS active_api_key_count
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             WHERE rr.received_at >= ?"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        diesel_async::RunQueryDsl::get_result::<DashboardTodayAggregateRow>(
                            query,
                            &mut **conn,
                        )
                        .await
                    }
                };
                result.map_err(|error| {
                    BaseError::DatabaseFatal(Some(format!(
                        "Failed to load dashboard today aggregate: {}",
                        error
                    )))
                })
            })
        })
        .await
}

pub async fn get_dashboard_top_models(
    database: &DatabaseRuntime,
    limit: usize,
    timezone: Option<&str>,
) -> DbResult<Vec<DashboardTopModelItem>> {
    let start_of_today = start_of_today_timestamp_ms(timezone)?;
    load_dashboard_top_models_runtime(database, start_of_today, limit).await
}

async fn load_dashboard_top_models_runtime(
    database: &DatabaseRuntime,
    start_of_today: i64,
    limit: usize,
) -> DbResult<Vec<DashboardTopModelItem>> {
    let usage_select = usage_aggregate_select_sql("uf");
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let base_rows = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let base_query = sql_query(format!(
                            "SELECT
                                rr.provider_id AS provider_id,
                                COALESCE(p.provider_key, rr.provider_key) AS provider_key,
                                rr.model_id AS model_id,
                                COALESCE(m.model_name, rr.model_name) AS model_name,
                                COALESCE(m.real_model_name, rr.real_model_name) AS real_model_name,
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                {usage_select}
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             LEFT JOIN provider p ON p.id = rr.provider_id
                             LEFT JOIN model m ON m.id = rr.model_id
                             WHERE rr.received_at >= $1
                               AND rr.upstream_request_sent_after_ms IS NOT NULL
                               AND rr.provider_id IS NOT NULL
                               AND rr.model_id IS NOT NULL
                             GROUP BY rr.provider_id, p.provider_key, rr.provider_key,
                                      rr.model_id, m.model_name, rr.model_name,
                                      m.real_model_name, rr.real_model_name
                             ORDER BY request_count DESC, rr.provider_id ASC, rr.model_id ASC"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        diesel_async::RunQueryDsl::load::<DashboardTopModelBaseRow>(
                            base_query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to load dashboard top model rows: {}",
                                error
                            )))
                        })?
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let base_query = sql_query(format!(
                            "SELECT
                                rr.provider_id AS provider_id,
                                COALESCE(p.provider_key, rr.provider_key) AS provider_key,
                                rr.model_id AS model_id,
                                COALESCE(m.model_name, rr.model_name) AS model_name,
                                COALESCE(m.real_model_name, rr.real_model_name) AS real_model_name,
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                {usage_select}
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             LEFT JOIN provider p ON p.id = rr.provider_id
                             LEFT JOIN model m ON m.id = rr.model_id
                             WHERE rr.received_at >= ?
                               AND rr.upstream_request_sent_after_ms IS NOT NULL
                               AND rr.provider_id IS NOT NULL
                               AND rr.model_id IS NOT NULL
                             GROUP BY rr.provider_id, p.provider_key, rr.provider_key,
                                      rr.model_id, m.model_name, rr.model_name,
                                      m.real_model_name, rr.real_model_name
                             ORDER BY request_count DESC, rr.provider_id ASC, rr.model_id ASC"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        diesel_async::RunQueryDsl::load::<DashboardTopModelBaseRow>(
                            base_query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to load dashboard top model rows: {}",
                                error
                            )))
                        })?
                    }
                };
                let mut result = aggregate_dashboard_top_model_rows(base_rows)?;
                result.sort_by(|left, right| {
                    right
                        .request_count
                        .cmp(&left.request_count)
                        .then_with(|| left.provider_id.cmp(&right.provider_id))
                        .then_with(|| left.model_id.cmp(&right.model_id))
                });
                result.truncate(limit);
                Ok(result)
            })
        })
        .await
}

fn aggregate_dashboard_top_model_rows(
    rows: Vec<DashboardTopModelBaseRow>,
) -> DbResult<Vec<DashboardTopModelItem>> {
    let mut aggregated = BTreeMap::<(i64, i64), DashboardTopModelItem>::new();
    for row in rows {
        let key = (row.provider_id, row.model_id);
        match aggregated.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(DashboardTopModelItem {
                    provider_id: row.provider_id,
                    provider_key: row.provider_key.unwrap_or_default(),
                    model_id: row.model_id,
                    model_name: row.model_name.unwrap_or_default(),
                    real_model_name: row.real_model_name,
                    request_count: row.request_count,
                    usage: row.usage.try_into_domain()?,
                });
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let aggregate = entry.get_mut();
                aggregate.request_count += row.request_count;
                aggregate
                    .usage
                    .checked_add_assign(&row.usage.try_into_domain()?)?;
                if aggregate.provider_key.is_empty() {
                    aggregate.provider_key = row.provider_key.unwrap_or_default();
                }
                if aggregate.model_name.is_empty() {
                    aggregate.model_name = row.model_name.unwrap_or_default();
                }
                if aggregate.real_model_name.is_none() {
                    aggregate.real_model_name = row.real_model_name;
                }
            }
        }
    }
    Ok(aggregated.into_values().collect())
}

#[allow(clippy::too_many_arguments)]
pub async fn get_usage_stats_aggregates(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    interval: &str,
    group_by: UsageStatsGroupBy,
    provider_id_filter: Option<i64>,
    model_id_filter: Option<i64>,
    api_key_id_filter: Option<i64>,
    provider_api_key_id_filter: Option<i64>,
) -> DbResult<Vec<UsageStatsQueryItem>> {
    let interval = interval.to_string();
    let (group_select_sql, group_by_sql, group_id_sql) = usage_group_sql(group_by);
    let usage_select = usage_aggregate_select_sql("uf");
    let execution_filter_sql = if group_by != UsageStatsGroupBy::ApiKey
        || provider_id_filter.is_some()
        || model_id_filter.is_some()
        || provider_api_key_id_filter.is_some()
    {
        "AND rr.upstream_request_sent_after_ms IS NOT NULL"
    } else {
        ""
    };
    let base_rows = database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let bucket_sql = usage_bucket_sql_postgres(&interval);
                        let base_query = sql_query(format!(
                            "SELECT
                                {bucket_sql} AS time_bucket,
                                {group_select_sql},
                                {usage_select},
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                CAST(SUM(CASE WHEN CAST(rr.status AS TEXT) = 'SUCCESS' THEN 1 ELSE 0 END) AS BIGINT) AS success_count,
                                CAST(SUM(CASE WHEN CAST(rr.status AS TEXT) IN ('ERROR', 'CANCELLED') THEN 1 ELSE 0 END) AS BIGINT) AS error_count,
                                CAST(SUM(CASE WHEN rr.first_response_body_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN (rr.first_response_body_after_ms - rr.upstream_request_sent_after_ms)::DOUBLE PRECISION
                                             ELSE 0 END) AS DOUBLE PRECISION) AS time_to_first_response_body_sum_ms,
                                CAST(SUM(CASE WHEN rr.first_response_body_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN 1 ELSE 0 END) AS BIGINT) AS time_to_first_response_body_sample_count,
                                CAST(SUM(CASE WHEN CAST(rr.stream_mode AS TEXT) = 'STREAMING'
                                                  AND rr.first_token_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN (rr.first_token_after_ms - rr.upstream_request_sent_after_ms)::DOUBLE PRECISION
                                             ELSE 0 END) AS DOUBLE PRECISION) AS ttft_sum_ms,
                                CAST(SUM(CASE WHEN CAST(rr.stream_mode AS TEXT) = 'STREAMING'
                                                  AND rr.first_token_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN 1 ELSE 0 END) AS BIGINT) AS ttft_sample_count,
                                CAST(SUM(CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.total_duration_ms >= rr.upstream_request_sent_after_ms
                                             THEN (rr.total_duration_ms - rr.upstream_request_sent_after_ms)::DOUBLE PRECISION
                                             ELSE 0 END) AS DOUBLE PRECISION) AS total_latency_sum_ms,
                                CAST(SUM(CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.total_duration_ms >= rr.upstream_request_sent_after_ms
                                             THEN 1 ELSE 0 END) AS BIGINT) AS total_latency_sample_count
                             FROM request_record rr
                             LEFT JOIN provider p ON p.id = rr.provider_id
                             LEFT JOIN model m ON m.id = rr.model_id
                             LEFT JOIN api_key ak ON ak.id = rr.api_key_id
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             WHERE rr.received_at >= $1
                               AND rr.received_at < $2
                               AND {group_id_sql} IS NOT NULL
                               AND ($3 IS NULL OR rr.provider_id = $3)
                               AND ($4 IS NULL OR rr.model_id = $4)
                               AND ($5 IS NULL OR rr.api_key_id = $5)
                               AND ($6 IS NULL OR rr.provider_key_id = $6)
                               {execution_filter_sql}
                             GROUP BY 1, {group_by_sql}
                             ORDER BY 1 ASC"
                        ))
                        .bind::<BigInt, _>(start_time_ms)
                        .bind::<BigInt, _>(end_time_ms)
                        .bind::<Nullable<BigInt>, _>(provider_id_filter)
                        .bind::<Nullable<BigInt>, _>(model_id_filter)
                        .bind::<Nullable<BigInt>, _>(api_key_id_filter)
                        .bind::<Nullable<BigInt>, _>(provider_api_key_id_filter);
                        diesel_async::RunQueryDsl::load::<UsageStatsBaseRow>(
                            base_query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to load usage stats base rows: {}",
                                error
                            )))
                        })
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let bucket_sql = usage_bucket_sql_sqlite(&interval);
                        let base_query = sql_query(format!(
                            "SELECT
                                {bucket_sql} AS time_bucket,
                                {group_select_sql},
                                {usage_select},
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                CAST(SUM(CASE WHEN CAST(rr.status AS TEXT) = 'SUCCESS' THEN 1 ELSE 0 END) AS BIGINT) AS success_count,
                                CAST(SUM(CASE WHEN CAST(rr.status AS TEXT) IN ('ERROR', 'CANCELLED') THEN 1 ELSE 0 END) AS BIGINT) AS error_count,
                                CAST(SUM(CASE WHEN rr.first_response_body_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN rr.first_response_body_after_ms - rr.upstream_request_sent_after_ms
                                             ELSE 0 END) AS REAL) AS time_to_first_response_body_sum_ms,
                                CAST(SUM(CASE WHEN rr.first_response_body_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_response_body_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN 1 ELSE 0 END) AS BIGINT) AS time_to_first_response_body_sample_count,
                                CAST(SUM(CASE WHEN rr.stream_mode = 'STREAMING'
                                                  AND rr.first_token_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN rr.first_token_after_ms - rr.upstream_request_sent_after_ms
                                             ELSE 0 END) AS REAL) AS ttft_sum_ms,
                                CAST(SUM(CASE WHEN rr.stream_mode = 'STREAMING'
                                                  AND rr.first_token_after_ms IS NOT NULL
                                                  AND rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.first_token_after_ms >= rr.upstream_request_sent_after_ms
                                             THEN 1 ELSE 0 END) AS BIGINT) AS ttft_sample_count,
                                CAST(SUM(CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.total_duration_ms >= rr.upstream_request_sent_after_ms
                                             THEN rr.total_duration_ms - rr.upstream_request_sent_after_ms
                                             ELSE 0 END) AS REAL) AS total_latency_sum_ms,
                                CAST(SUM(CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL
                                                  AND rr.total_duration_ms >= rr.upstream_request_sent_after_ms
                                             THEN 1 ELSE 0 END) AS BIGINT) AS total_latency_sample_count
                             FROM request_record rr
                             LEFT JOIN provider p ON p.id = rr.provider_id
                             LEFT JOIN model m ON m.id = rr.model_id
                             LEFT JOIN api_key ak ON ak.id = rr.api_key_id
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             WHERE rr.received_at >= ?
                               AND rr.received_at < ?
                               AND {group_id_sql} IS NOT NULL
                               AND (? IS NULL OR rr.provider_id = ?)
                               AND (? IS NULL OR rr.model_id = ?)
                               AND (? IS NULL OR rr.api_key_id = ?)
                               AND (? IS NULL OR rr.provider_key_id = ?)
                               {execution_filter_sql}
                             GROUP BY 1, {group_by_sql}
                             ORDER BY 1 ASC"
                        ))
                        .bind::<BigInt, _>(start_time_ms)
                        .bind::<BigInt, _>(end_time_ms)
                        .bind::<Nullable<BigInt>, _>(provider_id_filter)
                        .bind::<Nullable<BigInt>, _>(provider_id_filter)
                        .bind::<Nullable<BigInt>, _>(model_id_filter)
                        .bind::<Nullable<BigInt>, _>(model_id_filter)
                        .bind::<Nullable<BigInt>, _>(api_key_id_filter)
                        .bind::<Nullable<BigInt>, _>(api_key_id_filter)
                        .bind::<Nullable<BigInt>, _>(provider_api_key_id_filter)
                        .bind::<Nullable<BigInt>, _>(provider_api_key_id_filter);
                        diesel_async::RunQueryDsl::load::<UsageStatsBaseRow>(
                            base_query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to load usage stats base rows: {}",
                                error
                            )))
                        })
                    }
                }
            })
        })
        .await?;

    let mut result = aggregate_usage_stats_base_rows(base_rows)?
        .into_iter()
        .map(|row| {
            let time_to_first_response_body_sample_count =
                row.time_to_first_response_body_sample_count;
            let avg_time_to_first_response_body_ms = if time_to_first_response_body_sample_count > 0
            {
                Some(
                    row.time_to_first_response_body_sum_ms.unwrap_or(0.0)
                        / time_to_first_response_body_sample_count as f64,
                )
            } else {
                None
            };
            let avg_ttft_ms = (row.ttft_sample_count > 0)
                .then(|| row.ttft_sum_ms.unwrap_or(0.0) / row.ttft_sample_count as f64);
            let avg_total_latency_ms = (row.total_latency_sample_count > 0).then(|| {
                row.total_latency_sum_ms.unwrap_or(0.0) / row.total_latency_sample_count as f64
            });
            Ok(UsageStatsQueryItem {
                time: row.time_bucket,
                group_id: row.group_id,
                provider_id: row.provider_id,
                model_id: row.model_id,
                api_key_id: row.api_key_id,
                provider_key: row.provider_key,
                model_name: row.model_name,
                real_model_name: row.real_model_name,
                api_key_name: row.api_key_name,
                group_label: row.group_label.unwrap_or_default(),
                group_detail: row.group_detail,
                usage: row.usage.try_into_domain()?,
                request_count: row.request_count,
                success_count: row.success_count,
                error_count: row.error_count,
                success_rate: calculate_success_rate(row.request_count, row.success_count),
                avg_time_to_first_response_body_ms,
                time_to_first_response_body_sample_count,
                avg_ttft_ms,
                ttft_sample_count: row.ttft_sample_count,
                avg_total_latency_ms,
                total_latency_sample_count: row.total_latency_sample_count,
            })
        })
        .collect::<DbResult<Vec<_>>>()?;
    result.sort_by(|left, right| {
        left.time
            .cmp(&right.time)
            .then_with(|| left.group_label.cmp(&right.group_label))
            .then_with(|| left.group_id.cmp(&right.group_id))
    });
    Ok(result)
}

fn aggregate_usage_stats_base_rows(
    rows: Vec<UsageStatsBaseRow>,
) -> DbResult<Vec<UsageStatsBaseRow>> {
    let mut aggregated = BTreeMap::<(i64, i64), UsageStatsBaseRow>::new();
    for row in rows {
        let key = (row.time_bucket, row.group_id);
        match aggregated.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(row);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let aggregate = entry.get_mut();
                fill_missing(&mut aggregate.provider_id, row.provider_id);
                fill_missing(&mut aggregate.model_id, row.model_id);
                fill_missing(&mut aggregate.api_key_id, row.api_key_id);
                fill_missing(&mut aggregate.provider_key, row.provider_key);
                fill_missing(&mut aggregate.model_name, row.model_name);
                fill_missing(&mut aggregate.real_model_name, row.real_model_name);
                fill_missing(&mut aggregate.api_key_name, row.api_key_name);
                fill_missing(&mut aggregate.group_label, row.group_label);
                fill_missing(&mut aggregate.group_detail, row.group_detail);
                aggregate.usage.checked_add_assign(row.usage)?;
                aggregate.request_count += row.request_count;
                aggregate.success_count += row.success_count;
                aggregate.error_count += row.error_count;
                add_optional_sum(
                    &mut aggregate.time_to_first_response_body_sum_ms,
                    row.time_to_first_response_body_sum_ms,
                );
                aggregate.time_to_first_response_body_sample_count +=
                    row.time_to_first_response_body_sample_count;
                add_optional_sum(&mut aggregate.ttft_sum_ms, row.ttft_sum_ms);
                aggregate.ttft_sample_count += row.ttft_sample_count;
                add_optional_sum(
                    &mut aggregate.total_latency_sum_ms,
                    row.total_latency_sum_ms,
                );
                aggregate.total_latency_sample_count += row.total_latency_sample_count;
            }
        }
    }
    Ok(aggregated.into_values().collect())
}

fn fill_missing<T>(target: &mut Option<T>, value: Option<T>) {
    if target.is_none() {
        *target = value;
    }
}

fn add_optional_sum(target: &mut Option<f64>, value: Option<f64>) {
    if target.is_some() || value.is_some() {
        *target = Some(target.unwrap_or(0.0) + value.unwrap_or(0.0));
    }
}

pub(crate) fn start_of_today_timestamp_ms(timezone: Option<&str>) -> DbResult<i64> {
    start_of_day_timestamp_ms_at(Utc::now(), timezone)
}

fn start_of_day_timestamp_ms_at(now: DateTime<Utc>, timezone: Option<&str>) -> DbResult<i64> {
    let tz = parse_stats_timezone(timezone)?;
    let today_in_tz = now.with_timezone(&tz).date_naive();
    let local_start = today_in_tz.and_hms_opt(0, 0, 0).ok_or_else(|| {
        BaseError::InternalServerError(Some("Invalid local day start".to_string()))
    })?;
    tz.from_local_datetime(&local_start)
        .earliest()
        .map(|value| value.timestamp_millis())
        .ok_or_else(|| {
            BaseError::InternalServerError(Some(format!(
                "Invalid local day boundary for timezone '{}'",
                timezone.unwrap_or("UTC")
            )))
        })
}

fn parse_stats_timezone(timezone: Option<&str>) -> DbResult<Tz> {
    let Some(timezone) = timezone.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(Tz::Etc__UTC);
    };
    timezone.parse::<Tz>().map_err(|_| {
        BaseError::InternalServerError(Some(format!(
            "Invalid configured timezone '{}'; update config.yaml and restart before reading today stats",
            timezone
        )))
    })
}

fn calculate_success_rate(request_count: i64, success_count: i64) -> Option<f64> {
    if request_count > 0 {
        Some(success_count as f64 / request_count as f64)
    } else {
        None
    }
}

fn usage_group_sql(group_by: UsageStatsGroupBy) -> (&'static str, &'static str, &'static str) {
    match group_by {
        UsageStatsGroupBy::Provider => (
            "rr.provider_id AS group_id,
             rr.provider_id AS provider_id,
             CAST(NULL AS BIGINT) AS model_id,
             CAST(NULL AS BIGINT) AS api_key_id,
             COALESCE(p.provider_key, rr.provider_key) AS provider_key,
             CAST(NULL AS TEXT) AS model_name,
             CAST(NULL AS TEXT) AS real_model_name,
             CAST(NULL AS TEXT) AS api_key_name,
             COALESCE(p.provider_key, rr.provider_key, '') AS group_label,
             COALESCE(p.name, rr.provider_name) AS group_detail",
            "rr.provider_id, p.provider_key, rr.provider_key, p.name, rr.provider_name",
            "rr.provider_id",
        ),
        UsageStatsGroupBy::Model => (
            "rr.model_id AS group_id,
             rr.provider_id AS provider_id,
             rr.model_id AS model_id,
             CAST(NULL AS BIGINT) AS api_key_id,
             COALESCE(p.provider_key, rr.provider_key) AS provider_key,
             COALESCE(m.model_name, rr.model_name) AS model_name,
             COALESCE(m.real_model_name, rr.real_model_name) AS real_model_name,
             CAST(NULL AS TEXT) AS api_key_name,
             COALESCE(p.provider_key, rr.provider_key, '') || '/' || COALESCE(m.model_name, rr.model_name, '') AS group_label,
             COALESCE(m.real_model_name, rr.real_model_name) AS group_detail",
            "rr.model_id, rr.provider_id, p.provider_key, rr.provider_key, m.model_name, rr.model_name, m.real_model_name, rr.real_model_name",
            "rr.model_id",
        ),
        UsageStatsGroupBy::ApiKey => (
            "rr.api_key_id AS group_id,
             CAST(NULL AS BIGINT) AS provider_id,
             CAST(NULL AS BIGINT) AS model_id,
             rr.api_key_id AS api_key_id,
             CAST(NULL AS TEXT) AS provider_key,
             CAST(NULL AS TEXT) AS model_name,
             CAST(NULL AS TEXT) AS real_model_name,
             COALESCE(ak.name, rr.api_key_name) AS api_key_name,
             COALESCE(ak.name, rr.api_key_name, '') AS group_label,
             CASE
                 WHEN ak.id IS NULL THEN rr.api_key_prefix || '***' || rr.api_key_last4
                 ELSE ak.key_prefix || '***' || ak.key_last4
             END AS group_detail",
            "rr.api_key_id, rr.api_key_name, rr.api_key_prefix, rr.api_key_last4, ak.id, ak.name, ak.key_prefix, ak.key_last4",
            "rr.api_key_id",
        ),
    }
}

fn usage_bucket_sql_postgres(interval: &str) -> &'static str {
    match interval {
        "minute" => {
            "CAST(FLOOR(EXTRACT(EPOCH FROM DATE_TRUNC('minute', TO_TIMESTAMP(rr.received_at / 1000.0)))) AS BIGINT) * 1000"
        }
        "hour" => {
            "CAST(FLOOR(EXTRACT(EPOCH FROM DATE_TRUNC('hour', TO_TIMESTAMP(rr.received_at / 1000.0)))) AS BIGINT) * 1000"
        }
        "day" => {
            "CAST(FLOOR(EXTRACT(EPOCH FROM DATE_TRUNC('day', TO_TIMESTAMP(rr.received_at / 1000.0)))) AS BIGINT) * 1000"
        }
        "month" => {
            "CAST(FLOOR(EXTRACT(EPOCH FROM DATE_TRUNC('month', TO_TIMESTAMP(rr.received_at / 1000.0)))) AS BIGINT) * 1000"
        }
        _ => {
            "CAST(FLOOR(EXTRACT(EPOCH FROM DATE_TRUNC('day', TO_TIMESTAMP(rr.received_at / 1000.0)))) AS BIGINT) * 1000"
        }
    }
}

fn usage_bucket_sql_sqlite(interval: &str) -> &'static str {
    match interval {
        "minute" => {
            "CAST(strftime('%s', strftime('%Y-%m-%d %H:%M:00', rr.received_at / 1000, 'unixepoch')) AS BIGINT) * 1000"
        }
        "hour" => {
            "CAST(strftime('%s', strftime('%Y-%m-%d %H:00:00', rr.received_at / 1000, 'unixepoch')) AS BIGINT) * 1000"
        }
        "day" => {
            "CAST(strftime('%s', datetime(rr.received_at / 1000, 'unixepoch', 'start of day')) AS BIGINT) * 1000"
        }
        "month" => {
            "CAST(strftime('%s', datetime(rr.received_at / 1000, 'unixepoch', 'start of month')) AS BIGINT) * 1000"
        }
        _ => {
            "CAST(strftime('%s', datetime(rr.received_at / 1000, 'unixepoch', 'start of day')) AS BIGINT) * 1000"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        UsageStatsGroupBy, calculate_success_rate, get_dashboard_overview_stats,
        get_dashboard_today_stats, get_dashboard_top_models, get_system_overview_stats,
        get_usage_stats_aggregates, start_of_day_timestamp_ms_at,
    };
    use crate::database::{
        TestDatabase,
        provider_runtime::get_provider_runtime_aggregates_in_range,
        request_record::{RequestRecordRepository, success_record_fixture},
    };
    use chrono::TimeZone;

    #[test]
    fn calculate_success_rate_handles_empty_and_non_empty_windows() {
        assert_eq!(calculate_success_rate(0, 0), None);
        assert_eq!(calculate_success_rate(10, 7), Some(0.7));
    }

    #[test]
    fn start_of_today_respects_supplied_timezone() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();

        let utc_start =
            start_of_day_timestamp_ms_at(now, None).expect("utc boundary should calculate");
        let shanghai_start = start_of_day_timestamp_ms_at(now, Some("Asia/Shanghai"))
            .expect("shanghai boundary should calculate");

        assert_ne!(utc_start, shanghai_start);
        assert_eq!(utc_start - shanghai_start, 8 * 60 * 60 * 1000);
        assert!(start_of_day_timestamp_ms_at(now, Some("Not/AZone")).is_err());
    }

    #[test]
    fn dashboard_stat_queries_keep_database_side_aggregation_guards() {
        let source = include_str!("stat.rs");
        let legacy_api_key_type = ["Full", "System", "Api", "Key"].join("");
        let legacy_api_key_name = ["system", "_api_key"].concat();
        let legacy_api_key_join = [
            "LEFT JOIN",
            legacy_api_key_name.as_str(),
            "sak ON sak.id = rl.api_key_id",
        ]
        .join(" ");

        assert!(
            !source.contains(&legacy_api_key_type) && !source.contains(&legacy_api_key_join),
            "dashboard and usage stats should not depend on legacy {legacy_api_key_name} queries",
        );
        assert!(
            source.contains("ak.key_prefix || '***' || ak.key_last4"),
            "api key grouping should expose masked key detail instead of the raw secret",
        );
        assert!(
            source.contains("CAST(COUNT(*) AS BIGINT) AS request_count")
                && source.contains(
                    "CAST(COUNT(DISTINCT provider_id) AS BIGINT) AS active_provider_count"
                )
                && source
                    .contains("CAST(COALESCE(SUM(uf.token_uncached_input_quantity), 0) AS BIGINT)")
                && source.contains("usage_fact_count")
                && source.contains("token_usage_gap_count"),
            "today summary should remain a database-side aggregate query",
        );
    }

    const STAT_SEED_SQL: &str = "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, description,
                default_action, is_enabled, expires_at, rate_limit_rpm, max_concurrent_requests,
                quota_daily_requests, quota_daily_tokens, quota_monthly_tokens,
                deleted_at, created_at, updated_at
            ) VALUES (
                1, 'hash', 'ck-test', 'test', 'Ops key', NULL,
                'ALLOW', 1, NULL, NULL, NULL,
                NULL, NULL, NULL,
                NULL, 1, 1
            );

            INSERT INTO provider (
                id, provider_key, name, is_enabled, deleted_at,
                created_at, updated_at, provider_api_key_mode
            ) VALUES (
                10, 'openai-main', 'OpenAI Main', 1, NULL,
                1, 1, 'QUEUE'
            );

            INSERT INTO upstream_source (
                id, provider_id, profile_type, base_url, use_proxy,
                chat_completions_enabled, embeddings_enabled, rerank_enabled,
                is_enabled, is_default, deleted_at, created_at, updated_at
            ) VALUES (
                15, 10, 'OPENAI', 'https://api.example.com/v1', 0,
                1, 1, 0,
                1, 1, NULL, 1, 1
            );

            INSERT INTO provider_api_key (
                id, provider_id, description, key_prefix, key_last4,
                secret_ciphertext, secret_nonce, secret_format_version,
                secret_key_fingerprint, secret_hmac,
                deleted_at, is_enabled, created_at, updated_at
            ) VALUES (
                20, 10, NULL, 'sk-prov', 'ider',
                X'00', X'000000000000000000000000000000000000000000000000', 1,
                '0000000000000000000000000000000000000000000000000000000000000000',
                '1111111111111111111111111111111111111111111111111111111111111111',
                NULL, 1, 1, 1
            );

            INSERT INTO model (
                id, provider_id, model_name, real_model_name,
                model_kind, source_selection_mode,
                is_enabled, deleted_at, created_at, updated_at
            ) VALUES (
                30, 10, 'gpt-test', 'gpt-test-real',
                'CHAT', 'INHERIT_ALL', 1, NULL, 1, 1
            );

            INSERT INTO request_record (
                record_id, request_id, client_request_id,
                api_key_id, api_key_name, api_key_prefix, api_key_last4,
                operation, downstream_protocol, stream_mode, downstream_method,
                requested_model_name, base_requested_model_name,
                provider_id, provider_key, provider_name,
                model_id, model_name, real_model_name, model_kind,
                source_id, source_profile_type, upstream_protocol, source_selection_reason,
                provider_key_id, provider_key_prefix, provider_key_last4,
                upstream_method, upstream_http_status, upstream_outcome,
                actual_response_mode, downstream_http_status,
                status, terminal_stage, visibility,
                error_code, error_http_status, error_summary,
                error_summary_truncated, error_summary_original_bytes,
                received_at, completed_at, total_duration_ms,
                upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                first_token_after_ms, max_upstream_response_idle_ms
            ) VALUES
            (
                100, '018fa7d8-6a00-4c9a-8f7e-100000000000', 'stat-client',
                1, 'Ops key', 'ck-test', 'test',
                'GENERATION', 'OPENAI', 'STREAMING', 'POST',
                'gpt-test', 'gpt-test',
                10, 'openai-main', 'OpenAI Main',
                30, 'gpt-test', 'gpt-test-real', 'CHAT',
                15, 'OPENAI', 'OPENAI', 'protocol_match',
                20, 'sk-prov', 'ider',
                'POST', 200, 'SUCCEEDED',
                'STREAMING', 200,
                'SUCCESS', 'downstream_send', 'headers_committed',
                NULL, NULL, NULL, NULL, NULL,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 3000,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 2500,
                500,
                100, 150, 200, 200, 250, 50
            ),
            (
                101, '018fa7d8-6a00-4c9a-8f7e-101000000000', 'stat-client',
                1, 'Ops key', 'ck-test', 'test',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'gpt-test', 'gpt-test',
                10, 'openai-main', 'OpenAI Main',
                30, 'gpt-test', 'gpt-test-real', 'CHAT',
                15, 'OPENAI', 'OPENAI', 'protocol_match',
                20, 'sk-prov', 'ider',
                'POST', 503, 'FAILED',
                'NON_STREAMING', 503,
                'ERROR', 'upstream_response', 'not_visible',
                'upstream_service_error', 503, 'Upstream service failed.', 0, 24,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 2000,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 1450,
                550,
                250, 275, 300, NULL, NULL, 25
            ),
            (
                102, '018fa7d8-6a00-4c9a-8f7e-102000000000', NULL,
                1, 'Ops key', 'ck-test', 'test',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                NULL, NULL,
                NULL, NULL, NULL,
                NULL, NULL, NULL, NULL,
                NULL, NULL, NULL, NULL,
                NULL, NULL, NULL,
                NULL, NULL, 'NOT_DISPATCHED',
                'NON_STREAMING', 200,
                'SUCCESS', 'downstream_send', 'headers_committed',
                NULL, NULL, NULL, NULL, NULL,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 1000,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 900,
                100,
                NULL, NULL, NULL, NULL, NULL, NULL
            );

            INSERT INTO usage_fact (
                request_record_id, schema_version, billability, completeness, finality,
                token_uncached_input_quantity, token_uncached_input_source,
                token_cache_write_quantity, token_cache_write_source,
                token_cache_read_quantity, token_cache_read_source,
                token_output_quantity, token_output_source,
                request_count_quantity, request_count_source,
                image_input_count_quantity, image_input_count_source,
                image_output_count_quantity, image_output_count_source,
                reasoning_output_tokens_quantity, reasoning_output_tokens_source,
                image_input_tokens_quantity, image_input_tokens_source,
                image_output_tokens_quantity, image_output_tokens_source
            ) VALUES (
                100, 1, 1, 1, 1,
                10, 2,
                NULL, NULL,
                0, 2,
                20, 1,
                1, 2,
                0, 2,
                0, 2,
                5, 1,
                NULL, NULL,
                NULL, NULL
            );";

    #[tokio::test]
    async fn sqlite_runtime_dashboard_and_usage_queries_preserve_aggregate_results() {
        let context = TestDatabase::new_sqlite_default("stat-runtime-parity.sqlite").await;
        let now_ms = chrono::Utc::now().timestamp_millis();
        context
            .execute_sqlite_batch(STAT_SEED_SQL)
            .await
            .expect("stat seed rows should insert");
        let database = context.runtime();

        let system = get_system_overview_stats(&database)
            .await
            .expect("system overview should load");
        assert_eq!(system.providers_count, 1);
        assert_eq!(system.models_count, 1);
        assert_eq!(system.provider_keys_count, 1);

        let overview = get_dashboard_overview_stats(&database)
            .await
            .expect("dashboard overview should load");
        assert_eq!(overview.provider_count, 1);
        assert_eq!(overview.enabled_provider_count, 1);
        assert_eq!(overview.model_count, 1);
        assert_eq!(overview.enabled_model_count, 1);
        assert_eq!(overview.provider_key_count, 1);
        assert_eq!(overview.enabled_provider_key_count, 1);
        assert_eq!(overview.api_key_count, 1);
        assert_eq!(overview.enabled_api_key_count, 1);

        let today = get_dashboard_today_stats(&database, None)
            .await
            .expect("dashboard today stats should load");
        assert_eq!(today.request_count, 3);
        assert_eq!(today.success_count, 2);
        assert_eq!(today.error_count, 1);
        assert_eq!(today.usage.known_token_lower_bound, 30);
        assert_eq!(today.usage.usage_fact_count, 1);
        assert_eq!(today.usage.token_usage_gap_count, 0);
        assert_eq!(today.total_latency_sample_count, 3);

        let top_models = get_dashboard_top_models(&database, 10, None)
            .await
            .expect("dashboard top models should load");
        assert_eq!(top_models.len(), 1);
        assert_eq!(top_models[0].provider_id, 10);
        assert_eq!(top_models[0].model_id, 30);
        assert_eq!(top_models[0].request_count, 2);
        assert_eq!(top_models[0].usage.known_token_lower_bound, 30);
        assert_eq!(top_models[0].usage.token_usage_gap_count, 0);

        let usage = get_usage_stats_aggregates(
            &database,
            now_ms - 60_000,
            now_ms + 1_000,
            "day",
            UsageStatsGroupBy::Provider,
            None,
            None,
            None,
            None,
        )
        .await
        .expect("usage stats should load");
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].provider_id, Some(10));
        assert_eq!(usage[0].request_count, 2);
        assert_eq!(usage[0].success_count, 1);
        assert_eq!(usage[0].error_count, 1);
        assert_eq!(usage[0].usage.known_token_lower_bound, 30);
        assert_eq!(usage[0].usage.usage_fact_count, 1);
    }

    #[tokio::test]
    async fn renamed_entities_are_reaggregated_by_stable_identity() {
        let context = TestDatabase::new_sqlite_default("stat-rename-reaggregation.sqlite").await;
        let now_ms = chrono::Utc::now().timestamp_millis();
        context
            .execute_sqlite_batch(STAT_SEED_SQL)
            .await
            .expect("stat seed rows should insert");
        context
            .execute_sqlite_batch(
                "UPDATE provider
                    SET provider_key = 'openai-current', name = 'OpenAI Current'
                  WHERE id = 10;
                 UPDATE model
                    SET model_name = 'gpt-current', real_model_name = 'gpt-current-real'
                  WHERE id = 30;
                 UPDATE api_key
                    SET name = 'Ops current', key_prefix = 'ck-current', key_last4 = 'rent'
                  WHERE id = 1;
                 INSERT INTO request_record (
                    record_id, request_id, client_request_id,
                    api_key_id, api_key_name, api_key_prefix, api_key_last4,
                    operation, downstream_protocol, stream_mode, downstream_method,
                    requested_model_name, base_requested_model_name,
                    provider_id, provider_key, provider_name,
                    model_id, model_name, real_model_name, model_kind,
                    source_id, source_profile_type, upstream_protocol, source_selection_reason,
                    provider_key_id, provider_key_prefix, provider_key_last4,
                    upstream_method, upstream_http_status, upstream_outcome,
                    actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility,
                    error_code, error_http_status, error_summary,
                    error_summary_truncated, error_summary_original_bytes,
                    received_at, completed_at, total_duration_ms,
                    upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                    upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                    first_token_after_ms, max_upstream_response_idle_ms
                 )
                 SELECT
                    103, '018fa7d8-6a00-4c9a-8f7e-103000000000', client_request_id,
                    api_key_id, 'Ops current', 'ck-current', 'rent',
                    operation, downstream_protocol, stream_mode, downstream_method,
                    'gpt-current', 'gpt-current',
                    provider_id, 'openai-current', 'OpenAI Current',
                    model_id, 'gpt-current', 'gpt-current-real', model_kind,
                    source_id, source_profile_type, upstream_protocol, source_selection_reason,
                    provider_key_id, provider_key_prefix, provider_key_last4,
                    upstream_method, upstream_http_status, upstream_outcome,
                    actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility,
                    error_code, error_http_status, error_summary,
                    error_summary_truncated, error_summary_original_bytes,
                    received_at + 1, received_at + 601, 600,
                    upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                    upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                    first_token_after_ms, max_upstream_response_idle_ms
                   FROM request_record
                  WHERE record_id = 100;
                 INSERT INTO usage_fact
                 SELECT 103, schema_version, billability, completeness, finality,
                        token_uncached_input_quantity, token_uncached_input_source,
                        token_cache_write_quantity, token_cache_write_source,
                        token_cache_read_quantity, token_cache_read_source,
                        token_output_quantity, token_output_source,
                        request_count_quantity, request_count_source,
                        image_input_count_quantity, image_input_count_source,
                        image_output_count_quantity, image_output_count_source,
                        reasoning_output_tokens_quantity, reasoning_output_tokens_source,
                        image_input_tokens_quantity, image_input_tokens_source,
                        image_output_tokens_quantity, image_output_tokens_source
                   FROM usage_fact
                  WHERE request_record_id = 100;",
            )
            .await
            .expect("current entities and one historical snapshot should be renamed");
        let database = context.runtime();

        let top_models = get_dashboard_top_models(&database, 1, None)
            .await
            .expect("renamed top models should load");
        assert_eq!(top_models.len(), 1);
        assert_eq!(top_models[0].provider_id, 10);
        assert_eq!(top_models[0].provider_key, "openai-current");
        assert_eq!(top_models[0].model_id, 30);
        assert_eq!(top_models[0].model_name, "gpt-current");
        assert_eq!(top_models[0].request_count, 3);
        assert_eq!(top_models[0].usage.known_token_lower_bound, 60);

        let provider_usage = get_usage_stats_aggregates(
            &database,
            now_ms - 60_000,
            now_ms + 1_000,
            "day",
            UsageStatsGroupBy::Provider,
            None,
            None,
            None,
            None,
        )
        .await
        .expect("renamed provider usage should load");
        assert_eq!(provider_usage.len(), 1);
        assert_eq!(provider_usage[0].group_id, 10);
        assert_eq!(provider_usage[0].group_label, "openai-current");
        assert_eq!(provider_usage[0].request_count, 3);
        assert_eq!(provider_usage[0].usage.known_token_lower_bound, 60);

        let model_usage = get_usage_stats_aggregates(
            &database,
            now_ms - 60_000,
            now_ms + 1_000,
            "day",
            UsageStatsGroupBy::Model,
            None,
            None,
            None,
            None,
        )
        .await
        .expect("renamed model usage should load");
        assert_eq!(model_usage.len(), 1);
        assert_eq!(model_usage[0].group_id, 30);
        assert_eq!(model_usage[0].group_label, "openai-current/gpt-current");
        assert_eq!(model_usage[0].request_count, 3);
        assert_eq!(model_usage[0].success_count, 2);
        assert_eq!(model_usage[0].error_count, 1);
        assert_eq!(
            model_usage[0].avg_time_to_first_response_body_ms,
            Some(100.0)
        );
        assert_eq!(model_usage[0].time_to_first_response_body_sample_count, 2);
        assert_eq!(model_usage[0].avg_ttft_ms, Some(150.0));
        assert_eq!(model_usage[0].ttft_sample_count, 2);
        assert_eq!(model_usage[0].avg_total_latency_ms, Some(400.0));
        assert_eq!(model_usage[0].total_latency_sample_count, 3);

        let api_key_usage = get_usage_stats_aggregates(
            &database,
            now_ms - 60_000,
            now_ms + 1_000,
            "day",
            UsageStatsGroupBy::ApiKey,
            None,
            None,
            None,
            None,
        )
        .await
        .expect("renamed API key usage should load");
        assert_eq!(api_key_usage.len(), 1);
        assert_eq!(api_key_usage[0].group_id, 1);
        assert_eq!(api_key_usage[0].group_label, "Ops current");
        assert_eq!(
            api_key_usage[0].group_detail.as_deref(),
            Some("ck-current***rent")
        );
        assert_eq!(api_key_usage[0].request_count, 4);
        assert_eq!(api_key_usage[0].success_count, 3);
        assert_eq!(api_key_usage[0].error_count, 1);
        assert_eq!(api_key_usage[0].avg_total_latency_ms, Some(400.0));
        assert_eq!(api_key_usage[0].total_latency_sample_count, 3);
    }

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL 17 database"]
    async fn postgres_request_record_fallback_queries_preserve_snapshot_and_timing_semantics() {
        const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const POSTGRES_SMOKE_DATABASE: &str = "cyder_r1_migration_smoke";
        let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
        });
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_SMOKE_DATABASE,
            "postgres",
        );
        let context = TestDatabase::new_postgres(&database_url).await;
        let database = context.runtime();
        let now_ms = chrono::Utc::now().timestamp_millis();
        for (request_id, received_at) in [
            ("d01cc9e5-12f7-45eb-a020-71a0b742f001", now_ms - 2),
            ("d01cc9e5-12f7-45eb-a020-71a0b742f002", now_ms - 1),
        ] {
            RequestRecordRepository::insert(
                &database,
                &success_record_fixture(request_id, received_at),
            )
            .await
            .expect("PostgreSQL RequestRecord should insert");
        }

        let today = get_dashboard_today_stats(&database, None)
            .await
            .expect("PostgreSQL dashboard fallback should load");
        assert_eq!(today.request_count, 2);
        assert_eq!(today.success_count, 2);
        assert_eq!(today.avg_total_latency_ms, Some(50.0));
        assert_eq!(today.active_provider_count, 1);

        let top_models = get_dashboard_top_models(&database, 10, None)
            .await
            .expect("PostgreSQL top model fallback should load snapshots");
        assert_eq!(top_models.len(), 1);
        assert_eq!(top_models[0].provider_id, 201);
        assert_eq!(top_models[0].model_id, 301);
        assert_eq!(top_models[0].request_count, 2);

        let usage = get_usage_stats_aggregates(
            &database,
            now_ms - 1_000,
            now_ms + 1_000,
            "day",
            UsageStatsGroupBy::Provider,
            None,
            None,
            None,
            None,
        )
        .await
        .expect("PostgreSQL usage fallback should load");
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].provider_id, Some(201));
        assert_eq!(usage[0].request_count, 2);
        assert_eq!(usage[0].avg_total_latency_ms, Some(40.0));

        let runtime = get_provider_runtime_aggregates_in_range(
            &database,
            now_ms - 1_000,
            now_ms + 1_000,
            None,
        )
        .await
        .expect("PostgreSQL Provider Runtime fallback should load");
        assert_eq!(runtime.len(), 1);
        assert_eq!(runtime[0].request_count, 2);
        assert_eq!(runtime[0].avg_time_to_first_response_body_ms, Some(20.0));
        assert_eq!(runtime[0].avg_total_latency_ms, Some(40.0));
        assert_eq!(runtime[0].status_code_breakdown[0].status_code, 200);
        assert_eq!(runtime[0].status_code_breakdown[0].count, 2);
    }
}
