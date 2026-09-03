use std::{fmt, sync::Arc};

use cyder_database::runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseRuntimeSnapshot};
use cyder_domain::request_evidence::EvidenceWriterSnapshot;
use prometheus_client::{
    collector::Collector,
    encoding::{DescriptorEncoder, EncodeLabelSet, EncodeMetric},
    metrics::{counter::ConstCounter, gauge::ConstGauge},
    registry::Unit,
};

use crate::service::{
    app_state::project_task_supervision_snapshot,
    artifact::{ArtifactRuntimeSnapshot, ArtifactWriter},
    lifecycle::{AppLifecycle, TaskFailureCategory, TaskId, TaskSupervisionSnapshot},
    request_evidence::EvidenceWriter,
};

trait EvidenceSnapshotSource: Send + Sync {
    fn snapshot(&self) -> EvidenceWriterSnapshot;
}

impl EvidenceSnapshotSource for EvidenceWriter {
    fn snapshot(&self) -> EvidenceWriterSnapshot {
        EvidenceWriter::snapshot(self)
    }
}

trait ArtifactSnapshotSource: Send + Sync {
    fn snapshot(&self) -> ArtifactRuntimeSnapshot;
}

impl ArtifactSnapshotSource for ArtifactWriter {
    fn snapshot(&self) -> ArtifactRuntimeSnapshot {
        self.runtime_snapshot()
    }
}

trait DatabaseSnapshotSource: Send + Sync {
    fn snapshot(&self) -> DatabaseRuntimeSnapshot;
}

impl DatabaseSnapshotSource for DatabaseRuntime {
    fn snapshot(&self) -> DatabaseRuntimeSnapshot {
        DatabaseRuntime::snapshot(self)
    }
}

trait TaskSupervisionSnapshotSource: Send + Sync {
    fn snapshot(&self) -> TaskSupervisionSnapshot;
}

impl TaskSupervisionSnapshotSource for AppLifecycle {
    fn snapshot(&self) -> TaskSupervisionSnapshot {
        self.task_supervision_snapshot()
    }
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct StateLabels {
    state: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct ReasonLabels {
    reason: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct OutcomeLabels {
    outcome: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct ClassLabels {
    class: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct BackendLabels {
    backend: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct BackendReasonLabels {
    backend: &'static str,
    reason: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct SupervisedTaskStateLabels {
    task_id: &'static str,
    policy: &'static str,
    state: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct SupervisedTaskLabels {
    task_id: &'static str,
}

#[derive(Clone, Copy, Debug, EncodeLabelSet)]
struct SupervisedTaskFailureLabels {
    task_id: &'static str,
    category: &'static str,
}

pub(super) struct RuntimeSnapshotCollector {
    evidence: Arc<dyn EvidenceSnapshotSource>,
    artifact: Arc<dyn ArtifactSnapshotSource>,
    database: Arc<dyn DatabaseSnapshotSource>,
    task_supervision: Arc<dyn TaskSupervisionSnapshotSource>,
}

impl fmt::Debug for RuntimeSnapshotCollector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RuntimeSnapshotCollector")
            .field("sources", &"<synchronous runtime and task snapshots>")
            .finish()
    }
}

impl RuntimeSnapshotCollector {
    pub(super) fn new(
        evidence: Arc<EvidenceWriter>,
        artifact: Arc<ArtifactWriter>,
        database: Arc<DatabaseRuntime>,
        lifecycle: Arc<AppLifecycle>,
    ) -> Self {
        Self {
            evidence,
            artifact,
            database,
            task_supervision: lifecycle,
        }
    }

    #[cfg(test)]
    fn from_sources(
        evidence: Arc<dyn EvidenceSnapshotSource>,
        artifact: Arc<dyn ArtifactSnapshotSource>,
        database: Arc<dyn DatabaseSnapshotSource>,
        task_supervision: Arc<dyn TaskSupervisionSnapshotSource>,
    ) -> Self {
        Self {
            evidence,
            artifact,
            database,
            task_supervision,
        }
    }
}

impl Collector for RuntimeSnapshotCollector {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), fmt::Error> {
        let evidence = self.evidence.snapshot();
        let artifact = self.artifact.snapshot();
        let database = self.database.snapshot();
        let task_supervision = project_task_supervision_snapshot(
            self.task_supervision.snapshot(),
            &evidence,
            &artifact,
        );

        encode_evidence(&mut encoder, &evidence)?;
        encode_artifact(&mut encoder, &artifact)?;
        encode_database(&mut encoder, &database)?;
        encode_task_supervision(&mut encoder, &task_supervision)?;
        Ok(())
    }
}

fn encode_task_supervision(
    encoder: &mut DescriptorEncoder<'_>,
    snapshot: &TaskSupervisionSnapshot,
) -> Result<(), fmt::Error> {
    let state_metric = ConstGauge::new(1_u64);
    let mut state_encoder = encoder.encode_descriptor(
        "supervised_task_state",
        "Current lifecycle state of each fixed supervised task",
        None,
        state_metric.metric_type(),
    )?;
    for task in &snapshot.tasks {
        state_metric.encode(state_encoder.encode_family(&SupervisedTaskStateLabels {
            task_id: task.task_id.as_str(),
            policy: task.policy.as_str(),
            state: task.state.as_str(),
        })?)?;
    }
    encode_labeled_timestamps(
        encoder,
        "supervised_task_last_success_timestamp",
        "Unix timestamp of the last successful supervised task tick",
        snapshot.tasks.iter().filter_map(|task| {
            task.last_success_at.map(|timestamp| {
                (
                    SupervisedTaskLabels {
                        task_id: task.task_id.as_str(),
                    },
                    timestamp,
                )
            })
        }),
    )?;
    encode_labeled_timestamps(
        encoder,
        "supervised_task_last_failure_timestamp",
        "Unix timestamp of the most recent supervised task failure",
        snapshot
            .tasks
            .iter()
            .map(|task| match (task.last_failure_at, task.failure_category) {
                (Some(timestamp), Some(category)) => Ok(Some((
                    SupervisedTaskFailureLabels {
                        task_id: task.task_id.as_str(),
                        category: category.as_str(),
                    },
                    timestamp,
                ))),
                (Some(_), None)
                    if matches!(
                        task.task_id,
                        TaskId::RequestEvidencePersistence | TaskId::RequestArtifactWriter
                    ) =>
                {
                    // Component-owned errors have an authoritative timestamp but no
                    // Supervisor failure category. Their dedicated runtime metrics
                    // retain the timestamp without inventing a task category.
                    Ok(None)
                }
                (None, None) => Ok(None),
                _ => Err(fmt::Error),
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten(),
    )?;
    encode_labeled_counters(
        encoder,
        "supervised_task_failures",
        "Supervised task failures observed by fixed category",
        snapshot.tasks.iter().flat_map(|task| {
            TaskFailureCategory::ALL
                .into_iter()
                .filter_map(move |category| {
                    let value = task.failure_counts.get(category);
                    (value > 0).then_some((
                        SupervisedTaskFailureLabels {
                            task_id: task.task_id.as_str(),
                            category: category.as_str(),
                        },
                        value,
                    ))
                })
        }),
    )?;
    Ok(())
}

fn encode_labeled_timestamps<L, I>(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    values: I,
) -> Result<(), fmt::Error>
where
    L: EncodeLabelSet,
    I: IntoIterator<Item = (L, i64)>,
{
    let values = values
        .into_iter()
        .map(|(labels, timestamp_ms)| {
            if timestamp_ms < 0 {
                Err(fmt::Error)
            } else {
                Ok((labels, timestamp_ms as f64 / 1_000.0))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if values.is_empty() {
        return Ok(());
    }
    let unit = Unit::Seconds;
    let metric = ConstGauge::new(0.0_f64);
    let mut metric_encoder =
        encoder.encode_descriptor(name, help, Some(&unit), metric.metric_type())?;
    for (labels, value) in values {
        ConstGauge::new(value).encode(metric_encoder.encode_family(&labels)?)?;
    }
    Ok(())
}

fn encode_evidence(
    encoder: &mut DescriptorEncoder<'_>,
    snapshot: &EvidenceWriterSnapshot,
) -> Result<(), fmt::Error> {
    encode_labeled_gauge(
        encoder,
        "evidence_writer_lifecycle",
        "Current Evidence Writer lifecycle state",
        None,
        StateLabels {
            state: snapshot.lifecycle.as_str(),
        },
        1,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_queue_capacity",
        "Evidence Writer queue capacity",
        snapshot.queue_capacity,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_queue_depth",
        "Evidence Writer queued submissions",
        snapshot.queue_depth,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_queue_high_water",
        "Evidence Writer queue depth high-water mark",
        snapshot.queue_high_water,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_buffer_capacity_bytes",
        "Evidence Writer plaintext buffer capacity in bytes",
        snapshot.max_buffered_bytes,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_buffered_bytes",
        "Evidence Writer currently buffered bytes",
        snapshot.buffered_bytes,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_buffered_bytes_high_water",
        "Evidence Writer buffered bytes high-water mark",
        snapshot.buffered_bytes_high_water,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_admission_waiters",
        "Evidence Writer admission waiters",
        snapshot.admission_waiters,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_admission_waiters_high_water",
        "Evidence Writer admission waiter high-water mark",
        snapshot.admission_waiters_high_water,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_in_flight",
        "Evidence Writer submissions in flight",
        snapshot.in_flight,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_in_flight_high_water",
        "Evidence Writer in-flight high-water mark",
        snapshot.in_flight_high_water,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_finalizations_active",
        "Evidence finalizations currently active",
        snapshot.finalizations_active,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_finalizations_high_water",
        "Evidence finalization high-water mark",
        snapshot.finalizations_high_water,
    )?;
    encode_usize_gauge(
        encoder,
        "evidence_writer_notification_pending",
        "Evidence persistence notifications pending",
        snapshot.notification_pending,
    )?;

    for (name, help, value) in [
        (
            "evidence_writer_enqueued",
            "Evidence submissions accepted by the writer",
            snapshot.enqueued,
        ),
        (
            "evidence_writer_inserted",
            "Evidence records inserted",
            snapshot.inserted,
        ),
        (
            "evidence_writer_already_persisted",
            "Evidence records already persisted",
            snapshot.already_persisted,
        ),
        (
            "evidence_writer_conflicts",
            "Evidence persistence conflicts",
            snapshot.conflicts,
        ),
        (
            "evidence_writer_retry_attempts",
            "Evidence persistence retry attempts",
            snapshot.retry_attempts,
        ),
        (
            "evidence_writer_retry_exhausted",
            "Evidence persistence retries exhausted",
            snapshot.retry_exhausted,
        ),
        (
            "evidence_writer_permanent_failures",
            "Permanent Evidence Writer failures",
            snapshot.permanent_failures,
        ),
        (
            "evidence_writer_worker_panics",
            "Evidence Writer worker panics",
            snapshot.worker_panics,
        ),
    ] {
        encode_counter(encoder, name, help, value)?;
    }
    encode_labeled_counters(
        encoder,
        "evidence_writer_gaps",
        "Evidence gaps by controlled reason",
        snapshot.gaps_by_reason.iter().map(|(reason, value)| {
            (
                ReasonLabels {
                    reason: reason.as_str(),
                },
                *value,
            )
        }),
    )?;
    encode_labeled_counters(
        encoder,
        "evidence_writer_notifications",
        "Evidence persistence notifications by outcome",
        [
            (
                OutcomeLabels {
                    outcome: "completed",
                },
                snapshot.notification_completed,
            ),
            (
                OutcomeLabels {
                    outcome: "deferred",
                },
                snapshot.notification_deferred,
            ),
            (
                OutcomeLabels { outcome: "failed" },
                snapshot.notification_failed,
            ),
        ],
    )?;
    encode_optional_timestamp(
        encoder,
        "evidence_writer_last_success_timestamp",
        "Unix timestamp of the last successful Evidence persistence",
        snapshot.last_success_at,
        None::<BackendLabels>,
    )?;
    encode_optional_timestamp(
        encoder,
        "evidence_writer_last_error_timestamp",
        "Unix timestamp of the last Evidence Writer error",
        snapshot.last_error_at,
        None::<BackendLabels>,
    )?;
    encode_optional_timestamp(
        encoder,
        "evidence_writer_last_recovery_timestamp",
        "Unix timestamp of the last Evidence Writer recovery",
        snapshot.last_recovery_at,
        None::<BackendLabels>,
    )?;
    Ok(())
}

fn encode_artifact(
    encoder: &mut DescriptorEncoder<'_>,
    snapshot: &ArtifactRuntimeSnapshot,
) -> Result<(), fmt::Error> {
    encode_labeled_gauge(
        encoder,
        "artifact_writer_lifecycle",
        "Current Artifact Writer lifecycle state",
        None,
        StateLabels {
            state: snapshot.lifecycle.as_str(),
        },
        1,
    )?;
    encode_gauge(
        encoder,
        "artifact_writer_accepting",
        "Whether the Artifact Writer accepts new captures",
        None,
        u64::from(snapshot.accepting),
    )?;

    for (name, help, value) in [
        (
            "artifact_writer_queue_capacity",
            "Artifact Writer queue capacity",
            snapshot.queue_capacity,
        ),
        (
            "artifact_writer_queue_depth",
            "Artifact Writer queued captures",
            snapshot.queue_depth,
        ),
        (
            "artifact_writer_queue_high_water",
            "Artifact Writer queue depth high-water mark",
            snapshot.queue_high_water,
        ),
        (
            "artifact_writer_plaintext_buffer_capacity_bytes",
            "Artifact Writer plaintext buffer capacity in bytes",
            snapshot.max_buffered_plaintext_bytes,
        ),
        (
            "artifact_writer_buffered_plaintext_bytes",
            "Artifact Writer currently buffered plaintext bytes",
            snapshot.buffered_plaintext_bytes,
        ),
        (
            "artifact_writer_buffered_plaintext_bytes_high_water",
            "Artifact Writer buffered plaintext bytes high-water mark",
            snapshot.buffered_plaintext_high_water,
        ),
        (
            "artifact_writer_buffered_s3_compressed_bytes",
            "Artifact Writer currently buffered S3 compressed bytes",
            snapshot.buffered_s3_compressed_bytes,
        ),
        (
            "artifact_writer_buffered_s3_compressed_bytes_high_water",
            "Artifact Writer buffered S3 compressed bytes high-water mark",
            snapshot.buffered_s3_compressed_high_water,
        ),
        (
            "artifact_writer_in_flight",
            "Artifact Writer captures in flight",
            snapshot.in_flight,
        ),
        (
            "artifact_writer_in_flight_high_water",
            "Artifact Writer in-flight high-water mark",
            snapshot.in_flight_high_water,
        ),
        (
            "artifact_writer_active_stream_sessions",
            "Artifact Writer active stream sessions",
            snapshot.active_stream_sessions,
        ),
        (
            "artifact_writer_active_stream_sessions_high_water",
            "Artifact Writer active stream session high-water mark",
            snapshot.active_stream_sessions_high_water,
        ),
        (
            "artifact_writer_queued_stream_batches",
            "Artifact Writer queued stream batches",
            snapshot.queued_stream_batches,
        ),
        (
            "artifact_writer_queued_stream_batches_high_water",
            "Artifact Writer queued stream batch high-water mark",
            snapshot.queued_stream_batches_high_water,
        ),
        (
            "artifact_writer_buffered_stream_batch_bytes",
            "Artifact Writer currently buffered stream batch bytes",
            snapshot.buffered_stream_batch_bytes,
        ),
        (
            "artifact_writer_buffered_stream_batch_bytes_high_water",
            "Artifact Writer buffered stream batch bytes high-water mark",
            snapshot.buffered_stream_batch_bytes_high_water,
        ),
    ] {
        encode_usize_gauge(encoder, name, help, value)?;
    }

    for (name, help, value) in [
        (
            "artifact_writer_disk_reserved_bytes",
            "Artifact Writer reserved disk bytes",
            snapshot.disk_reserved_bytes,
        ),
        (
            "artifact_writer_disk_reserved_bytes_high_water",
            "Artifact Writer reserved disk bytes high-water mark",
            snapshot.disk_reserved_high_water,
        ),
        (
            "artifact_writer_stream_disk_reserved_bytes",
            "Artifact stream reserved disk bytes",
            snapshot.stream_disk_reserved_bytes,
        ),
        (
            "artifact_writer_stream_disk_reserved_bytes_high_water",
            "Artifact stream reserved disk bytes high-water mark",
            snapshot.stream_disk_reserved_high_water,
        ),
        (
            "artifact_writer_disk_free_threshold_bytes",
            "Artifact Writer disk free threshold in bytes",
            snapshot.disk_free_threshold_bytes,
        ),
    ] {
        encode_gauge(encoder, name, help, None, value)?;
    }
    if let Some(value) = snapshot.disk_free_bytes {
        encode_gauge(
            encoder,
            "artifact_writer_disk_free_bytes",
            "Artifact Writer observed free disk bytes",
            None,
            value,
        )?;
    }

    encode_counter(
        encoder,
        "artifact_writer_success",
        "Successful Artifact Writer captures",
        snapshot.success_total,
    )?;
    encode_counter(
        encoder,
        "artifact_writer_failure",
        "Failed Artifact Writer captures",
        snapshot.failure_total,
    )?;
    encode_labeled_counters(
        encoder,
        "artifact_writer_failures",
        "Artifact Writer failures by controlled reason",
        snapshot.failures_by_reason.iter().map(|(reason, value)| {
            (
                ReasonLabels {
                    reason: reason.as_str(),
                },
                *value,
            )
        }),
    )?;
    encode_labeled_counters(
        encoder,
        "artifact_writer_backend_errors",
        "Artifact backend errors by controlled class",
        snapshot
            .backend_errors_by_class
            .iter()
            .map(|(class, value)| {
                (
                    ClassLabels {
                        class: class.as_str(),
                    },
                    *value,
                )
            }),
    )?;
    if let Some(class) = snapshot.last_backend_error_class {
        encode_labeled_gauge(
            encoder,
            "artifact_writer_last_backend_error",
            "Most recent Artifact backend error class",
            None,
            ClassLabels {
                class: class.as_str(),
            },
            1,
        )?;
    }
    encode_labeled_counters(
        encoder,
        "artifact_writer_stream_outcomes",
        "Artifact stream captures by outcome",
        [
            (
                OutcomeLabels {
                    outcome: "complete",
                },
                snapshot.stream_complete_total,
            ),
            (
                OutcomeLabels { outcome: "partial" },
                snapshot.stream_partial_total,
            ),
            (
                OutcomeLabels { outcome: "failed" },
                snapshot.stream_failed_total,
            ),
        ],
    )?;
    encode_labeled_counters(
        encoder,
        "artifact_writer_stream_partial",
        "Partial Artifact stream captures by controlled reason",
        snapshot
            .stream_partial_by_reason
            .iter()
            .map(|(reason, value)| {
                (
                    ReasonLabels {
                        reason: reason.as_str(),
                    },
                    *value,
                )
            }),
    )?;

    for (name, help, value) in [
        (
            "artifact_writer_reconciliation_passes",
            "Artifact reconciliation passes",
            snapshot.reconcile_passes,
        ),
        (
            "artifact_writer_reconciliation_examined",
            "Artifacts examined by reconciliation",
            snapshot.reconcile_examined,
        ),
        (
            "artifact_writer_reconciliation_deleted",
            "Artifacts deleted by reconciliation",
            snapshot.reconcile_deleted,
        ),
        (
            "artifact_writer_reconciliation_missing",
            "Artifacts missing during reconciliation",
            snapshot.reconcile_missing,
        ),
        (
            "artifact_writer_reconciliation_corrupt",
            "Corrupt artifacts observed by reconciliation",
            snapshot.reconcile_corrupt,
        ),
        (
            "artifact_writer_reconciliation_errors",
            "Artifact reconciliation errors",
            snapshot.reconcile_errors,
        ),
    ] {
        encode_counter(encoder, name, help, value)?;
    }
    encode_gauge(
        encoder,
        "artifact_writer_reconciliation_cursor_generation",
        "Current Artifact reconciliation cursor generation",
        None,
        snapshot.reconcile_cursor_generation,
    )?;

    encode_optional_timestamp(
        encoder,
        "artifact_writer_last_success_timestamp",
        "Unix timestamp of the last successful Artifact capture",
        snapshot.last_success_at,
        None::<BackendLabels>,
    )?;
    encode_optional_timestamp(
        encoder,
        "artifact_writer_last_error_timestamp",
        "Unix timestamp of the last Artifact Writer error",
        snapshot.last_error_at,
        None::<BackendLabels>,
    )?;
    encode_optional_timestamp(
        encoder,
        "artifact_writer_last_recovery_timestamp",
        "Unix timestamp of the last Artifact Writer recovery",
        snapshot.last_recovery_at,
        None::<BackendLabels>,
    )?;
    encode_optional_timestamp(
        encoder,
        "artifact_writer_reconciliation_last_run_timestamp",
        "Unix timestamp of the last Artifact reconciliation run",
        snapshot.reconcile_last_run_at,
        None::<BackendLabels>,
    )?;
    Ok(())
}

fn encode_database(
    encoder: &mut DescriptorEncoder<'_>,
    snapshot: &DatabaseRuntimeSnapshot,
) -> Result<(), fmt::Error> {
    let backend = database_backend(snapshot.backend);
    for (name, help, value) in [
        (
            "database_runtime_active",
            "Database runtime operations active",
            usize_to_u64(snapshot.active)?,
        ),
        (
            "database_runtime_waiting",
            "Database runtime operations waiting",
            usize_to_u64(snapshot.waiting)?,
        ),
        (
            "database_runtime_waiting_foreground",
            "Foreground database runtime operations waiting",
            usize_to_u64(snapshot.waiting_foreground)?,
        ),
        (
            "database_runtime_shutting_down",
            "Whether the database runtime is shutting down",
            u64::from(snapshot.shutting_down),
        ),
    ] {
        encode_labeled_gauge(encoder, name, help, None, BackendLabels { backend }, value)?;
    }
    encode_labeled_counters(
        encoder,
        "database_runtime_failures",
        "Database runtime failures by controlled reason",
        [
            (
                BackendReasonLabels {
                    backend,
                    reason: "queue_rejected",
                },
                snapshot.queue_rejected,
            ),
            (
                BackendReasonLabels {
                    backend,
                    reason: "acquire_timeout",
                },
                snapshot.acquire_timeout,
            ),
            (
                BackendReasonLabels {
                    backend,
                    reason: "operation_deadline_exceeded",
                },
                snapshot.operation_deadline_exceeded,
            ),
            (
                BackendReasonLabels {
                    backend,
                    reason: "execution_error",
                },
                snapshot.execution_error,
            ),
        ],
    )?;
    encode_optional_timestamp(
        encoder,
        "database_runtime_last_success_timestamp",
        "Unix timestamp of the last successful database runtime operation",
        snapshot.last_success_at_ms,
        Some(BackendLabels { backend }),
    )?;
    encode_optional_timestamp(
        encoder,
        "database_runtime_last_error_timestamp",
        "Unix timestamp of the last database runtime error",
        snapshot.last_error_at_ms,
        Some(BackendLabels { backend }),
    )?;
    encode_optional_timestamp(
        encoder,
        "database_runtime_last_recovery_timestamp",
        "Unix timestamp of the last database runtime recovery",
        snapshot.last_recovery_at_ms,
        Some(BackendLabels { backend }),
    )?;
    Ok(())
}

fn encode_usize_gauge(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    value: usize,
) -> Result<(), fmt::Error> {
    encode_gauge(encoder, name, help, None, usize_to_u64(value)?)
}

fn encode_gauge(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    unit: Option<Unit>,
    value: u64,
) -> Result<(), fmt::Error> {
    let metric = ConstGauge::new(value);
    let metric_encoder =
        encoder.encode_descriptor(name, help, unit.as_ref(), metric.metric_type())?;
    metric.encode(metric_encoder)
}

fn encode_labeled_gauge<L: EncodeLabelSet>(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    unit: Option<Unit>,
    labels: L,
    value: u64,
) -> Result<(), fmt::Error> {
    let metric = ConstGauge::new(value);
    let mut metric_encoder =
        encoder.encode_descriptor(name, help, unit.as_ref(), metric.metric_type())?;
    metric.encode(metric_encoder.encode_family(&labels)?)
}

fn encode_counter(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    value: u64,
) -> Result<(), fmt::Error> {
    let metric = ConstCounter::new(value);
    let metric_encoder = encoder.encode_descriptor(name, help, None, metric.metric_type())?;
    metric.encode(metric_encoder)
}

fn encode_labeled_counters<L, I>(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    values: I,
) -> Result<(), fmt::Error>
where
    L: EncodeLabelSet,
    I: IntoIterator<Item = (L, u64)>,
{
    let mut values = values.into_iter().peekable();
    if values.peek().is_none() {
        return Ok(());
    }
    let metric_type = ConstCounter::<u64>::new(0).metric_type();
    let mut metric_encoder = encoder.encode_descriptor(name, help, None, metric_type)?;
    for (labels, value) in values {
        ConstCounter::new(value).encode(metric_encoder.encode_family(&labels)?)?;
    }
    Ok(())
}

fn encode_optional_timestamp<L: EncodeLabelSet>(
    encoder: &mut DescriptorEncoder<'_>,
    name: &'static str,
    help: &'static str,
    timestamp_ms: Option<i64>,
    labels: Option<L>,
) -> Result<(), fmt::Error> {
    let Some(timestamp_ms) = timestamp_ms else {
        return Ok(());
    };
    if timestamp_ms < 0 {
        return Err(fmt::Error);
    }
    let metric = ConstGauge::new(timestamp_ms as f64 / 1_000.0);
    let unit = Unit::Seconds;
    let mut metric_encoder =
        encoder.encode_descriptor(name, help, Some(&unit), metric.metric_type())?;
    match labels {
        Some(labels) => metric.encode(metric_encoder.encode_family(&labels)?),
        None => metric.encode(metric_encoder),
    }
}

fn usize_to_u64(value: usize) -> Result<u64, fmt::Error> {
    value.try_into().map_err(|_| fmt::Error)
}

const fn database_backend(backend: DatabaseBackendKind) -> &'static str {
    match backend {
        DatabaseBackendKind::Postgres => "postgres",
        DatabaseBackendKind::Sqlite => "sqlite",
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        sync::atomic::{AtomicUsize, Ordering},
    };

    use cyder_domain::request_evidence::{
        ArtifactFailureCodeV4, ArtifactPartialReasonV4, EvidenceGapReason, EvidenceGapSample,
        EvidenceWriterLifecycle, RequestRecordId,
    };
    use prometheus_client::{encoding::text::encode, registry::Registry};

    use super::*;
    use crate::service::artifact::{ArtifactRuntimeErrorClass, ArtifactRuntimeLifecycle};

    #[derive(Debug)]
    struct StaticEvidenceSource {
        calls: AtomicUsize,
        snapshot: EvidenceWriterSnapshot,
    }

    impl EvidenceSnapshotSource for StaticEvidenceSource {
        fn snapshot(&self) -> EvidenceWriterSnapshot {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.snapshot.clone()
        }
    }

    #[derive(Debug)]
    struct StaticArtifactSource {
        calls: AtomicUsize,
        snapshot: ArtifactRuntimeSnapshot,
    }

    impl ArtifactSnapshotSource for StaticArtifactSource {
        fn snapshot(&self) -> ArtifactRuntimeSnapshot {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.snapshot.clone()
        }
    }

    #[derive(Debug)]
    struct StaticDatabaseSource {
        calls: AtomicUsize,
        snapshot: DatabaseRuntimeSnapshot,
    }

    #[derive(Debug)]
    struct StaticTaskSupervisionSource {
        calls: AtomicUsize,
        snapshot: TaskSupervisionSnapshot,
    }

    impl TaskSupervisionSnapshotSource for StaticTaskSupervisionSource {
        fn snapshot(&self) -> TaskSupervisionSnapshot {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.snapshot.clone()
        }
    }

    impl DatabaseSnapshotSource for StaticDatabaseSource {
        fn snapshot(&self) -> DatabaseRuntimeSnapshot {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.snapshot.clone()
        }
    }

    struct Fixture {
        evidence: Arc<StaticEvidenceSource>,
        artifact: Arc<StaticArtifactSource>,
        database: Arc<StaticDatabaseSource>,
        task_supervision: Arc<StaticTaskSupervisionSource>,
    }

    impl Fixture {
        fn encode(
            evidence_snapshot: EvidenceWriterSnapshot,
            artifact_snapshot: ArtifactRuntimeSnapshot,
            database_snapshot: DatabaseRuntimeSnapshot,
        ) -> (Self, String) {
            Self::encode_with_task_supervision(
                evidence_snapshot,
                artifact_snapshot,
                database_snapshot,
                disabled_task_supervision_snapshot(),
            )
        }

        fn encode_with_task_supervision(
            evidence_snapshot: EvidenceWriterSnapshot,
            artifact_snapshot: ArtifactRuntimeSnapshot,
            database_snapshot: DatabaseRuntimeSnapshot,
            task_supervision_snapshot: TaskSupervisionSnapshot,
        ) -> (Self, String) {
            let evidence = Arc::new(StaticEvidenceSource {
                calls: AtomicUsize::new(0),
                snapshot: evidence_snapshot,
            });
            let artifact = Arc::new(StaticArtifactSource {
                calls: AtomicUsize::new(0),
                snapshot: artifact_snapshot,
            });
            let database = Arc::new(StaticDatabaseSource {
                calls: AtomicUsize::new(0),
                snapshot: database_snapshot,
            });
            let task_supervision = Arc::new(StaticTaskSupervisionSource {
                calls: AtomicUsize::new(0),
                snapshot: task_supervision_snapshot,
            });
            let collector = RuntimeSnapshotCollector::from_sources(
                evidence.clone(),
                artifact.clone(),
                database.clone(),
                task_supervision.clone(),
            );
            let mut registry = Registry::with_prefix("cyder_api");
            registry.register_collector(Box::new(collector));
            let mut body = String::new();
            encode(&mut body, &registry).expect("runtime snapshots should encode");
            (
                Self {
                    evidence,
                    artifact,
                    database,
                    task_supervision,
                },
                body,
            )
        }

        fn assert_one_sync_read_each(&self) {
            assert_eq!(self.evidence.calls.load(Ordering::Relaxed), 1);
            assert_eq!(self.artifact.calls.load(Ordering::Relaxed), 1);
            assert_eq!(self.database.calls.load(Ordering::Relaxed), 1);
            assert_eq!(self.task_supervision.calls.load(Ordering::Relaxed), 1);
        }
    }

    fn disabled_task_supervision_snapshot() -> TaskSupervisionSnapshot {
        let supervisor = crate::service::lifecycle::TaskSupervisor::new();
        for task_id in crate::service::lifecycle::TaskId::ALL {
            supervisor
                .register(task_id, task_id.policy(), false)
                .expect("disabled fixed task should register");
        }
        supervisor.snapshot()
    }

    fn mixed_task_supervision_snapshot() -> TaskSupervisionSnapshot {
        use crate::service::lifecycle::{TaskId, TaskState};

        let supervisor = crate::service::lifecycle::TaskSupervisor::new();
        let reporters = TaskId::ALL.map(|task_id| {
            supervisor
                .register(
                    task_id,
                    task_id.policy(),
                    !matches!(
                        task_id,
                        TaskId::RequestEvidencePostCommit
                            | TaskId::FxRateRefresh
                            | TaskId::CreditReplenishment
                            | TaskId::CreditRuntimeReconciliation
                            | TaskId::ManagerSessionCleanup
                    ),
                )
                .expect("mixed fixed task should register")
        });

        let evidence = &reporters[TaskId::RequestEvidencePersistence.index()];
        evidence.entered_run_body();
        evidence
            .terminal_guard()
            .report_terminal(TaskFailureCategory::Panic);

        let artifact_writer = &reporters[TaskId::RequestArtifactWriter.index()];
        artifact_writer.entered_run_body();

        let artifact_reconciler = &reporters[TaskId::RequestArtifactReconciler.index()];
        artifact_reconciler.entered_run_body();
        artifact_reconciler.tick_failed();

        let cache = &reporters[TaskId::CatalogMemoryCacheCleanup.index()];
        cache.entered_run_body();
        cache.request_stop();

        let governance = &reporters[TaskId::ApiKeyGovernanceReconciliation.index()];
        governance.entered_run_body();
        governance.request_stop();
        governance.terminal_guard().report_stopped();

        let metrics = &reporters[TaskId::MetricsReconciliation.index()];
        metrics.entered_run_body();
        metrics.tick_failed();
        metrics.tick_succeeded();

        let snapshot = supervisor.snapshot();
        assert_eq!(
            snapshot.tasks[TaskId::RequestEvidencePersistence.index()].state,
            TaskState::Failed
        );
        snapshot
    }

    fn full_evidence_snapshot() -> EvidenceWriterSnapshot {
        let mut gaps_by_reason = BTreeMap::new();
        gaps_by_reason.insert(EvidenceGapReason::FreezeInvalid, 17);
        EvidenceWriterSnapshot {
            lifecycle: EvidenceWriterLifecycle::Failed,
            queue_capacity: 1,
            queue_depth: 2,
            queue_high_water: 3,
            max_buffered_bytes: 4,
            buffered_bytes: 5,
            buffered_bytes_high_water: 6,
            admission_waiters: 7,
            admission_waiters_high_water: 8,
            in_flight: 9,
            in_flight_high_water: 10,
            enqueued: 11,
            inserted: 12,
            already_persisted: 13,
            conflicts: 14,
            retry_attempts: 15,
            retry_exhausted: 16,
            permanent_failures: 17,
            gap_total: 9_999,
            gaps_by_reason,
            recent_gaps: vec![EvidenceGapSample {
                request_id: RequestRecordId::parse("11111111-1111-1111-1111-111111111111")
                    .expect("request id fixture should be canonical"),
                observed_at: 9_999_001,
                reason: EvidenceGapReason::FreezeInvalid,
                attempt_count: 9_999,
                error_category: None,
            }],
            notification_pending: 18,
            notification_completed: 19,
            notification_deferred: 20,
            notification_failed: 21,
            finalizations_active: 22,
            finalizations_high_water: 23,
            worker_panics: 24,
            last_success_at: Some(1_250),
            last_error_at: Some(2_500),
            last_recovery_at: Some(3_750),
            last_flush_report: None,
            last_drain_report: None,
        }
    }

    fn full_artifact_snapshot() -> ArtifactRuntimeSnapshot {
        let mut failures_by_reason = BTreeMap::new();
        failures_by_reason.insert(ArtifactFailureCodeV4::DiskReserveExhausted, 41);
        let mut backend_errors_by_class = BTreeMap::new();
        backend_errors_by_class.insert(ArtifactRuntimeErrorClass::Transport, 42);
        let mut stream_partial_by_reason = BTreeMap::new();
        stream_partial_by_reason.insert(ArtifactPartialReasonV4::ClientCancelled, 43);
        ArtifactRuntimeSnapshot {
            lifecycle: ArtifactRuntimeLifecycle::Degraded,
            accepting: false,
            queue_capacity: 1,
            queue_depth: 2,
            queue_high_water: 3,
            max_buffered_plaintext_bytes: 4,
            buffered_plaintext_bytes: 5,
            buffered_plaintext_high_water: 6,
            buffered_s3_compressed_bytes: 7,
            buffered_s3_compressed_high_water: 8,
            in_flight: 9,
            in_flight_high_water: 10,
            active_stream_sessions: 11,
            active_stream_sessions_high_water: 12,
            queued_stream_batches: 13,
            queued_stream_batches_high_water: 14,
            buffered_stream_batch_bytes: 15,
            buffered_stream_batch_bytes_high_water: 16,
            success_total: 17,
            failure_total: 18,
            failures_by_reason,
            backend_errors_by_class,
            last_backend_error_class: Some(ArtifactRuntimeErrorClass::Transport),
            disk_reserved_bytes: 19,
            disk_reserved_high_water: 20,
            stream_disk_reserved_bytes: 21,
            stream_disk_reserved_high_water: 22,
            stream_complete_total: 23,
            stream_partial_total: 24,
            stream_failed_total: 25,
            stream_partial_by_reason,
            disk_free_bytes: Some(26),
            disk_free_threshold_bytes: 27,
            last_success_at: Some(4_000),
            last_error_at: Some(5_000),
            last_recovery_at: Some(6_000),
            reconcile_passes: 28,
            reconcile_cursor_generation: 29,
            reconcile_last_run_at: Some(7_000),
            reconcile_examined: 30,
            reconcile_deleted: 31,
            reconcile_missing: 32,
            reconcile_corrupt: 33,
            reconcile_errors: 34,
        }
    }

    fn full_database_snapshot() -> DatabaseRuntimeSnapshot {
        DatabaseRuntimeSnapshot {
            backend: DatabaseBackendKind::Postgres,
            active: 1,
            waiting: 2,
            waiting_foreground: 3,
            queue_rejected: 4,
            acquire_timeout: 5,
            operation_deadline_exceeded: 6,
            execution_error: 7,
            last_success_at_ms: Some(8_000),
            last_error_at_ms: Some(9_000),
            last_recovery_at_ms: Some(10_000),
            shutting_down: true,
        }
    }

    fn sample_metric_names(body: &str) -> BTreeSet<&str> {
        body.lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .map(|line| line.split_once(['{', ' ']).map_or(line, |(name, _)| name))
            .collect()
    }

    #[test]
    fn supervised_tasks_encode_exact_current_states_sparse_times_and_failure_history() {
        let task_snapshot = mixed_task_supervision_snapshot();
        let (fixture, body) = Fixture::encode_with_task_supervision(
            EvidenceWriterSnapshot::default(),
            ArtifactRuntimeSnapshot::default(),
            full_database_snapshot(),
            task_snapshot,
        );

        fixture.assert_one_sync_read_each();
        for expected in [
            "cyder_api_supervised_task_state{task_id=\"request_evidence_persistence\",policy=\"CRITICAL\",state=\"FAILED\"} 1",
            "cyder_api_supervised_task_state{task_id=\"request_evidence_post_commit\",policy=\"DEGRADABLE\",state=\"DISABLED\"} 1",
            "cyder_api_supervised_task_state{task_id=\"request_artifact_writer\",policy=\"DEGRADABLE\",state=\"RUNNING\"} 1",
            "cyder_api_supervised_task_state{task_id=\"request_artifact_reconciler\",policy=\"DEGRADABLE\",state=\"DEGRADED\"} 1",
            "cyder_api_supervised_task_state{task_id=\"catalog_memory_cache_cleanup\",policy=\"DEGRADABLE\",state=\"STOPPING\"} 1",
            "cyder_api_supervised_task_state{task_id=\"api_key_governance_reconciliation\",policy=\"DEGRADABLE\",state=\"STOPPED\"} 1",
            "cyder_api_supervised_task_state{task_id=\"cost_analysis_reconciliation\",policy=\"DEGRADABLE\",state=\"STARTING\"} 1",
            "cyder_api_supervised_task_failures_total{task_id=\"request_evidence_persistence\",category=\"PANIC\"} 1",
            "cyder_api_supervised_task_failures_total{task_id=\"request_artifact_reconciler\",category=\"TICK_FAILED\"} 1",
            "cyder_api_supervised_task_failures_total{task_id=\"metrics_reconciliation\",category=\"TICK_FAILED\"} 1",
        ] {
            assert!(
                body.lines().any(|line| line == expected),
                "missing {expected} in:\n{body}"
            );
        }
        assert!(body.lines().any(|line| {
            line.starts_with(
                "cyder_api_supervised_task_last_success_timestamp_seconds{task_id=\"metrics_reconciliation\"}",
            )
        }));
        assert!(body.lines().any(|line| {
            line.starts_with(
                "cyder_api_supervised_task_last_failure_timestamp_seconds{task_id=\"metrics_reconciliation\",category=\"TICK_FAILED\"}",
            )
        }));
        assert_eq!(
            body.matches("# HELP cyder_api_supervised_task_state ")
                .count(),
            1
        );
        assert_eq!(
            body.matches("# HELP cyder_api_supervised_task_failures ")
                .count(),
            1
        );
        assert_eq!(
            body.lines()
                .filter(|line| line.starts_with("cyder_api_supervised_task_state{"))
                .count(),
            12
        );
        assert!(!body.contains(
            "cyder_api_supervised_task_last_success_timestamp_seconds{task_id=\"request_evidence_post_commit\"}"
        ));
        for forbidden in [
            "supervised_task_started_at",
            "supervised_task_summary",
            "restart_count",
            "panic_message",
            "join_error",
            "raw_error",
        ] {
            assert!(!body.contains(forbidden));
        }
    }

    #[test]
    fn supervised_task_maximum_snapshot_is_exactly_84_series_with_millisecond_conversion() {
        let mut evidence = EvidenceWriterSnapshot::default();
        evidence.last_success_at = Some(2_000);
        evidence.last_error_at = Some(3_000);
        let mut artifact = ArtifactRuntimeSnapshot::default();
        artifact.last_success_at = Some(2_000);
        artifact.last_error_at = Some(3_000);
        let (fixture, body) = Fixture::encode_with_task_supervision(
            evidence,
            artifact,
            full_database_snapshot(),
            TaskSupervisionSnapshot::maximum_metric_series_fixture(),
        );

        fixture.assert_one_sync_read_each();
        let task_series = body
            .lines()
            .filter(|line| line.starts_with("cyder_api_supervised_task_") && !line.starts_with('#'))
            .collect::<Vec<_>>();
        assert_eq!(task_series.len(), 84);
        assert_eq!(
            task_series
                .iter()
                .filter(|line| line.starts_with("cyder_api_supervised_task_state{"))
                .count(),
            12
        );
        assert!(body.contains(
            "cyder_api_supervised_task_last_success_timestamp_seconds{task_id=\"request_evidence_persistence\"} 2.0\n"
        ));
        assert!(body.contains(
            "cyder_api_supervised_task_last_failure_timestamp_seconds{task_id=\"request_evidence_persistence\",category=\"JOIN_FAILED\"} 3.0\n"
        ));
    }

    #[test]
    fn runtime_snapshots_encode_whitelisted_exact_values_and_controlled_labels() {
        let (fixture, body) = Fixture::encode(
            full_evidence_snapshot(),
            full_artifact_snapshot(),
            full_database_snapshot(),
        );

        fixture.assert_one_sync_read_each();
        assert!(body.ends_with("# EOF\n"));
        for expected in [
            "cyder_api_evidence_writer_lifecycle{state=\"FAILED\"} 1",
            "cyder_api_evidence_writer_queue_capacity 1",
            "cyder_api_evidence_writer_buffer_capacity_bytes 4",
            "cyder_api_evidence_writer_finalizations_high_water 23",
            "cyder_api_evidence_writer_worker_panics_total 24",
            "cyder_api_evidence_writer_gaps_total{reason=\"freeze_invalid\"} 17",
            "cyder_api_evidence_writer_notifications_total{outcome=\"deferred\"} 20",
            "cyder_api_evidence_writer_last_success_timestamp_seconds 1.25",
            "cyder_api_artifact_writer_lifecycle{state=\"DEGRADED\"} 1",
            "cyder_api_artifact_writer_accepting 0",
            "cyder_api_artifact_writer_buffered_s3_compressed_bytes_high_water 8",
            "cyder_api_artifact_writer_disk_free_bytes 26",
            "cyder_api_artifact_writer_failures_total{reason=\"DISK_RESERVE_EXHAUSTED\"} 41",
            "cyder_api_artifact_writer_backend_errors_total{class=\"TRANSPORT\"} 42",
            "cyder_api_artifact_writer_last_backend_error{class=\"TRANSPORT\"} 1",
            "cyder_api_artifact_writer_stream_outcomes_total{outcome=\"partial\"} 24",
            "cyder_api_artifact_writer_stream_partial_total{reason=\"CLIENT_CANCELLED\"} 43",
            "cyder_api_artifact_writer_reconciliation_cursor_generation 29",
            "cyder_api_artifact_writer_reconciliation_last_run_timestamp_seconds 7.0",
            "cyder_api_database_runtime_active{backend=\"postgres\"} 1",
            "cyder_api_database_runtime_shutting_down{backend=\"postgres\"} 1",
            "cyder_api_database_runtime_failures_total{backend=\"postgres\",reason=\"operation_deadline_exceeded\"} 6",
            "cyder_api_database_runtime_last_recovery_timestamp_seconds{backend=\"postgres\"} 10.0",
        ] {
            assert!(
                body.lines().any(|line| line == expected),
                "missing {expected} in:\n{body}"
            );
        }
        assert_eq!(
            body.matches("# HELP cyder_api_evidence_writer_gaps ")
                .count(),
            1
        );
        assert_eq!(
            body.matches("# HELP cyder_api_database_runtime_failures ")
                .count(),
            1
        );
        assert!(!body.contains("state=\"OPEN\""));
        assert!(!body.contains("state=\"CLOSED\""));
        assert!(!body.contains("11111111-1111-1111-1111-111111111111"));
        assert!(!body.contains("9999001"));
        assert!(!body.contains(" 9999\n"));
        for forbidden in [
            "request_id",
            "object_key",
            "sha256",
            "endpoint_url",
            "bucket",
            "credential",
            "secret",
            "readiness",
            "health",
        ] {
            assert!(!body.to_ascii_lowercase().contains(forbidden));
        }

        let names = sample_metric_names(&body);
        for expected in [
            "cyder_api_evidence_writer_queue_depth",
            "cyder_api_evidence_writer_buffered_bytes_high_water",
            "cyder_api_evidence_writer_admission_waiters_high_water",
            "cyder_api_evidence_writer_in_flight_high_water",
            "cyder_api_evidence_writer_permanent_failures_total",
            "cyder_api_artifact_writer_plaintext_buffer_capacity_bytes",
            "cyder_api_artifact_writer_active_stream_sessions_high_water",
            "cyder_api_artifact_writer_queued_stream_batches_high_water",
            "cyder_api_artifact_writer_stream_disk_reserved_bytes_high_water",
            "cyder_api_artifact_writer_reconciliation_errors_total",
            "cyder_api_database_runtime_waiting_foreground",
            "cyder_api_database_runtime_last_error_timestamp_seconds",
        ] {
            assert!(names.contains(expected), "missing metric family {expected}");
        }
    }

    #[test]
    fn optional_none_is_omitted_while_known_some_zero_is_exported() {
        let evidence = EvidenceWriterSnapshot::default();
        let artifact = ArtifactRuntimeSnapshot {
            disk_free_bytes: Some(0),
            ..ArtifactRuntimeSnapshot::default()
        };
        let database = DatabaseRuntimeSnapshot {
            backend: DatabaseBackendKind::Sqlite,
            active: 0,
            waiting: 0,
            waiting_foreground: 0,
            queue_rejected: 0,
            acquire_timeout: 0,
            operation_deadline_exceeded: 0,
            execution_error: 0,
            last_success_at_ms: Some(0),
            last_error_at_ms: None,
            last_recovery_at_ms: None,
            shutting_down: false,
        };
        let (fixture, body) = Fixture::encode(evidence, artifact, database);

        fixture.assert_one_sync_read_each();
        assert!(body.contains("cyder_api_artifact_writer_disk_free_bytes 0\n"));
        assert!(body.contains(
            "cyder_api_database_runtime_last_success_timestamp_seconds{backend=\"sqlite\"} 0.0\n"
        ));
        for absent in [
            "cyder_api_evidence_writer_last_success_timestamp_seconds",
            "cyder_api_evidence_writer_last_error_timestamp_seconds",
            "cyder_api_evidence_writer_last_recovery_timestamp_seconds",
            "cyder_api_artifact_writer_last_backend_error",
            "cyder_api_artifact_writer_last_success_timestamp_seconds",
            "cyder_api_artifact_writer_reconciliation_last_run_timestamp_seconds",
            "cyder_api_database_runtime_last_error_timestamp_seconds",
            "cyder_api_database_runtime_last_recovery_timestamp_seconds",
        ] {
            assert!(
                !body.contains(absent),
                "unexpected optional sample {absent}"
            );
        }
    }
}
