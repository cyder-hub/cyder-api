use super::*;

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
                            PersistenceError::DatabaseFatal(Some(format!(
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
                            PersistenceError::DatabaseFatal(Some(format!(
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

pub(super) fn start_of_day_timestamp_ms_at(
    now: DateTime<Utc>,
    timezone: Option<&str>,
) -> DbResult<i64> {
    let tz = parse_stats_timezone(timezone)?;
    let today_in_tz = now.with_timezone(&tz).date_naive();
    let local_start = today_in_tz.and_hms_opt(0, 0, 0).ok_or_else(|| {
        PersistenceError::InternalServerError(Some("Invalid local day start".to_string()))
    })?;
    tz.from_local_datetime(&local_start)
        .earliest()
        .map(|value| value.timestamp_millis())
        .ok_or_else(|| {
            PersistenceError::InternalServerError(Some(format!(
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
        PersistenceError::InternalServerError(Some(format!(
            "Invalid configured timezone '{}'; update config.yaml and restart before reading today stats",
            timezone
        )))
    })
}

pub(super) fn calculate_success_rate(request_count: i64, success_count: i64) -> Option<f64> {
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
