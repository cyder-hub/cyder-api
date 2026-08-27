use super::*;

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
                                PersistenceError::DatabaseFatal(Some(format!(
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
                                    PersistenceError::DatabaseFatal(Some(format!(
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
                                    PersistenceError::DatabaseFatal(Some(format!(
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
                                    PersistenceError::DatabaseFatal(Some(format!(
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
                            PersistenceError::DatabaseFatal(Some(format!(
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
                    PersistenceError::DatabaseFatal(Some(format!(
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
                    PersistenceError::DatabaseFatal(Some(format!(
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
                    PersistenceError::DatabaseFatal(Some(format!(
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
