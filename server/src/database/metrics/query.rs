use super::*;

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
                        PersistenceError::DatabaseFatal(Some(format!(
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
                        PersistenceError::DatabaseFatal(Some(format!(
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
                        PersistenceError::DatabaseFatal(Some(format!(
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
                        PersistenceError::DatabaseFatal(Some(format!(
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
