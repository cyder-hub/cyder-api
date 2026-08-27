use chrono::Utc;

use crate::{
    database::{
        metrics::{count_ingested_request_record_markers, ingest_metric_rollups},
        request_record::{RequestRecordRepository, RequestRecordRow},
        usage_fact::UsageFactRepository,
    },
    service::request_evidence::{
        RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
    },
};

use super::{
    MetricsError, MetricsService,
    rollup::build_rollup_deltas,
    types::{MetricsIngestOutcome, MetricsIngestStatus},
};

impl MetricsService {
    pub async fn ingest_status(&self) -> Result<MetricsIngestStatus, MetricsError> {
        let generated_at = Utc::now().timestamp_millis();
        Ok(MetricsIngestStatus {
            ingested_request_record_count: count_ingested_request_record_markers(&self.database)
                .await?,
            pending_reconciliation_count: None,
            generated_at,
        })
    }

    pub async fn record_request_record(
        &self,
        request_record: &RequestRecordRow,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        if !self.config.enabled {
            return Ok(MetricsIngestOutcome {
                request_record_id: request_record.internal_record_id(),
                ingested: false,
                skipped_existing: false,
                ..Default::default()
            });
        }

        let now_ms = Utc::now().timestamp_millis();
        let marker = crate::database::metrics::MetricIngestedRequestRecord {
            request_record_id: request_record.internal_record_id(),
            received_at: request_record.received_at,
            completed_at: request_record.completed_at,
            ingested_at: now_ms,
        };
        let usage_fact = UsageFactRepository::load_for_request_record(
            &self.database,
            request_record.internal_record_id(),
        )
        .await?;
        let deltas = build_rollup_deltas(
            request_record,
            usage_fact.as_ref(),
            self.config.rollup_bucket_seconds,
            now_ms,
        );
        if !ingest_metric_rollups(
            &self.database,
            &marker,
            &deltas.request_rollups,
            &deltas.http_status_rollups,
        )
        .await?
        {
            return Ok(MetricsIngestOutcome {
                request_record_id: request_record.internal_record_id(),
                ingested: false,
                skipped_existing: true,
                ..Default::default()
            });
        }

        Ok(MetricsIngestOutcome {
            request_record_id: request_record.internal_record_id(),
            ingested: true,
            skipped_existing: false,
            request_rollup_deltas: deltas.request_rollups.len(),
            http_status_deltas: deltas.http_status_rollups.len(),
        })
    }

    pub async fn ingest_request_record_id(
        &self,
        request_record_id: i64,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        let request_record = RequestRecordRepository::get_by_record_id_for_metrics(
            &self.database,
            request_record_id,
        )
        .await?;
        self.record_request_record(&request_record).await
    }
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for MetricsService {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        match self
            .ingest_request_record_id(context.request_record_id)
            .await
        {
            Ok(outcome) => {
                crate::debug_event!(
                    "metrics.request_record_ingest_completed",
                    request_id = &context.request_id,
                    request_record_id = context.request_record_id,
                    ingested = outcome.ingested,
                    skipped_existing = outcome.skipped_existing,
                    request_rollup_deltas = outcome.request_rollup_deltas,
                    http_status_deltas = outcome.http_status_deltas,
                );
                Ok(())
            }
            Err(error) => {
                crate::warn_event!(
                    "metrics.request_record_ingest_failed",
                    request_id = &context.request_id,
                    request_record_id = context.request_record_id,
                    reason = "storage",
                    error = format!("{error:?}"),
                );
                Err(RequestRecordPersistedSinkError::IngestFailed)
            }
        }
    }
}
