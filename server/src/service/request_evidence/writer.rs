use std::{
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::sync::{mpsc, oneshot};

use crate::{
    database::{request_record::RequestRecordRepository, runtime::DatabaseRuntime},
    service::request_evidence::RequestRecord,
};

const EVIDENCE_WRITER_QUEUE_CAPACITY: usize = 100;

#[async_trait::async_trait]
pub(crate) trait RequestRecordPersistedSink: Send + Sync {
    async fn on_request_record_persisted(&self, context: RequestRecordPersistedContext);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordPersistedContext {
    pub(crate) request_record_id: i64,
    pub(crate) request_id: String,
    #[cfg(test)]
    pub(crate) final_error_stage: Option<crate::schema::enum_def::ExecutionStage>,
    #[cfg(test)]
    pub(crate) response_visibility: crate::schema::enum_def::ResponseVisibility,
}

enum EvidenceCommand {
    Record(RequestRecord),
    Flush(oneshot::Sender<()>),
}

#[derive(Debug, Clone)]
struct EvidenceWriterMetrics {
    enqueued: Arc<AtomicU64>,
    processed: Arc<AtomicU64>,
    pending: Arc<AtomicU64>,
    in_flight: Arc<AtomicU64>,
    enqueue_failures: Arc<AtomicU64>,
    db_failures: Arc<AtomicU64>,
}

impl EvidenceWriterMetrics {
    fn new() -> Self {
        Self {
            enqueued: Arc::new(AtomicU64::new(0)),
            processed: Arc::new(AtomicU64::new(0)),
            pending: Arc::new(AtomicU64::new(0)),
            in_flight: Arc::new(AtomicU64::new(0)),
            enqueue_failures: Arc::new(AtomicU64::new(0)),
            db_failures: Arc::new(AtomicU64::new(0)),
        }
    }
}

fn decrement(counter: &AtomicU64) {
    let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        value.checked_sub(1)
    });
}

/// Best-effort, non-blocking ingress for immutable terminal RequestRecords.
///
/// R4.1 intentionally does not add persistence retries or a durable envelope.
/// Accepted commands are drained during graceful shutdown; a full/closed queue
/// drops the evidence without changing the already determined proxy response.
pub(crate) struct EvidenceWriter {
    sender: Mutex<Option<mpsc::Sender<EvidenceCommand>>>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    drain_overdue_after: Duration,
    metrics: EvidenceWriterMetrics,
    persisted_sink: Arc<RwLock<Option<Arc<dyn RequestRecordPersistedSink>>>>,
}

impl EvidenceWriter {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        let (sender, mut receiver) =
            mpsc::channel::<EvidenceCommand>(EVIDENCE_WRITER_QUEUE_CAPACITY);
        let metrics = EvidenceWriterMetrics::new();
        let worker_metrics = metrics.clone();
        let sink = Arc::new(RwLock::new(None));
        let worker_sink = Arc::clone(&sink);
        let drain_overdue_after = database.operation_deadline();
        let worker = tokio::spawn(async move {
            while let Some(command) = receiver.recv().await {
                match command {
                    EvidenceCommand::Record(record) => {
                        decrement(&worker_metrics.pending);
                        worker_metrics.in_flight.fetch_add(1, Ordering::Relaxed);
                        process_record(&database, record, &worker_metrics, &worker_sink).await;
                        decrement(&worker_metrics.in_flight);
                        worker_metrics.processed.fetch_add(1, Ordering::Relaxed);
                    }
                    EvidenceCommand::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        Self {
            sender: Mutex::new(Some(sender)),
            worker: Mutex::new(Some(worker)),
            drain_overdue_after,
            metrics,
            persisted_sink: sink,
        }
    }

    pub(crate) fn set_persisted_sink(&self, sink: Arc<dyn RequestRecordPersistedSink>) {
        if let Ok(mut guard) = self.persisted_sink.write() {
            *guard = Some(sink);
        }
    }

    /// Returns whether the frozen record was accepted by the in-memory worker.
    pub(crate) fn submit(&self, record: RequestRecord) -> bool {
        let request_id = record.request_id.as_str().to_string();
        let sender = self
            .sender
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned());
        let Some(sender) = sender else {
            self.record_enqueue_failure(&request_id, "closed");
            return false;
        };

        self.metrics.pending.fetch_add(1, Ordering::Relaxed);
        match sender.try_send(EvidenceCommand::Record(record)) {
            Ok(()) => {
                self.metrics.enqueued.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                decrement(&self.metrics.pending);
                self.record_enqueue_failure(&request_id, "full");
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                decrement(&self.metrics.pending);
                self.record_enqueue_failure(&request_id, "closed");
                false
            }
        }
    }

    fn record_enqueue_failure(&self, request_id: &str, reason: &'static str) {
        self.metrics
            .enqueue_failures
            .fetch_add(1, Ordering::Relaxed);
        crate::warn_event!(
            "persistence.request_record_enqueue_failed",
            request_id = request_id,
            reason = reason,
        );
    }

    pub(crate) async fn flush(&self) {
        let (done, receiver) = oneshot::channel();
        let sender = self
            .sender
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned());
        if let Some(sender) = sender
            && sender.send(EvidenceCommand::Flush(done)).await.is_ok()
        {
            let _ = receiver.await;
        }
    }

    pub(crate) async fn close_and_drain(&self) {
        let sender = self.sender.lock().ok().and_then(|mut guard| guard.take());
        drop(sender);
        let worker = self.worker.lock().ok().and_then(|mut guard| guard.take());
        let Some(mut worker) = worker else {
            return;
        };
        let overdue = tokio::time::sleep(self.drain_overdue_after);
        tokio::pin!(overdue);
        let result = tokio::select! {
            result = &mut worker => result,
            () = &mut overdue => {
                crate::warn_event!(
                    "persistence.request_record_drain_overdue",
                    pending = self.metrics.pending.load(Ordering::Relaxed),
                    in_flight = self.metrics.in_flight.load(Ordering::Relaxed),
                    operation_deadline_ms = self.drain_overdue_after.as_millis(),
                );
                worker.await
            }
        };
        if let Err(error) = result {
            crate::error_event!(
                "persistence.request_record_worker_join_failed",
                error = error.to_string(),
            );
        }
    }
}

async fn process_record(
    database: &DatabaseRuntime,
    record: RequestRecord,
    metrics: &EvidenceWriterMetrics,
    sink: &Arc<RwLock<Option<Arc<dyn RequestRecordPersistedSink>>>>,
) {
    let request_id = record.request_id.as_str().to_string();
    match RequestRecordRepository::insert(database, &record).await {
        Ok(row) => {
            crate::debug_event!(
                "persistence.request_record_inserted",
                request_id = &request_id,
            );
            let persisted_sink = sink.read().ok().and_then(|guard| guard.clone());
            if let Some(persisted_sink) = persisted_sink {
                persisted_sink
                    .on_request_record_persisted(RequestRecordPersistedContext {
                        request_record_id: row.internal_record_id(),
                        request_id,
                        #[cfg(test)]
                        final_error_stage: (row.status
                            != crate::schema::enum_def::RequestRecordStatus::Success)
                            .then_some(row.terminal_stage),
                        #[cfg(test)]
                        response_visibility: row.visibility,
                    })
                    .await;
            }
        }
        Err(error) => {
            metrics.db_failures.fetch_add(1, Ordering::Relaxed);
            crate::error_event!(
                "persistence.request_record_insert_failed",
                request_id = &request_id,
                error = format!("{error:?}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::DatabaseIoConfig,
        cost::{COST_SNAPSHOT_SCHEMA_VERSION_V1, CostSnapshot},
        database::{TestDatabase, error::PersistenceError, runtime::DatabaseWorkload},
        schema::enum_def::{
            DownstreamProtocol, ModelKind, RequestOperation, RequestStreamMode, ResponseVisibility,
            UpstreamProfileType, UpstreamProtocol,
        },
        service::{
            request_evidence::{
                ApiKeySnapshot, CostSummary, ModelSnapshot, ProviderSnapshot, RequestRecordId,
                RequestRecordInput, RequestTiming, RequestTimingInput, SourceSnapshot,
                TargetSnapshot, TerminalOutcome, UpstreamSnapshot, normalize_url,
            },
            source_selector::SourceSelectionReason,
        },
    };
    use tokio::sync::{Mutex as TokioMutex, Notify};

    fn record(request_id: &str) -> RequestRecord {
        record_with_cost(request_id, None)
    }

    fn record_with_cost(request_id: &str, cost_summary: Option<CostSummary>) -> RequestRecord {
        RequestRecord::try_new(RequestRecordInput {
            request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: 1,
                name: "test key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: None,
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "POST".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
            requested_model_name: Some("model".to_string()),
            base_requested_model_name: Some("model".to_string()),
            resolved_patch_suffix: None,
            target: Some(TargetSnapshot {
                provider: ProviderSnapshot {
                    id: 2,
                    provider_key: "provider".to_string(),
                    name: "Provider".to_string(),
                },
                model: ModelSnapshot {
                    id: 3,
                    name: "model".to_string(),
                    real_model_name: "upstream-model".to_string(),
                    model_kind: ModelKind::Chat,
                },
                source: Some(SourceSnapshot {
                    id: 4,
                    profile_type: UpstreamProfileType::Openai,
                    base_url: normalize_url("https://example.com/v1"),
                    upstream_protocol: UpstreamProtocol::Openai,
                    selection_reason: SourceSelectionReason::ProtocolMatch,
                    provider_key: None,
                }),
            }),
            upstream: Some(UpstreamSnapshot {
                method: Some("POST".to_string()),
                request_url: normalize_url("https://example.com/v1/chat/completions"),
                http_status: Some(200),
            }),
            outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
            timing: RequestTiming::try_new(RequestTimingInput {
                received_at: 1_700_000_000_000,
                total_duration_ms: 10,
                upstream_request_sent_after_ms: Some(1),
                upstream_response_headers_after_ms: Some(2),
                upstream_first_body_chunk_after_ms: Some(3),
                first_response_body_after_ms: Some(4),
                first_token_after_ms: None,
                max_upstream_response_idle_ms: Some(1),
            })
            .expect("timing should be valid"),
            usage_summary: None,
            cost_summary,
        })
        .expect("record should be valid")
    }

    #[derive(Default)]
    struct CapturingSink(TokioMutex<Vec<RequestRecordPersistedContext>>);

    #[async_trait::async_trait]
    impl RequestRecordPersistedSink for CapturingSink {
        async fn on_request_record_persisted(&self, context: RequestRecordPersistedContext) {
            self.0.lock().await.push(context);
        }
    }

    #[tokio::test]
    async fn writer_inserts_once_flushes_and_notifies_only_after_commit() {
        let database = TestDatabase::new_sqlite_default("evidence-writer.sqlite").await;
        let sink = Arc::new(CapturingSink::default());
        let writer = EvidenceWriter::new(database.runtime());
        writer.set_persisted_sink(sink.clone());

        assert!(writer.submit(record("2f1cc9e5-12f7-45eb-a020-71a0b742fef2")));
        writer.flush().await;
        let events = sink.0.lock().await.clone();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].request_id, "2f1cc9e5-12f7-45eb-a020-71a0b742fef2");
        assert!(events[0].request_record_id > 0);

        assert!(writer.submit(record("2f1cc9e5-12f7-45eb-a020-71a0b742fef2")));
        writer.close_and_drain().await;
        assert_eq!(sink.0.lock().await.len(), 1);
        assert_eq!(writer.metrics.processed.load(Ordering::Acquire), 2);
        assert_eq!(writer.metrics.db_failures.load(Ordering::Acquire), 1);
        assert!(!writer.submit(record("3f1cc9e5-12f7-45eb-a020-71a0b742fef3")));
        assert_eq!(writer.metrics.enqueue_failures.load(Ordering::Acquire), 1);
    }

    #[tokio::test]
    async fn writer_drains_database_failure_without_retry_or_response_channel() {
        let database = TestDatabase::new_sqlite_default("evidence-writer-db-failure.sqlite").await;
        let runtime = database.runtime();
        let writer = EvidenceWriter::new(Arc::clone(&runtime));
        runtime.close_and_drain().await;

        assert!(writer.submit(record("4f1cc9e5-12f7-45eb-a020-71a0b742fef4")));
        writer.close_and_drain().await;
        assert_eq!(writer.metrics.processed.load(Ordering::Acquire), 1);
        assert_eq!(writer.metrics.db_failures.load(Ordering::Acquire), 1);
        assert_eq!(writer.metrics.pending.load(Ordering::Acquire), 0);
        assert_eq!(writer.metrics.in_flight.load(Ordering::Acquire), 0);
    }

    #[tokio::test]
    async fn writer_rejects_a_full_queue_without_waiting_for_database_capacity() {
        let database = TestDatabase::new_sqlite(
            "evidence-writer-full.sqlite",
            1,
            DatabaseIoConfig {
                max_waiters: 1,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 3,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let runtime = database.runtime();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let holder = {
            let runtime = Arc::clone(&runtime);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            tokio::spawn(async move {
                runtime
                    .run(DatabaseWorkload::Foreground, move |_connection| {
                        Box::pin(async move {
                            started.notify_one();
                            release.notified().await;
                            Ok::<(), PersistenceError>(())
                        })
                    })
                    .await
            })
        };
        started.notified().await;

        let writer = EvidenceWriter::new(Arc::clone(&runtime));
        assert!(writer.submit(record("70000000-0000-4000-8000-000000000000")));
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if writer.metrics.in_flight.load(Ordering::Acquire) == 1
                    && runtime.snapshot().waiting == 1
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("first record should wait behind the occupied database");

        for index in 1..=EVIDENCE_WRITER_QUEUE_CAPACITY {
            let request_id = format!("70000000-0000-4000-8000-{index:012x}");
            assert!(writer.submit(record(&request_id)));
        }
        assert!(!writer.submit(record("70000000-0000-4000-8000-000000000065")));
        assert_eq!(writer.metrics.enqueue_failures.load(Ordering::Acquire), 1);

        release.notify_one();
        holder
            .await
            .expect("database holder should join")
            .expect("database holder should complete");
        writer.close_and_drain().await;
        assert_eq!(writer.metrics.enqueued.load(Ordering::Acquire), 101);
        assert_eq!(writer.metrics.processed.load(Ordering::Acquire), 101);
        assert_eq!(writer.metrics.db_failures.load(Ordering::Acquire), 0);
        assert_eq!(writer.metrics.pending.load(Ordering::Acquire), 0);
        assert_eq!(writer.metrics.in_flight.load(Ordering::Acquire), 0);
    }

    #[tokio::test]
    async fn writer_freezes_cost_catalog_first_used_in_the_record_transaction() {
        let database = TestDatabase::new_sqlite_default("evidence-writer-cost.sqlite").await;
        database
            .execute_sqlite_batch(
                "INSERT INTO cost_catalogs (id, name, created_at, updated_at)
                 VALUES (901, 'writer catalog', 1, 1);
                 INSERT INTO cost_catalog_versions (
                    id, catalog_id, version, currency, effective_from,
                    is_enabled, created_at, updated_at, is_archived
                 ) VALUES (902, 901, 'v1', 'USD', 1, 1, 1, 1, 0);",
            )
            .await
            .expect("cost catalog fixture should insert");
        let record = record_with_cost(
            "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
            Some(CostSummary {
                estimated_cost_nanos: 25,
                estimated_cost_currency: "USD".to_string(),
                cost_catalog_id: 901,
                cost_catalog_version_id: 902,
                snapshot: CostSnapshot {
                    schema_version: COST_SNAPSHOT_SCHEMA_VERSION_V1,
                    cost_catalog_id: 901,
                    cost_catalog_version_id: 902,
                    total_cost_nanos: 25,
                    currency: "USD".to_string(),
                    detail_lines: Vec::new(),
                    unmatched_items: Vec::new(),
                    warnings: Vec::new(),
                },
            }),
        );
        let writer = EvidenceWriter::new(database.runtime());
        assert!(writer.submit(record));
        writer.flush().await;

        let version = crate::database::cost::CostCatalogVersion::get_by_id(&database, 902)
            .await
            .expect("cost catalog version should query");
        assert_eq!(version.first_used_at, Some(1_700_000_000_000));
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn writer_rolls_back_record_when_cost_first_used_update_fails() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-cost-rollback.sqlite").await;
        database
            .execute_sqlite_batch(
                "INSERT INTO cost_catalogs (id, name, created_at, updated_at)
                 VALUES (911, 'rollback catalog', 1, 1);
                 INSERT INTO cost_catalog_versions (
                    id, catalog_id, version, currency, effective_from,
                    is_enabled, created_at, updated_at, is_archived
                 ) VALUES (912, 911, 'v1', 'USD', 1, 1, 1, 1, 0);
                 CREATE TRIGGER reject_cost_first_used
                 BEFORE UPDATE ON cost_catalog_versions
                 BEGIN
                    SELECT RAISE(ABORT, 'forced cost freeze failure');
                 END;",
            )
            .await
            .expect("cost rollback fixture should insert");
        let record = record_with_cost(
            "5f1cc9e5-12f7-45eb-a020-71a0b742fef6",
            Some(CostSummary {
                estimated_cost_nanos: 25,
                estimated_cost_currency: "USD".to_string(),
                cost_catalog_id: 911,
                cost_catalog_version_id: 912,
                snapshot: CostSnapshot {
                    schema_version: COST_SNAPSHOT_SCHEMA_VERSION_V1,
                    cost_catalog_id: 911,
                    cost_catalog_version_id: 912,
                    total_cost_nanos: 25,
                    currency: "USD".to_string(),
                    detail_lines: Vec::new(),
                    unmatched_items: Vec::new(),
                    warnings: Vec::new(),
                },
            }),
        );
        let writer = EvidenceWriter::new(database.runtime());
        assert!(writer.submit(record));
        writer.flush().await;

        assert!(
            RequestRecordRepository::get_by_request_id(
                &database,
                "5f1cc9e5-12f7-45eb-a020-71a0b742fef6",
            )
            .await
            .is_err(),
            "the RequestRecord insert must roll back with the cost update"
        );
        assert_eq!(writer.metrics.db_failures.load(Ordering::Acquire), 1);
        let version = crate::database::cost::CostCatalogVersion::get_by_id(&database, 912)
            .await
            .expect("cost catalog version should query");
        assert_eq!(version.first_used_at, None);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn writer_triggers_request_record_metrics_marker_after_insert() {
        let database = TestDatabase::new_sqlite_default("evidence-writer-marker.sqlite").await;
        let metrics = Arc::new(crate::service::metrics::MetricsService::new(
            database.runtime(),
            crate::config::MetricsConfig::default(),
        ));
        let writer = EvidenceWriter::new(database.runtime());
        let sink: Arc<dyn RequestRecordPersistedSink> = metrics;
        writer.set_persisted_sink(sink);

        assert!(writer.submit(record("6f1cc9e5-12f7-45eb-a020-71a0b742fef6")));
        writer.flush().await;
        assert_eq!(
            crate::database::metrics::count_ingested_request_record_markers(&database)
                .await
                .expect("RequestRecord marker count should query"),
            1
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    #[ignore = "requires a destructive dedicated PostgreSQL 17 database"]
    async fn postgres_writer_persists_and_triggers_marker() {
        const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const POSTGRES_SMOKE_DATABASE: &str = "cyder_r1_migration_smoke";
        let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_SMOKE_DATABASE,
            "postgres",
        );
        assert!(version.starts_with("17"));
        let database = TestDatabase::new_postgres(&database_url).await;
        let metrics = Arc::new(crate::service::metrics::MetricsService::new(
            database.runtime(),
            crate::config::MetricsConfig::default(),
        ));
        let writer = EvidenceWriter::new(database.runtime());
        let sink: Arc<dyn RequestRecordPersistedSink> = metrics;
        writer.set_persisted_sink(sink);

        let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
        assert!(writer.submit(record(request_id)));
        writer.flush().await;
        let persisted = RequestRecordRepository::get_by_request_id(&database, request_id)
            .await
            .expect("PostgreSQL RequestRecord should persist");
        assert_eq!(persisted.request_id, request_id);
        assert_eq!(
            crate::database::metrics::count_ingested_request_record_markers(&database)
                .await
                .expect("PostgreSQL RequestRecord marker count should query"),
            1
        );
        writer.close_and_drain().await;
    }
}
