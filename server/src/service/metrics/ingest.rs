use chrono::Utc;

use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
use cyder_database::{
    metrics::{count_ingested_request_record_markers, ingest_metric_rollups},
    request_record::{RequestRecordRepository, RequestRecordRow},
    usage_fact::UsageFactRepository,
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
            repair_in_progress: self.repair_in_progress(),
        })
    }

    pub async fn record_request_record(
        &self,
        request_record: &RequestRecordRow,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        let _operation = self.operation_gate.lock().await;
        self.record_request_record_locked(request_record).await
    }

    pub(super) async fn record_request_record_locked(
        &self,
        request_record: &RequestRecordRow,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        if !self.config.enabled {
            return Ok(MetricsIngestOutcome {
                request_record_id: request_record.record_id(),
                ingested: false,
                skipped_existing: false,
                ..Default::default()
            });
        }

        let usage_fact = UsageFactRepository::load_for_request_record(
            &self.database,
            request_record.record_id(),
        )
        .await?;
        self.record_request_record_with_usage_locked(request_record, usage_fact.as_ref())
            .await
    }

    async fn record_request_record_with_usage_locked(
        &self,
        request_record: &RequestRecordRow,
        usage_fact: Option<&cyder_domain::usage::UsageFact>,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        if !self.config.enabled {
            return Ok(MetricsIngestOutcome {
                request_record_id: request_record.record_id(),
                ingested: false,
                skipped_existing: false,
                ..Default::default()
            });
        }

        let now_ms = Utc::now().timestamp_millis();
        let marker = cyder_database::metrics::MetricIngestedRequestRecord {
            request_record_id: request_record.record_id(),
            ingested_at: now_ms,
        };
        let deltas = build_rollup_deltas(request_record, usage_fact, now_ms)?;
        if !ingest_metric_rollups(
            &self.database,
            &marker,
            &deltas.request_rollups,
            &deltas.usage_rollups,
            &deltas.http_status_rollups,
        )
        .await?
        {
            return Ok(MetricsIngestOutcome {
                request_record_id: request_record.record_id(),
                ingested: false,
                skipped_existing: true,
                ..Default::default()
            });
        }

        Ok(MetricsIngestOutcome {
            request_record_id: request_record.record_id(),
            ingested: true,
            skipped_existing: false,
            request_rollup_deltas: deltas.request_rollups.len(),
            usage_rollup_deltas: deltas.usage_rollups.len(),
            http_status_deltas: deltas.http_status_rollups.len(),
        })
    }

    pub async fn ingest_request_record_id(
        &self,
        request_record_id: i64,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        let _operation = self.operation_gate.lock().await;
        self.ingest_request_record_id_locked(request_record_id)
            .await
    }

    pub(super) async fn ingest_request_record_id_locked(
        &self,
        request_record_id: i64,
    ) -> Result<MetricsIngestOutcome, MetricsError> {
        let request_record = RequestRecordRepository::get_by_record_id_for_metrics(
            &self.database,
            request_record_id,
        )
        .await?;
        self.record_request_record_locked(&request_record).await
    }

    pub(super) async fn ingest_request_record_ids_locked(
        &self,
        request_record_ids: &[i64],
    ) -> Vec<Result<MetricsIngestOutcome, MetricsError>> {
        let records =
            match RequestRecordRepository::load_by_record_ids(&self.database, request_record_ids)
                .await
            {
                Ok(records) if records.len() == request_record_ids.len() => records,
                Ok(_) | Err(_) => {
                    return self
                        .ingest_request_record_ids_individually_locked(request_record_ids)
                        .await;
                }
            };
        let usage_facts =
            match UsageFactRepository::load_for_request_records(&self.database, request_record_ids)
                .await
            {
                Ok(usage_facts) => usage_facts,
                Err(_) => {
                    return self
                        .ingest_request_record_ids_individually_locked(request_record_ids)
                        .await;
                }
            };

        let mut outcomes = Vec::with_capacity(request_record_ids.len());
        for request_record_id in request_record_ids {
            let request_record = records
                .get(request_record_id)
                .expect("complete batch was checked above");
            outcomes.push(
                self.record_request_record_with_usage_locked(
                    request_record,
                    usage_facts.get(request_record_id),
                )
                .await,
            );
        }
        outcomes
    }

    async fn ingest_request_record_ids_individually_locked(
        &self,
        request_record_ids: &[i64],
    ) -> Vec<Result<MetricsIngestOutcome, MetricsError>> {
        let mut outcomes = Vec::with_capacity(request_record_ids.len());
        for request_record_id in request_record_ids {
            outcomes.push(
                self.ingest_request_record_id_locked(*request_record_id)
                    .await,
            );
        }
        outcomes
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
                    usage_rollup_deltas = outcome.usage_rollup_deltas,
                    http_status_deltas = outcome.http_status_deltas,
                );
                Ok(())
            }
            Err(_error) => {
                crate::warn_event!(
                    "metrics.request_record_ingest_failed",
                    request_id = &context.request_id,
                    request_record_id = context.request_record_id,
                    reason = "storage",
                );
                Err(RequestRecordPersistedSinkError::IngestFailed)
            }
        }
    }
}
