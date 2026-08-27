use chrono::Utc;

use crate::database::metrics::{
    count_uningested_request_records_in_range, delete_metrics_data_in_range,
    list_request_record_ids_in_range_after, list_uningested_request_record_ids,
};

use super::{
    MetricsError, MetricsService,
    types::{
        MetricsReconciliationParams, MetricsReconciliationSummary, MetricsRepairParams,
        MetricsRepairSummary, MetricsWorkerTickResult,
    },
};

impl MetricsService {
    pub async fn tick_reconciliation_worker(&self) -> MetricsWorkerTickResult {
        if !self.config.enabled {
            return MetricsWorkerTickResult::default();
        }

        let now_ms = Utc::now().timestamp_millis();
        self.tick_reconciliation_worker_at(now_ms).await
    }

    pub(crate) async fn tick_reconciliation_worker_at(
        &self,
        now_ms: i64,
    ) -> MetricsWorkerTickResult {
        if !self.config.enabled {
            return MetricsWorkerTickResult::default();
        }

        let safety_lag_ms =
            (self.config.reconciliation_worker_safety_lag_seconds as i64).saturating_mul(1_000);
        let recent_window_ms = (self
            .config
            .reconciliation_worker_recent_window_seconds
            .max(1) as i64)
            .saturating_mul(1_000);
        let end_time = now_ms.saturating_sub(safety_lag_ms);
        let start_time = end_time.saturating_sub(recent_window_ms);
        if start_time >= end_time {
            return MetricsWorkerTickResult::default();
        }

        match self
            .reconcile_request_records(MetricsReconciliationParams {
                start_time,
                end_time,
                limit: self.config.reconciliation_batch_size.max(1),
                dry_run: false,
            })
            .await
        {
            Ok(summary) => MetricsWorkerTickResult {
                processed: summary.ingested as u64,
                skipped: summary.skipped as u64,
                failed: summary.failed as u64,
            },
            Err(err) => {
                crate::error_event!(
                    "metrics.reconciliation_worker_failed",
                    start_time_ms = start_time,
                    end_time_ms = end_time,
                    error = format!("{err:?}")
                );
                MetricsWorkerTickResult {
                    failed: 1,
                    ..MetricsWorkerTickResult::default()
                }
            }
        }
    }

    pub async fn reconcile_request_records(
        &self,
        params: MetricsReconciliationParams,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        if params.start_time >= params.end_time {
            return Err(MetricsError::InvalidInput(Some(
                "start_time must be before end_time".to_string(),
            )));
        }
        if params.limit == 0 || params.limit > self.config.reconciliation_batch_size.max(1) {
            return Err(MetricsError::InvalidInput(Some(format!(
                "limit must be between 1 and {}",
                self.config.reconciliation_batch_size.max(1)
            ))));
        }

        let rows = list_uningested_request_record_ids(
            &self.database,
            params.start_time,
            params.end_time,
            params.limit as i64,
        )
        .await?;
        let mut summary = MetricsReconciliationSummary {
            scanned: rows.len(),
            oldest_uningested: rows.first().map(|row| row.received_at),
            newest_uningested: rows.last().map(|row| row.received_at),
            ..Default::default()
        };

        if params.dry_run {
            summary.skipped = rows.len();
            return Ok(summary);
        }

        for row in rows {
            match self.ingest_request_record_id(row.record_id).await {
                Ok(outcome) if outcome.ingested => summary.ingested += 1,
                Ok(_) => summary.skipped += 1,
                Err(err) => {
                    summary.failed += 1;
                    summary.errors.push(format!("{err:?}"));
                }
            }
        }

        Ok(summary)
    }

    pub async fn repair_request_records(
        &self,
        params: MetricsRepairParams,
    ) -> Result<MetricsRepairSummary, MetricsError> {
        if params.start_time >= params.end_time {
            return Err(MetricsError::InvalidInput(Some(
                "start_time must be before end_time".to_string(),
            )));
        }
        if params.limit == 0 || params.limit > self.config.reconciliation_batch_size.max(1) {
            return Err(MetricsError::InvalidInput(Some(format!(
                "limit must be between 1 and {}",
                self.config.reconciliation_batch_size.max(1)
            ))));
        }

        let bucket_start = align_bucket_start(params.start_time, self.config.rollup_bucket_seconds);
        let bucket_end = align_bucket_end(params.end_time, self.config.rollup_bucket_seconds);

        if params.dry_run {
            let reconciliation = self
                .reingest_request_records_in_range(bucket_start, bucket_end, params.limit, true)
                .await?;
            return Ok(MetricsRepairSummary {
                requested_start_time: params.start_time,
                requested_end_time: params.end_time,
                expanded_ingest_start_time: bucket_start,
                expanded_ingest_end_time: bucket_end,
                reconciliation,
                ..Default::default()
            });
        }

        let deleted = delete_metrics_data_in_range(
            &self.database,
            bucket_start,
            bucket_end,
            bucket_start,
            bucket_end,
        )
        .await?;
        let reconciliation = self
            .reingest_request_records_in_range(bucket_start, bucket_end, params.limit, false)
            .await?;

        Ok(MetricsRepairSummary {
            requested_start_time: params.start_time,
            requested_end_time: params.end_time,
            expanded_ingest_start_time: bucket_start,
            expanded_ingest_end_time: bucket_end,
            deleted_ingest_markers: deleted.deleted_ingest_markers,
            deleted_request_rollups: deleted.deleted_request_rollups,
            deleted_http_status_rollups: deleted.deleted_http_status_rollups,
            reconciliation,
        })
    }

    pub async fn count_pending_reconciliation(
        &self,
        start_time: i64,
        end_time: i64,
    ) -> Result<i64, MetricsError> {
        Ok(count_uningested_request_records_in_range(&self.database, start_time, end_time).await?)
    }

    async fn reingest_request_records_in_range(
        &self,
        start_time: i64,
        end_time: i64,
        limit: usize,
        dry_run: bool,
    ) -> Result<MetricsReconciliationSummary, MetricsError> {
        let mut summary = MetricsReconciliationSummary::default();
        let mut cursor_received_at = start_time;
        let mut cursor_id = i64::MIN;

        loop {
            let rows = list_request_record_ids_in_range_after(
                &self.database,
                start_time,
                end_time,
                cursor_received_at,
                cursor_id,
                limit as i64,
            )
            .await?;
            let batch_len = rows.len();
            if batch_len == 0 {
                break;
            }

            summary.scanned += batch_len;
            if summary.oldest_uningested.is_none() {
                summary.oldest_uningested = rows.first().map(|row| row.received_at);
            }
            summary.newest_uningested = rows.last().map(|row| row.received_at);

            if dry_run {
                summary.skipped += batch_len;
            } else {
                for row in &rows {
                    match self.ingest_request_record_id(row.record_id).await {
                        Ok(outcome) if outcome.ingested => summary.ingested += 1,
                        Ok(_) => summary.skipped += 1,
                        Err(err) => {
                            summary.failed += 1;
                            summary.errors.push(format!("{err:?}"));
                        }
                    }
                }
            }

            let Some(last) = rows.last() else {
                break;
            };
            cursor_received_at = last.received_at;
            cursor_id = last.record_id;

            if batch_len < limit {
                break;
            }
        }

        Ok(summary)
    }
}

fn align_bucket_start(timestamp_ms: i64, bucket_seconds: u64) -> i64 {
    let bucket_ms = (bucket_seconds.max(1) as i64).saturating_mul(1_000);
    timestamp_ms.div_euclid(bucket_ms) * bucket_ms
}

fn align_bucket_end(timestamp_ms: i64, bucket_seconds: u64) -> i64 {
    let bucket_ms = (bucket_seconds.max(1) as i64).saturating_mul(1_000);
    let last_inclusive = timestamp_ms.saturating_sub(1);
    last_inclusive.div_euclid(bucket_ms) * bucket_ms + bucket_ms
}

#[cfg(test)]
mod tests;
