use super::*;

type RequestUsageRow = (MetricRequestRollupMinute, Option<MetricUsageRollupMinute>);

#[derive(Queryable, Debug)]
struct MetricRequestUsagePresenceRow {
    bucket_start_ms: i64,
    scope_type: String,
    scope_id: String,
    scope_label: Option<String>,
    label_received_at: Option<i64>,
    label_request_record_id: Option<i64>,
    request_count: i64,
    success_count: i64,
    error_count: i64,
    cancelled_count: i64,
    time_to_first_response_body_sum_ms: i64,
    time_to_first_response_body_count: i64,
    ttft_sum_ms: i64,
    ttft_count: i64,
    total_latency_sum_ms: i64,
    total_latency_count: i64,
    usage_fact_count: Option<i64>,
}

impl MetricRequestUsagePresenceRow {
    fn into_request(self) -> MetricRequestRollupMinute {
        MetricRequestRollupMinute {
            bucket_start_ms: self.bucket_start_ms,
            scope_type: self.scope_type,
            scope_id: self.scope_id,
            scope_label: self.scope_label,
            label_received_at: self.label_received_at,
            label_request_record_id: self.label_request_record_id,
            request_count: self.request_count,
            success_count: self.success_count,
            error_count: self.error_count,
            cancelled_count: self.cancelled_count,
            time_to_first_response_body_sum_ms: self.time_to_first_response_body_sum_ms,
            time_to_first_response_body_count: self.time_to_first_response_body_count,
            ttft_sum_ms: self.ttft_sum_ms,
            ttft_count: self.ttft_count,
            total_latency_sum_ms: self.total_latency_sum_ms,
            total_latency_count: self.total_latency_count,
            created_at: 0,
            updated_at: 0,
        }
    }
}

pub async fn query_request_window_aggregates(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: Option<&str>,
    scope_id_filter: Option<&str>,
) -> DbResult<Vec<MetricRequestWindowAggregate>> {
    let rows = load_request_usage_minutes(
        database,
        start_time_ms,
        end_time_ms,
        scope_type_filter,
        scope_id_filter,
        false,
    )
    .await?;
    aggregate_request_rows(rows)
}

pub async fn list_request_rollup_minutes(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: Option<&str>,
    scope_id_filter: Option<&str>,
) -> DbResult<Vec<MetricRequestMinuteAggregate>> {
    load_request_usage_minutes(
        database,
        start_time_ms,
        end_time_ms,
        scope_type_filter,
        scope_id_filter,
        true,
    )
    .await?
    .into_iter()
    .map(|(request, usage)| {
        Ok(MetricRequestMinuteAggregate {
            request,
            usage: usage
                .as_ref()
                .map(MetricUsageRollupMinute::to_aggregate)
                .transpose()?
                .unwrap_or_default(),
        })
    })
    .collect()
}

async fn load_request_usage_minutes(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    scope_type_filter: Option<&str>,
    scope_id_filter: Option<&str>,
    ordered: bool,
) -> DbResult<Vec<RequestUsageRow>> {
    if start_time_ms < 0 || start_time_ms >= end_time_ms {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid metrics query range".to_string(),
        )));
    }
    let scope_type_filter = scope_type_filter.map(str::to_string);
    let scope_id_filter = scope_id_filter.map(str::to_string);
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let join = metric_request_rollup_minute::table.left_join(
                        metric_usage_rollup_minute::table.on(
                            metric_usage_rollup_minute::dsl::bucket_start_ms
                                .eq(metric_request_rollup_minute::dsl::bucket_start_ms)
                                .and(
                                    metric_usage_rollup_minute::dsl::scope_type
                                        .eq(metric_request_rollup_minute::dsl::scope_type),
                                )
                                .and(
                                    metric_usage_rollup_minute::dsl::scope_id
                                        .eq(metric_request_rollup_minute::dsl::scope_id),
                                ),
                        ),
                    );
                    let mut query = join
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
                    if ordered {
                        query = query.order_by((
                            metric_request_rollup_minute::dsl::bucket_start_ms.asc(),
                            metric_request_rollup_minute::dsl::scope_type.asc(),
                            metric_request_rollup_minute::dsl::scope_id.asc(),
                        ));
                    }
                    let query = query.select((
                        metric_request_rollup_minute::dsl::bucket_start_ms,
                        metric_request_rollup_minute::dsl::scope_type,
                        metric_request_rollup_minute::dsl::scope_id,
                        metric_request_rollup_minute::dsl::scope_label,
                        metric_request_rollup_minute::dsl::label_received_at,
                        metric_request_rollup_minute::dsl::label_request_record_id,
                        metric_request_rollup_minute::dsl::request_count,
                        metric_request_rollup_minute::dsl::success_count,
                        metric_request_rollup_minute::dsl::error_count,
                        metric_request_rollup_minute::dsl::cancelled_count,
                        metric_request_rollup_minute::dsl::time_to_first_response_body_sum_ms,
                        metric_request_rollup_minute::dsl::time_to_first_response_body_count,
                        metric_request_rollup_minute::dsl::ttft_sum_ms,
                        metric_request_rollup_minute::dsl::ttft_count,
                        metric_request_rollup_minute::dsl::total_latency_sum_ms,
                        metric_request_rollup_minute::dsl::total_latency_count,
                        metric_usage_rollup_minute::dsl::usage_fact_count.nullable(),
                    ));
                    let requests = diesel_async::RunQueryDsl::load::<
                        MetricRequestUsagePresenceRow,
                    >(query, &mut **conn)
                    .await
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "failed to query metrics request/usage window {start_time_ms}..{end_time_ms}: {error}"
                        )))
                    })?;

                    let mut usage_query = metric_usage_rollup_minute::table
                        .filter(metric_usage_rollup_minute::dsl::bucket_start_ms.ge(start_time_ms))
                        .filter(metric_usage_rollup_minute::dsl::bucket_start_ms.lt(end_time_ms))
                        .into_boxed();
                    if let Some(scope_type_filter) = scope_type_filter.as_deref() {
                        usage_query = usage_query.filter(
                            metric_usage_rollup_minute::dsl::scope_type.eq(scope_type_filter),
                        );
                    }
                    if let Some(scope_id_filter) = scope_id_filter.as_deref() {
                        usage_query = usage_query.filter(
                            metric_usage_rollup_minute::dsl::scope_id.eq(scope_id_filter),
                        );
                    }
                    let usage_rows = diesel_async::RunQueryDsl::load::<
                        MetricUsageRollupMinuteDb,
                    >(
                        usage_query.select(MetricUsageRollupMinuteDb::as_select()),
                        &mut **conn,
                    )
                    .await
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "failed to query metrics Usage window {start_time_ms}..{end_time_ms}: {error}"
                        )))
                    })?;
                    let mut usage_by_key = usage_rows
                        .into_iter()
                        .map(MetricUsageRollupMinuteDb::from_db)
                        .map(|usage| {
                            (
                                (
                                    usage.bucket_start_ms,
                                    usage.scope_type.clone(),
                                    usage.scope_id.clone(),
                                ),
                                usage,
                            )
                        })
                        .collect::<BTreeMap<_, _>>();
                    let mut rows = Vec::with_capacity(requests.len());
                    for request_with_presence in requests {
                        let expected_usage_fact_count = request_with_presence.usage_fact_count;
                        let request = request_with_presence.into_request();
                        let usage = usage_by_key.remove(&(
                            request.bucket_start_ms,
                            request.scope_type.clone(),
                            request.scope_id.clone(),
                        ));
                        if expected_usage_fact_count != usage.as_ref().map(|row| row.usage_fact_count) {
                            return Err(PersistenceError::DatabaseFatal(Some(
                                "metrics Request/Usage projection changed during read".to_string(),
                            )));
                        }
                        rows.push((request, usage));
                    }
                    if !usage_by_key.is_empty() {
                        return Err(PersistenceError::DatabaseFatal(Some(
                            "metrics Usage projection contains an orphan row".to_string(),
                        )));
                    }
                    Ok(rows)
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
    let rows = list_http_status_rollup_minutes(
        database,
        start_time_ms,
        end_time_ms,
        scope_type_filter,
        Some(scope_id_filter),
    )
    .await?;
    let mut by_status = BTreeMap::<i32, i64>::new();
    for row in rows {
        let entry = by_status.entry(row.http_status).or_default();
        *entry = checked_metric_add(*entry, row.count, "http_status.count")?;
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
    if start_time_ms < 0 || start_time_ms >= end_time_ms {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid metrics HTTP query range".to_string(),
        )));
    }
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
                    let query = query
                        .order_by((
                            metric_http_status_rollup_minute::dsl::bucket_start_ms.asc(),
                            metric_http_status_rollup_minute::dsl::scope_id.asc(),
                            metric_http_status_rollup_minute::dsl::http_status.asc(),
                        ))
                        .select(MetricHttpStatusRollupMinuteDb::as_select());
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
                            "failed to query HTTP metrics window {start_time_ms}..{end_time_ms} for {scope_type_filter}: {error}"
                        )))
                    })
                })
            })
        })
        .await
}

fn aggregate_request_rows(
    rows: Vec<RequestUsageRow>,
) -> DbResult<Vec<MetricRequestWindowAggregate>> {
    let mut by_scope = BTreeMap::<(String, String), MetricRequestWindowAggregate>::new();
    for (row, usage) in rows {
        let entry = by_scope
            .entry((row.scope_type.clone(), row.scope_id.clone()))
            .or_insert_with(|| MetricRequestWindowAggregate {
                scope_type: row.scope_type.clone(),
                scope_id: row.scope_id.clone(),
                ..Default::default()
            });
        update_historical_label(entry, &row);
        add_request_row(entry, &row)?;
        if let Some(usage) = usage {
            entry.usage.checked_add_assign(&usage.to_aggregate()?)?;
        }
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
    Ok(by_scope.into_values().collect())
}

fn update_historical_label(
    aggregate: &mut MetricRequestWindowAggregate,
    row: &MetricRequestRollupMinute,
) {
    let candidate = row.label_received_at.zip(row.label_request_record_id);
    let current = aggregate
        .label_received_at
        .zip(aggregate.label_request_record_id);
    if candidate.is_some() && candidate > current {
        aggregate.scope_label.clone_from(&row.scope_label);
        aggregate.label_received_at = row.label_received_at;
        aggregate.label_request_record_id = row.label_request_record_id;
    }
}

fn add_request_row(
    aggregate: &mut MetricRequestWindowAggregate,
    row: &MetricRequestRollupMinute,
) -> DbResult<()> {
    macro_rules! add {
        ($field:ident) => {
            aggregate.$field =
                checked_metric_add(aggregate.$field, row.$field, stringify!($field))?;
        };
    }
    add!(request_count);
    add!(success_count);
    add!(error_count);
    add!(cancelled_count);
    add!(time_to_first_response_body_sum_ms);
    add!(time_to_first_response_body_count);
    add!(ttft_sum_ms);
    add!(ttft_count);
    add!(total_latency_sum_ms);
    add!(total_latency_count);
    Ok(())
}

fn update_latest_ms(target: &mut Option<i64>, candidate: i64) {
    *target = Some(target.map_or(candidate, |current| current.max(candidate)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_row(
        bucket_start_ms: i64,
        label: &str,
        label_received_at: i64,
        label_request_record_id: i64,
        success: bool,
    ) -> MetricRequestRollupMinute {
        MetricRequestRollupMinute {
            bucket_start_ms,
            scope_type: "PROVIDER".to_string(),
            scope_id: "7".to_string(),
            scope_label: Some(label.to_string()),
            label_received_at: Some(label_received_at),
            label_request_record_id: Some(label_request_record_id),
            request_count: 1,
            success_count: i64::from(success),
            error_count: i64::from(!success),
            cancelled_count: 0,
            time_to_first_response_body_sum_ms: 0,
            time_to_first_response_body_count: 0,
            ttft_sum_ms: 0,
            ttft_count: 0,
            total_latency_sum_ms: 1,
            total_latency_count: 1,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn usage_row(bucket_start_ms: i64) -> MetricUsageRollupMinute {
        MetricUsageRollupMinute {
            bucket_start_ms,
            scope_type: "PROVIDER".to_string(),
            scope_id: "7".to_string(),
            token_uncached_input_sum: 0,
            token_uncached_input_known_count: 0,
            token_cache_write_sum: 0,
            token_cache_write_known_count: 0,
            token_cache_read_sum: 0,
            token_cache_read_known_count: 0,
            token_output_sum: 2,
            token_output_known_count: 1,
            image_input_count_sum: 0,
            image_input_count_known_count: 0,
            image_output_count_sum: 0,
            image_output_count_known_count: 0,
            reasoning_output_tokens_sum: 0,
            reasoning_output_tokens_known_count: 0,
            image_input_tokens_sum: 0,
            image_input_tokens_known_count: 0,
            image_output_tokens_sum: 0,
            image_output_tokens_known_count: 0,
            usage_fact_count: 1,
            usage_partial_count: 0,
            usage_non_final_count: 0,
            token_usage_gap_count: 0,
        }
    }

    #[test]
    fn left_join_projection_keeps_request_without_usage_and_latest_historical_label() {
        let rows = vec![
            (request_row(60_000, "renamed", 70_000, 12, false), None),
            (
                request_row(0, "original", 10_000, 11, true),
                Some(usage_row(0)),
            ),
        ];

        let aggregate = aggregate_request_rows(rows)
            .expect("small metrics projection should aggregate")
            .pop()
            .expect("provider aggregate should exist");
        assert_eq!(aggregate.request_count, 2);
        assert_eq!(aggregate.success_count, 1);
        assert_eq!(aggregate.error_count, 1);
        assert_eq!(aggregate.scope_label.as_deref(), Some("renamed"));
        assert_eq!(aggregate.usage.usage_fact_count, 1);
        assert_eq!(aggregate.usage.usage_complete_count, 1);
        assert_eq!(aggregate.usage.request_count.known_sum, 1);
        assert_eq!(aggregate.usage.token_output.known_sum, 2);
    }
}
