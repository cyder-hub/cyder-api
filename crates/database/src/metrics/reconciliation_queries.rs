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
                        diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query(
                                "SELECT COUNT(*) AS count FROM request_record rr \
                                 LEFT JOIN metric_ingested_request_record marker \
                                   ON marker.request_record_id = rr.record_id \
                                 WHERE rr.received_at >= $1 AND rr.received_at < $2 \
                                   AND marker.request_record_id IS NULL",
                            )
                            .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(end_time_ms),
                            &mut **conn,
                        )
                        .await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query(
                                "SELECT COUNT(*) AS count FROM request_record rr \
                                 LEFT JOIN metric_ingested_request_record marker \
                                   ON marker.request_record_id = rr.record_id \
                                 WHERE rr.received_at >= ? AND rr.received_at < ? \
                                   AND marker.request_record_id IS NULL",
                            )
                            .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(end_time_ms),
                            &mut **conn,
                        )
                        .await
                    }
                };
                result
                    .map(|row| row.count)
                    .map_err(|error| metric_db_error("count uningested RequestRecords", error))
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
    validate_reconciliation_query(start_time_ms, end_time_ms, limit)?;
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let result = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            diesel::sql_query(
                                "SELECT rr.record_id, rr.received_at FROM request_record rr \
                                 LEFT JOIN metric_ingested_request_record marker \
                                   ON marker.request_record_id = rr.record_id \
                                 WHERE rr.received_at >= $1 AND rr.received_at < $2 \
                                   AND marker.request_record_id IS NULL \
                                 ORDER BY rr.received_at, rr.record_id LIMIT $3",
                            )
                            .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(limit),
                            &mut **conn,
                        )
                        .await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            diesel::sql_query(
                                "SELECT rr.record_id, rr.received_at FROM request_record rr \
                                 LEFT JOIN metric_ingested_request_record marker \
                                   ON marker.request_record_id = rr.record_id \
                                 WHERE rr.received_at >= ? AND rr.received_at < ? \
                                   AND marker.request_record_id IS NULL \
                                 ORDER BY rr.received_at, rr.record_id LIMIT ?",
                            )
                            .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(limit),
                            &mut **conn,
                        )
                        .await
                    }
                };
                result.map_err(|error| metric_db_error("list uningested RequestRecords", error))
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
    validate_reconciliation_query(start_time_ms, end_time_ms, limit)?;
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                let result = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            diesel::sql_query(
                                "SELECT record_id, received_at FROM request_record \
                                 WHERE received_at >= $1 AND received_at < $2 \
                                   AND (received_at > $3 OR (received_at = $3 AND record_id > $4)) \
                                 ORDER BY received_at, record_id LIMIT $5",
                            )
                            .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(after_received_at)
                            .bind::<diesel::sql_types::BigInt, _>(after_request_record_id)
                            .bind::<diesel::sql_types::BigInt, _>(limit),
                            &mut **conn,
                        )
                        .await
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        diesel_async::RunQueryDsl::load::<ReconciliationRequestRecordRef>(
                            diesel::sql_query(
                                "SELECT record_id, received_at FROM request_record \
                                 WHERE received_at >= ? AND received_at < ? \
                                   AND (received_at > ? OR (received_at = ? AND record_id > ?)) \
                                 ORDER BY received_at, record_id LIMIT ?",
                            )
                            .bind::<diesel::sql_types::BigInt, _>(start_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(end_time_ms)
                            .bind::<diesel::sql_types::BigInt, _>(after_received_at)
                            .bind::<diesel::sql_types::BigInt, _>(after_received_at)
                            .bind::<diesel::sql_types::BigInt, _>(after_request_record_id)
                            .bind::<diesel::sql_types::BigInt, _>(limit),
                            &mut **conn,
                        )
                        .await
                    }
                };
                result.map_err(|error| metric_db_error("list RequestRecords for repair", error))
            })
        })
        .await
}

fn validate_reconciliation_query(start: i64, end: i64, limit: i64) -> DbResult<()> {
    if start < 0 || start >= end || !(1..=METRIC_RECONCILIATION_BATCH_MAX as i64).contains(&limit) {
        return Err(metric_integrity("invalid metrics reconciliation query"));
    }
    Ok(())
}
