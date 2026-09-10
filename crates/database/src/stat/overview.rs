use super::usage::{calculate_success_rate, start_of_today_timestamp_ms};
use super::*;

pub async fn get_system_overview_stats(
    database: &DatabaseRuntime,
) -> DbResult<SystemOverviewStats> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        use crate::_postgres_schema::*;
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
                        let provider_credentials_query = provider_credential::table
                            .filter(provider_credential::dsl::deleted_at.is_null())
                            .select(count_star());
                        let provider_credentials_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_credentials_query,
                            &mut **conn,
                        )
                        .await?;
                        Ok(SystemOverviewStats {
                            providers_count,
                            models_count,
                            provider_credentials_count,
                        })
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        use crate::_sqlite_schema::*;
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
                        let provider_credentials_query = provider_credential::table
                            .filter(provider_credential::dsl::deleted_at.is_null())
                            .select(count_star());
                        let provider_credentials_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_credentials_query,
                            &mut **conn,
                        )
                        .await?;
                        Ok(SystemOverviewStats {
                            providers_count,
                            models_count,
                            provider_credentials_count,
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
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .filter(
                                    provider::dsl::deleted_at
                                        .is_null()
                                        .and(provider_version::dsl::is_enabled.eq(true)),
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
                        let enabled_model_count =
                            diesel_async::RunQueryDsl::first::<i64>(
                                model::table
                                    .inner_join(model_version::table.on(
                                        model_version::dsl::id.eq(model::dsl::current_version_id),
                                    ))
                                    .filter(
                                        model::dsl::deleted_at
                                            .is_null()
                                            .and(model_version::dsl::is_enabled.eq(true)),
                                    )
                                    .select(count_star()),
                                &mut *$conn,
                            )
                            .await?;
                        let provider_credential_count = diesel_async::RunQueryDsl::first::<i64>(
                            provider_credential::table
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .select(count_star()),
                            &mut *$conn,
                        )
                        .await?;
                        let enabled_provider_credential_count =
                            diesel_async::RunQueryDsl::first::<i64>(
                                provider_credential::table
                                    .filter(
                                        provider_credential::dsl::deleted_at
                                            .is_null()
                                            .and(provider_credential::dsl::is_enabled.eq(true)),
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
                                .inner_join(api_key_version::table.on(
                                    api_key_version::dsl::id.eq(api_key::dsl::current_version_id),
                                ))
                                .filter(
                                    api_key::dsl::deleted_at
                                        .is_null()
                                        .and(api_key_version::dsl::is_enabled.eq(true)),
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
                            provider_credential_count,
                            enabled_provider_credential_count,
                            api_key_count,
                            enabled_api_key_count,
                        })
                    }};
                }
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        use crate::_postgres_schema::*;
                        load_counts!(&mut **conn)
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        use crate::_sqlite_schema::*;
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
                    PersistenceError::DatabaseFatal(Some(format!(
                        "Failed to load dashboard today aggregate: {}",
                        error
                    )))
                })
            })
        })
        .await
}
