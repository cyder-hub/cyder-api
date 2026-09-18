use super::*;
use std::collections::BTreeSet;

const METRICS_INGEST_GATE: i64 = 75_270_010;

macro_rules! lock_metrics_ingest_gate {
    ($conn:expr, $backend:expr) => {
        if $backend == crate::runtime::DatabaseBackendKind::Postgres {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(format!(
                    "SELECT pg_advisory_xact_lock({METRICS_INGEST_GATE})"
                )),
                &mut *$conn,
            )
            .await
            .map_err(|error| metric_db_error("lock metrics ingest gate", error))?;
        }
    };
}

macro_rules! load_request_rollup {
    ($conn:expr, $delta:expr) => {{
        diesel_async::RunQueryDsl::first::<MetricRequestRollupMinuteDb>(
            metric_request_rollup_minute::table
                .filter(
                    metric_request_rollup_minute::dsl::bucket_start_ms.eq($delta.bucket_start_ms),
                )
                .filter(metric_request_rollup_minute::dsl::scope_type.eq(&$delta.scope_type))
                .filter(metric_request_rollup_minute::dsl::scope_id.eq(&$delta.scope_id))
                .select(MetricRequestRollupMinuteDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map(|row| row.map(MetricRequestRollupMinuteDb::from_db))
        .map_err(|error| metric_db_error("load request rollup", error))?
    }};
}

macro_rules! store_request_rollup {
    ($conn:expr, $row:expr) => {{
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                metric_request_rollup_minute::table
                    .filter(
                        metric_request_rollup_minute::dsl::bucket_start_ms.eq($row.bucket_start_ms),
                    )
                    .filter(metric_request_rollup_minute::dsl::scope_type.eq(&$row.scope_type))
                    .filter(metric_request_rollup_minute::dsl::scope_id.eq(&$row.scope_id)),
            )
            .set(MetricRequestRollupMinuteDb::to_db($row)),
            &mut *$conn,
        )
        .await
        .map_err(|error| metric_db_error("update request rollup", error))?;
        if affected != 1 {
            return Err(metric_integrity("request rollup update missed its row"));
        }
    }};
}

macro_rules! upsert_request_rollup {
    ($conn:expr, $delta:expr) => {{
        validate_request_delta($delta)?;
        if let Some(mut current) = load_request_rollup!($conn, $delta) {
            merge_request_delta(&mut current, $delta)?;
            store_request_rollup!($conn, &current);
        } else {
            let affected = diesel_async::RunQueryDsl::execute(
                diesel::insert_into(metric_request_rollup_minute::table)
                    .values(MetricRequestRollupMinuteDb::to_db($delta)),
                &mut *$conn,
            )
            .await
            .map_err(|error| metric_db_error("insert request rollup", error))?;
            if affected != 1 {
                return Err(metric_integrity("request rollup insert missed its row"));
            }
        }
    }};
}

macro_rules! load_usage_rollup {
    ($conn:expr, $delta:expr) => {{
        diesel_async::RunQueryDsl::first::<MetricUsageRollupMinuteDb>(
            metric_usage_rollup_minute::table
                .filter(metric_usage_rollup_minute::dsl::bucket_start_ms.eq($delta.bucket_start_ms))
                .filter(metric_usage_rollup_minute::dsl::scope_type.eq(&$delta.scope_type))
                .filter(metric_usage_rollup_minute::dsl::scope_id.eq(&$delta.scope_id))
                .select(MetricUsageRollupMinuteDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map(|row| row.map(MetricUsageRollupMinuteDb::from_db))
        .map_err(|error| metric_db_error("load usage rollup", error))?
    }};
}

macro_rules! store_usage_rollup {
    ($conn:expr, $row:expr) => {{
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                metric_usage_rollup_minute::table
                    .filter(
                        metric_usage_rollup_minute::dsl::bucket_start_ms.eq($row.bucket_start_ms),
                    )
                    .filter(metric_usage_rollup_minute::dsl::scope_type.eq(&$row.scope_type))
                    .filter(metric_usage_rollup_minute::dsl::scope_id.eq(&$row.scope_id)),
            )
            .set(MetricUsageRollupMinuteDb::to_db($row)),
            &mut *$conn,
        )
        .await
        .map_err(|error| metric_db_error("update usage rollup", error))?;
        if affected != 1 {
            return Err(metric_integrity("usage rollup update missed its row"));
        }
    }};
}

macro_rules! upsert_usage_rollup {
    ($conn:expr, $delta:expr) => {{
        validate_usage_delta($delta)?;
        if let Some(mut current) = load_usage_rollup!($conn, $delta) {
            merge_usage_delta(&mut current, $delta)?;
            store_usage_rollup!($conn, &current);
        } else {
            let affected = diesel_async::RunQueryDsl::execute(
                diesel::insert_into(metric_usage_rollup_minute::table)
                    .values(MetricUsageRollupMinuteDb::to_db($delta)),
                &mut *$conn,
            )
            .await
            .map_err(|error| metric_db_error("insert usage rollup", error))?;
            if affected != 1 {
                return Err(metric_integrity("usage rollup insert missed its row"));
            }
        }
    }};
}

macro_rules! load_http_rollup {
    ($conn:expr, $delta:expr) => {{
        diesel_async::RunQueryDsl::first::<MetricHttpStatusRollupMinuteDb>(
            metric_http_status_rollup_minute::table
                .filter(
                    metric_http_status_rollup_minute::dsl::bucket_start_ms
                        .eq($delta.bucket_start_ms),
                )
                .filter(metric_http_status_rollup_minute::dsl::scope_type.eq(&$delta.scope_type))
                .filter(metric_http_status_rollup_minute::dsl::scope_id.eq(&$delta.scope_id))
                .filter(metric_http_status_rollup_minute::dsl::http_status.eq($delta.http_status))
                .select(MetricHttpStatusRollupMinuteDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map(|row| row.map(MetricHttpStatusRollupMinuteDb::from_db))
        .map_err(|error| metric_db_error("load HTTP rollup", error))?
    }};
}

macro_rules! upsert_http_rollup {
    ($conn:expr, $delta:expr) => {{
        validate_http_delta($delta)?;
        if let Some(mut current) = load_http_rollup!($conn, $delta) {
            current.count = checked_metric_add(current.count, $delta.count, "http_status.count")?;
            let affected = diesel_async::RunQueryDsl::execute(
                diesel::update(
                    metric_http_status_rollup_minute::table
                        .filter(
                            metric_http_status_rollup_minute::dsl::bucket_start_ms
                                .eq(current.bucket_start_ms),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::scope_type
                                .eq(&current.scope_type),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::scope_id.eq(&current.scope_id),
                        )
                        .filter(
                            metric_http_status_rollup_minute::dsl::http_status
                                .eq(current.http_status),
                        ),
                )
                .set(MetricHttpStatusRollupMinuteDb::to_db(&current)),
                &mut *$conn,
            )
            .await
            .map_err(|error| metric_db_error("update HTTP rollup", error))?;
            if affected != 1 {
                return Err(metric_integrity("HTTP rollup update missed its row"));
            }
        } else {
            let affected = diesel_async::RunQueryDsl::execute(
                diesel::insert_into(metric_http_status_rollup_minute::table)
                    .values(MetricHttpStatusRollupMinuteDb::to_db($delta)),
                &mut *$conn,
            )
            .await
            .map_err(|error| metric_db_error("insert HTTP rollup", error))?;
            if affected != 1 {
                return Err(metric_integrity("HTTP rollup insert missed its row"));
            }
        }
    }};
}

pub async fn ingest_metric_rollups(
    database: &DatabaseRuntime,
    marker: &MetricIngestedRequestRecord,
    request_rollups: &[MetricRequestRollupMinute],
    usage_rollups: &[MetricUsageRollupMinute],
    http_status_rollups: &[MetricHttpStatusRollupMinute],
) -> DbResult<bool> {
    let request_keys = request_rollups
        .iter()
        .map(|row| {
            (
                row.bucket_start_ms,
                row.scope_type.as_str(),
                row.scope_id.as_str(),
            )
        })
        .collect::<BTreeSet<_>>();
    let usage_keys = usage_rollups
        .iter()
        .map(|row| {
            (
                row.bucket_start_ms,
                row.scope_type.as_str(),
                row.scope_id.as_str(),
            )
        })
        .collect::<BTreeSet<_>>();
    let http_keys = http_status_rollups
        .iter()
        .map(|row| {
            (
                row.bucket_start_ms,
                row.scope_type.as_str(),
                row.scope_id.as_str(),
            )
        })
        .collect::<BTreeSet<_>>();
    if request_rollups.is_empty()
        || request_rollups.len() > 7
        || request_keys.len() != request_rollups.len()
        || usage_rollups.len() > request_rollups.len()
        || http_status_rollups.len() > request_rollups.len()
        || (!usage_keys.is_empty() && usage_keys != request_keys)
        || !http_keys.is_subset(&request_keys)
        || request_rollups.iter().any(|row| {
            row.label_request_record_id
                .is_some_and(|request_record_id| request_record_id != marker.request_record_id)
        })
        || marker.request_record_id <= 0
        || marker.ingested_at < 0
    {
        return Err(metric_integrity("invalid metrics ingest batch"));
    }
    let marker = marker.clone();
    let request_rollups = request_rollups.to_vec();
    let usage_rollups = usage_rollups.to_vec();
    let http_status_rollups = http_status_rollups.to_vec();
    let backend = database.backend();
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    use diesel_async::AsyncConnection;
                    conn.transaction(async move |conn| {
                        lock_metrics_ingest_gate!(conn, backend);
                        let inserted = diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(metric_ingested_request_record::table)
                                .values(MetricIngestedRequestRecordDb::to_db(&marker))
                                .on_conflict(metric_ingested_request_record::dsl::request_record_id)
                                .do_nothing(),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| metric_db_error("insert metrics ingest marker", error))?;
                        if inserted == 0 {
                            return Ok(false);
                        }
                        for delta in &request_rollups {
                            upsert_request_rollup!(conn, delta);
                        }
                        for delta in &usage_rollups {
                            upsert_usage_rollup!(conn, delta);
                        }
                        for delta in &http_status_rollups {
                            upsert_http_rollup!(conn, delta);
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
    start_time_ms: i64,
    end_time_ms: i64,
) -> DbResult<MetricsRepairDeleteSummary> {
    validate_complete_minute_range(start_time_ms, end_time_ms)?;
    let backend = database.backend();
    database
        .run_db(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    use diesel_async::AsyncConnection;
                    conn.transaction(async move |conn| {
                        lock_metrics_ingest_gate!(conn, backend);
                        let deleted_request_rollups = diesel_async::RunQueryDsl::execute(
                            diesel::delete(
                                metric_request_rollup_minute::table
                                    .filter(
                                        metric_request_rollup_minute::dsl::bucket_start_ms
                                            .ge(start_time_ms),
                                    )
                                    .filter(
                                        metric_request_rollup_minute::dsl::bucket_start_ms
                                            .lt(end_time_ms),
                                    ),
                            ),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| metric_db_error("delete metrics rollups", error))?;
                        let marker_ids = request_record::table
                            .filter(request_record::dsl::received_at.ge(start_time_ms))
                            .filter(request_record::dsl::received_at.lt(end_time_ms))
                            .select(request_record::dsl::record_id);
                        let deleted_ingest_markers = diesel_async::RunQueryDsl::execute(
                            diesel::delete(
                                metric_ingested_request_record::table.filter(
                                    metric_ingested_request_record::dsl::request_record_id
                                        .eq_any(marker_ids),
                                ),
                            ),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| metric_db_error("delete metrics ingest markers", error))?;
                        Ok(MetricsRepairDeleteSummary {
                            deleted_ingest_markers,
                            deleted_request_rollups,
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
                    diesel_async::RunQueryDsl::get_result::<i64>(
                        metric_ingested_request_record::table.count(),
                        &mut **conn,
                    )
                    .await
                    .map_err(|error| metric_db_error("count metrics ingest markers", error))
                })
            })
        })
        .await
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricsRepairDeleteSummary {
    pub deleted_ingest_markers: usize,
    pub deleted_request_rollups: usize,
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

fn validate_complete_minute_range(start_time_ms: i64, end_time_ms: i64) -> DbResult<()> {
    if start_time_ms < 0
        || start_time_ms >= end_time_ms
        || start_time_ms % METRIC_BUCKET_MS != 0
        || end_time_ms % METRIC_BUCKET_MS != 0
    {
        return Err(metric_integrity(
            "invalid complete-minute metrics repair range",
        ));
    }
    Ok(())
}

fn validate_request_delta(delta: &MetricRequestRollupMinute) -> DbResult<()> {
    let values = [
        delta.bucket_start_ms,
        delta.request_count,
        delta.success_count,
        delta.error_count,
        delta.cancelled_count,
        delta.time_to_first_response_body_sum_ms,
        delta.time_to_first_response_body_count,
        delta.ttft_sum_ms,
        delta.ttft_count,
        delta.total_latency_sum_ms,
        delta.total_latency_count,
        delta.created_at,
        delta.updated_at,
    ];
    let outcome_count = delta
        .success_count
        .checked_add(delta.error_count)
        .and_then(|value| value.checked_add(delta.cancelled_count));
    if values.into_iter().any(|value| value < 0)
        || delta.bucket_start_ms % METRIC_BUCKET_MS != 0
        || delta.request_count != 1
        || outcome_count != Some(1)
        || delta.time_to_first_response_body_count > 1
        || delta.ttft_count > 1
        || delta.total_latency_count > 1
        || delta.updated_at < delta.created_at
        || !matches!(
            delta.scope_type.as_str(),
            "GLOBAL"
                | "API_KEY"
                | "PROVIDER"
                | "MODEL"
                | "PROVIDER_API"
                | "PROVIDER_CREDENTIAL"
                | "PROVIDER_MODEL"
        )
    {
        return Err(metric_integrity("invalid request rollup delta"));
    }
    let global_shape = delta.scope_id == "global"
        && delta.scope_label.is_none()
        && delta.label_received_at.is_none()
        && delta.label_request_record_id.is_none();
    let historical_shape = delta.scope_id.len() <= 96
        && !delta.scope_id.is_empty()
        && delta
            .scope_label
            .as_ref()
            .is_some_and(|value| !value.is_empty() && value.len() <= 255)
        && delta.label_received_at.is_some_and(|value| value >= 0)
        && delta.label_request_record_id.is_some_and(|value| value > 0);
    if (delta.scope_type == "GLOBAL" && !global_shape)
        || (delta.scope_type != "GLOBAL" && !historical_shape)
    {
        return Err(metric_integrity("invalid request rollup label provenance"));
    }
    Ok(())
}

fn merge_request_delta(
    current: &mut MetricRequestRollupMinute,
    delta: &MetricRequestRollupMinute,
) -> DbResult<()> {
    macro_rules! add {
        ($field:ident) => {
            current.$field = checked_metric_add(current.$field, delta.$field, stringify!($field))?;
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
    let incoming_key = delta.label_received_at.zip(delta.label_request_record_id);
    let current_key = current
        .label_received_at
        .zip(current.label_request_record_id);
    if incoming_key > current_key {
        current.scope_label.clone_from(&delta.scope_label);
        current.label_received_at = delta.label_received_at;
        current.label_request_record_id = delta.label_request_record_id;
    }
    current.updated_at = current.updated_at.max(delta.updated_at);
    Ok(())
}

fn validate_usage_delta(delta: &MetricUsageRollupMinute) -> DbResult<()> {
    let pairs = usage_pairs(delta);
    if delta.bucket_start_ms < 0
        || delta.bucket_start_ms % METRIC_BUCKET_MS != 0
        || delta.usage_fact_count != 1
        || delta.usage_partial_count < 0
        || delta.usage_non_final_count < 0
        || delta.token_usage_gap_count < 0
        || delta.usage_partial_count > 1
        || delta.usage_non_final_count > 1
        || delta.token_usage_gap_count > 1
        || pairs
            .into_iter()
            .any(|(sum, count)| sum < 0 || !(0..=1).contains(&count) || (count == 0 && sum != 0))
    {
        return Err(metric_integrity("invalid usage rollup delta"));
    }
    Ok(())
}

fn merge_usage_delta(
    current: &mut MetricUsageRollupMinute,
    delta: &MetricUsageRollupMinute,
) -> DbResult<()> {
    macro_rules! add {
        ($field:ident) => {
            current.$field = checked_metric_add(current.$field, delta.$field, stringify!($field))?;
        };
    }
    add!(token_uncached_input_sum);
    add!(token_uncached_input_known_count);
    add!(token_cache_write_sum);
    add!(token_cache_write_known_count);
    add!(token_cache_read_sum);
    add!(token_cache_read_known_count);
    add!(token_output_sum);
    add!(token_output_known_count);
    add!(image_input_count_sum);
    add!(image_input_count_known_count);
    add!(image_output_count_sum);
    add!(image_output_count_known_count);
    add!(reasoning_output_tokens_sum);
    add!(reasoning_output_tokens_known_count);
    add!(image_input_tokens_sum);
    add!(image_input_tokens_known_count);
    add!(image_output_tokens_sum);
    add!(image_output_tokens_known_count);
    add!(usage_fact_count);
    add!(usage_partial_count);
    add!(usage_non_final_count);
    add!(token_usage_gap_count);
    Ok(())
}

fn usage_pairs(delta: &MetricUsageRollupMinute) -> [(i64, i64); 9] {
    [
        (
            delta.token_uncached_input_sum,
            delta.token_uncached_input_known_count,
        ),
        (
            delta.token_cache_write_sum,
            delta.token_cache_write_known_count,
        ),
        (
            delta.token_cache_read_sum,
            delta.token_cache_read_known_count,
        ),
        (delta.token_output_sum, delta.token_output_known_count),
        (
            delta.image_input_count_sum,
            delta.image_input_count_known_count,
        ),
        (
            delta.image_output_count_sum,
            delta.image_output_count_known_count,
        ),
        (
            delta.reasoning_output_tokens_sum,
            delta.reasoning_output_tokens_known_count,
        ),
        (
            delta.image_input_tokens_sum,
            delta.image_input_tokens_known_count,
        ),
        (
            delta.image_output_tokens_sum,
            delta.image_output_tokens_known_count,
        ),
    ]
}

fn validate_http_delta(delta: &MetricHttpStatusRollupMinute) -> DbResult<()> {
    if delta.bucket_start_ms < 0
        || delta.bucket_start_ms % METRIC_BUCKET_MS != 0
        || !(100..=599).contains(&delta.http_status)
        || delta.count != 1
    {
        return Err(metric_integrity("invalid HTTP status rollup delta"));
    }
    Ok(())
}

fn metric_integrity(message: impl Into<String>) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(message.into()))
}

fn metric_db_error(operation: &str, error: diesel::result::Error) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("Failed to {operation}: {error}")))
}

include!("reconciliation_queries.rs");

#[cfg(test)]
mod tests {
    use super::*;

    fn request_delta(label: &str, received_at: i64, request_id: i64) -> MetricRequestRollupMinute {
        MetricRequestRollupMinute {
            bucket_start_ms: 60_000,
            scope_type: "PROVIDER".into(),
            scope_id: "7".into(),
            scope_label: Some(label.into()),
            label_received_at: Some(received_at),
            label_request_record_id: Some(request_id),
            request_count: 1,
            success_count: 1,
            error_count: 0,
            cancelled_count: 0,
            time_to_first_response_body_sum_ms: 0,
            time_to_first_response_body_count: 0,
            ttft_sum_ms: 0,
            ttft_count: 0,
            total_latency_sum_ms: 3,
            total_latency_count: 1,
            created_at: 10,
            updated_at: 10,
        }
    }

    #[test]
    fn request_rollup_accepts_provider_api_scope_and_rejects_retired_source_scope() {
        let mut delta = request_delta("frozen-api", 90_000, 9);
        delta.scope_type = "PROVIDER_API".into();
        delta.scope_id = "7:OPENAI:chat_completions".into();
        assert!(validate_request_delta(&delta).is_ok());
        delta.scope_type = "SOURCE".into();
        assert!(validate_request_delta(&delta).is_err());
        delta.scope_type = "PROVIDER_API".into();
        delta.scope_id = "a".repeat(96);
        assert!(validate_request_delta(&delta).is_ok());
        delta.scope_id.push('a');
        assert!(validate_request_delta(&delta).is_err());
    }

    #[tokio::test]
    async fn retired_source_delta_rolls_back_marker_and_provider_api_retry_is_idempotent() {
        use crate::request_record::{RequestRecordRepository, success_record_fixture};
        let database = crate::TestDatabase::new_sqlite_default("metrics-api-scope.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        let request_id = "fbd3c9a0-b5cb-4375-b5e8-b44eddb8bc5c";
        RequestRecordRepository::insert(&database, &success_record_fixture(request_id, 90_000))
            .await
            .unwrap();
        let stored = RequestRecordRepository::get_by_request_id(&database, request_id)
            .await
            .unwrap();
        let marker = MetricIngestedRequestRecord {
            request_record_id: stored.record_id(),
            ingested_at: 90_100,
        };
        let mut delta = request_delta("frozen-api", 90_000, stored.record_id());
        delta.scope_type = "SOURCE".into();
        delta.scope_id = "201:OPENAI:chat_completions".into();
        assert!(
            ingest_metric_rollups(&database, &marker, &[delta.clone()], &[], &[])
                .await
                .is_err()
        );
        assert_eq!(
            count_ingested_request_record_markers(&database)
                .await
                .unwrap(),
            0,
            "invalid scope must not leave a deduplication marker blocking repair"
        );
        delta.scope_type = "PROVIDER_API".into();
        assert!(
            ingest_metric_rollups(&database, &marker, &[delta.clone()], &[], &[])
                .await
                .unwrap()
        );
        assert!(
            !ingest_metric_rollups(&database, &marker, &[delta], &[], &[])
                .await
                .unwrap()
        );
        assert_eq!(
            count_ingested_request_record_markers(&database)
                .await
                .unwrap(),
            1
        );
        #[derive(diesel::QueryableByName)]
        struct Counts {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            request_count: i64,
        }
        let request_count = database.runtime().run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<Counts>(
                        diesel::sql_query("SELECT request_count FROM metric_request_rollup_minute WHERE scope_type='PROVIDER_API' AND scope_id='201:OPENAI:chat_completions'"),
                        &mut **conn,
                    ).await.map(|row| row.request_count).map_err(PersistenceError::from)
                })
            })
        }).await.unwrap();
        assert_eq!(request_count, 1, "duplicate ingest never doubles a request");
    }

    #[test]
    fn out_of_order_request_delta_keeps_last_request_label() {
        let mut current = request_delta("new", 90_000, 9);
        merge_request_delta(&mut current, &request_delta("old", 80_000, 8)).unwrap();
        assert_eq!(current.scope_label.as_deref(), Some("new"));
        assert_eq!(current.request_count, 2);

        merge_request_delta(&mut current, &request_delta("tie-winner", 90_000, 10)).unwrap();
        assert_eq!(current.scope_label.as_deref(), Some("tie-winner"));
        assert_eq!(current.request_count, 3);
    }

    #[test]
    fn overflow_is_detected_before_database_update() {
        let mut current = request_delta("new", 90_000, 9);
        current.request_count = i64::MAX;
        assert!(merge_request_delta(&mut current, &request_delta("next", 90_001, 10)).is_err());
    }
}
