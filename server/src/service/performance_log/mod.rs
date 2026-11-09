//! Instance-owned, bounded, degradable JSONL writer. Business callers only
//! serialize closed metadata and try admission; filesystem work stays here.
pub(crate) mod client;
pub(crate) mod event;
pub(crate) mod export;
pub(crate) mod storage;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod trace;

use crate::{
    config::PerformanceLogConfig,
    service::lifecycle::{TaskFailureCategory, TaskReporter, TaskTerminalGuard},
};
use event::{CollectorMetadata, LossCounts, MAX_BUFFERED_BYTES, MAX_DETAILS, StoredEvent};
pub(crate) use event::{
    EventKind, EventSource, Operation, Outcome, PerformanceEvent, Stage, StageTiming,
};
use futures::FutureExt;
use std::{
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{RwLock, mpsc},
    time::Instant as Deadline,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum CollectorState {
    Disabled,
    Starting,
    Running,
    Degraded,
    Stopping,
    Stopped,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct PerformanceLogSnapshot {
    pub enabled: bool,
    pub state: CollectorState,
    pub instance_id: Uuid,
    pub boot_id: Uuid,
    pub queue_depth: usize,
    pub buffered_bytes: usize,
    pub queue_high_water: usize,
    pub bytes_high_water: usize,
    pub enqueued: u64,
    pub flushed: u64,
    pub losses: LossCounts,
    pub io_failures: u64,
    pub tail_loss_unknown: bool,
    pub disk_bytes: u64,
    pub files: usize,
    pub oldest_file_ms: Option<i64>,
    pub newest_file_ms: Option<i64>,
}

struct Shared {
    state: Mutex<PerformanceLogSnapshot>,
    reporter: TaskReporter,
    last_diagnostic: Mutex<Option<Instant>>,
    last_slow_diagnostic: Mutex<Option<Instant>>,
}

impl Shared {
    fn diagnostic(&self) {
        let mut last = self.last_diagnostic.lock().unwrap();
        let now = Instant::now();
        if last.is_none_or(|time| now.duration_since(time) >= Duration::from_secs(60)) {
            *last = Some(now);
            let state = self.state.lock().unwrap();
            crate::warn_event!(
                "performance_log.collection_degraded",
                error_category = "bounded_queue_or_file_io",
                io_failures = state.io_failures,
                queue_full = state.losses.queue_full,
                io_unconfirmed = state.losses.io_unconfirmed
            );
        }
    }
    fn release(&self, bytes: usize) {
        let mut state = self.state.lock().unwrap();
        state.queue_depth = state.queue_depth.saturating_sub(1);
        state.buffered_bytes = state.buffered_bytes.saturating_sub(bytes);
    }
    fn io_failed(&self, unconfirmed: u64) {
        {
            let mut state = self.state.lock().unwrap();
            state.state = CollectorState::Degraded;
            state.io_failures = state.io_failures.saturating_add(1);
            state.losses.io_unconfirmed = state.losses.io_unconfirmed.saturating_add(unconfirmed);
            state.tail_loss_unknown = true;
        }
        self.reporter.tick_failed();
        self.diagnostic();
    }
    fn flushed(&self, count: u64) {
        let mut state = self.state.lock().unwrap();
        state.flushed = state.flushed.saturating_add(count);
    }
    fn inventory(&self, inventory: storage::FileInventory) {
        let mut state = self.state.lock().unwrap();
        state.disk_bytes = inventory.bytes;
        state.files = inventory.files;
        state.oldest_file_ms = inventory.oldest_ms;
        state.newest_file_ms = inventory.newest_ms;
    }
}

pub(crate) struct PerformanceLog {
    config: PerformanceLogConfig,
    root: PathBuf,
    sender: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    worker: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    terminal: TaskTerminalGuard,
    shared: Arc<Shared>,
    client_admission: Mutex<client::ClientAdmission>,
    pub(crate) file_boundary: Arc<RwLock<()>>,
    pub(super) export_slot: Arc<tokio::sync::Semaphore>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PerformanceDrainReport {
    pub completed: bool,
    pub completed_count: usize,
    pub timed_out: bool,
    pub aborted: usize,
    pub unfinished: usize,
    pub gaps: u64,
}

impl PerformanceLog {
    pub(crate) async fn new(
        root: PathBuf,
        config: PerformanceLogConfig,
        reporter: TaskReporter,
    ) -> Self {
        config
            .validate()
            .expect("performance settings validated before runtime startup");
        let instance = if config.enabled {
            storage::instance_id(&root)
                .await
                .unwrap_or_else(|_| Uuid::new_v4())
        } else {
            Uuid::new_v4()
        };
        let boot = Uuid::new_v4();
        if export::cleanup_temporary(&root).await.is_err() {
            crate::warn_event!(
                "performance_log.export_cleanup_failed",
                error_category = "temporary_directory"
            );
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(PerformanceLogSnapshot {
                enabled: config.enabled,
                state: if config.enabled {
                    CollectorState::Starting
                } else {
                    CollectorState::Disabled
                },
                instance_id: instance,
                boot_id: boot,
                queue_depth: 0,
                buffered_bytes: 0,
                queue_high_water: 0,
                bytes_high_water: 0,
                enqueued: 0,
                flushed: 0,
                losses: Default::default(),
                io_failures: 0,
                tail_loss_unknown: true,
                disk_bytes: 0,
                files: 0,
                oldest_file_ms: None,
                newest_file_ms: None,
            }),
            reporter: reporter.clone(),
            last_diagnostic: Mutex::new(None),
            last_slow_diagnostic: Mutex::new(None),
        });
        let terminal = reporter.terminal_guard();
        let file_boundary = Arc::new(RwLock::new(()));
        let (sender, worker) = if config.enabled {
            let (sender, receiver) = mpsc::channel(config.queue_capacity);
            let worker_shared = Arc::clone(&shared);
            let worker_terminal = terminal.clone();
            let worker_root = root.clone();
            let worker_config = config.clone();
            let boundary = Arc::clone(&file_boundary);
            let worker = tokio::spawn(async move {
                reporter.entered_run_body();
                let result = AssertUnwindSafe(run(
                    receiver,
                    worker_root,
                    worker_config,
                    worker_shared,
                    boundary,
                ))
                .catch_unwind()
                .await;
                match result {
                    Ok(()) => {
                        worker_terminal.report_terminal(TaskFailureCategory::UnexpectedReturn);
                    }
                    Err(_) => {
                        worker_terminal.report_terminal(TaskFailureCategory::Panic);
                    }
                }
            });
            (Some(sender), Some(worker))
        } else {
            (None, None)
        };
        Self {
            config,
            root,
            sender: Mutex::new(sender),
            worker: tokio::sync::Mutex::new(worker),
            terminal,
            shared,
            client_admission: Mutex::new(Default::default()),
            file_boundary,
            export_slot: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    pub(crate) fn config(&self) -> &PerformanceLogConfig {
        &self.config
    }
    #[cfg(test)]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    pub(crate) fn snapshot(&self) -> PerformanceLogSnapshot {
        self.shared.state.lock().unwrap().clone()
    }

    pub(crate) fn record(&self, mut event: PerformanceEvent) -> bool {
        if !self.config.enabled {
            return false;
        }
        let slow = event.duration_us / 1000 >= self.config.slow_request_ms
            || event.outcome != Outcome::Success
            || event
                .max_sql_duration_us
                .is_some_and(|us| us / 1000 >= self.config.slow_database_ms)
            || (event.kind == EventKind::DatabaseCompletion
                && event.duration_us / 1000 >= self.config.slow_database_ms);
        if slow {
            let mut last = self.shared.last_slow_diagnostic.lock().unwrap();
            let now = Instant::now();
            if last.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(60)) {
                *last = Some(now);
                crate::warn_event!(
                    "performance_log.slow_or_failed_operation",
                    source = format!("{:?}", event.source),
                    operation = format!("{:?}", event.operation),
                    outcome = format!("{:?}", event.outcome),
                    elapsed_us = event.duration_us,
                    database_pending_operations = event.database_pending_operations
                );
            }
        }
        // Keep the bounded Writer timings in the existing transaction summary.
        let writer_phase = event.source == EventSource::Server
            && event.kind == EventKind::Background
            && event.operation == Operation::TerminalPersistence
            && event.stages.iter().any(|timing| {
                matches!(
                    timing.stage,
                    Stage::WriterAdmission
                        | Stage::WriterByteWait
                        | Stage::TerminalPreparationWait
                        | Stage::ArtifactWait
                        | Stage::TerminalBuild
                        | Stage::WriterQueue
                )
            });
        let retain_details = slow
            || writer_phase
            || (event.source == EventSource::Client && event.kind == EventKind::Page);
        let omitted =
            event
                .stages
                .len()
                .saturating_sub(if retain_details { MAX_DETAILS } else { 0 });
        event
            .stages
            .truncate(if retain_details { MAX_DETAILS } else { 0 });
        let snapshot = self.snapshot();
        let bytes = event::encode(&stored(&event, &snapshot, &self.config, omitted, None));
        let sender = self.sender.lock().unwrap();
        let mut state = self.shared.state.lock().unwrap();
        let admitted = match (&*sender, bytes) {
            (None, _) => {
                state.losses.after_close = state.losses.after_close.saturating_add(1);
                false
            }
            (_, None) => {
                state.losses.invalid_event = state.losses.invalid_event.saturating_add(1);
                false
            }
            (Some(sender), Some(bytes)) => {
                let size = bytes.len();
                if state.buffered_bytes.saturating_add(size) > MAX_BUFFERED_BYTES {
                    state.losses.byte_limit = state.losses.byte_limit.saturating_add(1);
                    false
                } else if state.queue_depth >= self.config.queue_capacity
                    || sender.try_send(bytes).is_err()
                {
                    state.losses.queue_full = state.losses.queue_full.saturating_add(1);
                    false
                } else {
                    state.queue_depth += 1;
                    state.buffered_bytes += size;
                    state.enqueued = state.enqueued.saturating_add(1);
                    state.queue_high_water = state.queue_high_water.max(state.queue_depth);
                    state.bytes_high_water = state.bytes_high_water.max(state.buffered_bytes);
                    true
                }
            }
        };
        drop(state);
        drop(sender);
        if !admitted {
            self.shared.diagnostic();
        }
        admitted
    }

    pub(crate) fn stop_accepting(&self) {
        let mut sender = self.sender.lock().unwrap();
        if sender.is_some() {
            self.terminal.request_stop();
            self.shared.state.lock().unwrap().state = CollectorState::Stopping;
            // Publish STOPPING before closing ingress. Otherwise the writer
            // can finish on another executor and get overwritten after STOPPED.
            sender.take();
        }
    }

    pub(crate) async fn close_and_drain_until(&self, deadline: Deadline) -> PerformanceDrainReport {
        self.stop_accepting();
        let Ok(mut owner) = tokio::time::timeout_at(deadline, self.worker.lock()).await else {
            return PerformanceDrainReport {
                timed_out: true,
                unfinished: 1,
                ..Default::default()
            };
        };
        let mut report = PerformanceDrainReport::default();
        if let Some(worker) = owner.as_mut() {
            match tokio::time::timeout_at(deadline, &mut *worker).await {
                Ok(Ok(())) => {
                    owner.take();
                    report.completed = true;
                    report.completed_count = 1;
                }
                Ok(Err(_)) => {
                    owner.take();
                    self.terminal
                        .report_terminal(TaskFailureCategory::JoinFailed);
                    report.unfinished = 1;
                }
                Err(_) => {
                    // Keep the JoinHandle with this owner. Do not await beyond
                    // the global deadline or claim a forced abort drained files.
                    worker.abort();
                    self.terminal
                        .report_terminal(TaskFailureCategory::JoinFailed);
                    report.timed_out = true;
                    report.aborted = 1;
                    report.unfinished = 1;
                    let mut state = self.shared.state.lock().unwrap();
                    state.tail_loss_unknown = true;
                    state.losses.shutdown_unconfirmed = state.queue_depth as u64;
                    state.state = CollectorState::Degraded;
                }
            }
        } else {
            report.completed = true;
        }
        let state = self.snapshot();
        report.gaps = state
            .losses
            .queue_full
            .saturating_add(state.losses.byte_limit)
            .saturating_add(state.losses.invalid_event)
            .saturating_add(state.losses.io_unconfirmed)
            .saturating_add(state.losses.shutdown_unconfirmed);
        report
    }
}

fn stored<'a>(
    event: &'a PerformanceEvent,
    snapshot: &PerformanceLogSnapshot,
    config: &PerformanceLogConfig,
    omitted: usize,
    collector: Option<CollectorMetadata<'a>>,
) -> StoredEvent<'a> {
    StoredEvent {
        build_version: env!("CARGO_PKG_VERSION"),
        instance_id: snapshot.instance_id,
        boot_id: snapshot.boot_id,
        utc_ms: chrono::Utc::now().timestamp_millis(),
        source: event.source,
        kind: event.kind,
        operation: event.operation,
        correlation_id: event.correlation_id,
        parent_id: event.parent_id,
        server_correlation_id: event.server_correlation_id,
        user_id: event.user_id,
        reported_client_loss: event.reported_client_loss,
        reported_client_loss_unconfirmed: event.reported_client_loss_unconfirmed,
        reported_client_loss_saturated: event.reported_client_loss_saturated,
        outcome: event.outcome,
        duration_us: event.duration_us,
        query_span_ms: event.query_span_ms,
        filter_kinds: event.filter_kinds,
        page_size: event.page_size,
        returned_rows: event.returned_rows,
        sql_count: event.sql_count,
        sql_duration_us: event.sql_duration_us,
        database_pending_operations: event.database_pending_operations,
        max_sql_duration_us: event.max_sql_duration_us,
        sql_error_count: event.sql_error_count,
        overlapping_sql: event.overlapping_sql,
        database_operation_id: event.database_operation_id,
        completed_after_caller: event.completed_after_caller,
        database_backend: event.database_backend,
        slow_database: event
            .max_sql_duration_us
            .is_some_and(|us| us / 1000 >= config.slow_database_ms)
            || (event.kind == EventKind::DatabaseCompletion
                && event.duration_us / 1000 >= config.slow_database_ms),
        stages: &event.stages,
        omitted_stages: omitted,
        unavailable_stages: if event.source == EventSource::Server
            && matches!(
                event.kind,
                EventKind::Request | EventKind::Background | EventKind::DatabaseCompletion
            )
            && !event.stages.is_empty()
        {
            [
                Stage::Admission,
                Stage::DatabaseQueue,
                Stage::Connection,
                Stage::Sql,
                Stage::Decode,
                Stage::Aggregate,
                Stage::Sort,
                Stage::Serialize,
                Stage::SourceAssembly,
                Stage::WriterAdmission,
                Stage::WriterByteWait,
                Stage::TerminalPreparationWait,
                Stage::ArtifactWait,
                Stage::TerminalBuild,
                Stage::WriterQueue,
            ]
            .into_iter()
            .filter(|stage| !event.stages.iter().any(|timing| timing.stage == *stage))
            .collect()
        } else {
            Vec::new()
        },
        collector,
    }
}

fn control(shared: &Shared, config: &PerformanceLogConfig, kind: EventKind) -> Vec<u8> {
    let snapshot = shared.state.lock().unwrap().clone();
    let mut event = PerformanceEvent::summary(Operation::Collector, 0, Outcome::Success);
    event.kind = kind;
    let metadata = CollectorMetadata {
        settings: config,
        losses: snapshot.losses,
        previous_boot_tail_loss_unknown: true,
        phase_durations_may_overlap: true,
        sql_duration_is_database_cpu: false,
        returned_rows_is_scanned_rows: false,
    };
    event::encode(&stored(&event, &snapshot, config, 0, Some(metadata)))
        .expect("bounded collector control record")
}

async fn run(
    mut receiver: mpsc::Receiver<Vec<u8>>,
    root: PathBuf,
    config: PerformanceLogConfig,
    shared: Arc<Shared>,
    boundary: Arc<RwLock<()>>,
) {
    let boot = shared.state.lock().unwrap().boot_id;
    let mut storage = None;
    let mut saved_losses = LossCounts::default();
    let mut interval = tokio::time::interval(Duration::from_millis(config.flush_interval_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let record = tokio::select! { biased;
            _ = interval.tick() => None,
            record = receiver.recv() => match record { Some(record) => Some(record), None => break },
        };
        let now = chrono::Utc::now().timestamp_millis();
        if storage.is_none() {
            match storage::Storage::new(root.clone(), config.clone(), boot, Arc::clone(&boundary))
                .await
            {
                Ok(value) => storage = Some(value),
                Err(_) => {
                    if let Some(record) = &record {
                        shared.release(record.len());
                    }
                    shared.io_failed(u64::from(record.is_some()));
                    continue;
                }
            }
        }
        let sink = storage.as_mut().unwrap();
        let mut current_counted = false;
        let result: std::io::Result<()> = async {
            if sink.needs_rotation(now, record.as_ref().map_or(0, Vec::len)) {
                // Credit a completed flush independently of a later file-open
                // failure; an accepted record not appended yet remains unknown.
                shared.flushed(sink.flush().await?);
                let flushed = sink
                    .rotate(now, &control(&shared, &config, EventKind::Boot))
                    .await?;
                shared.flushed(flushed);
            }
            if let Some(record) = &record {
                current_counted = true;
                sink.append(record).await?;
                if sink.over_space_limit() {
                    sink.prune(now).await?;
                }
            } else {
                let current_losses = shared.state.lock().unwrap().losses;
                if current_losses != saved_losses {
                    sink.append_control(&control(&shared, &config, EventKind::Loss))
                        .await?;
                    saved_losses = current_losses;
                }
                let flushed = sink.flush().await?;
                shared.flushed(flushed);
                shared.inventory(sink.prune(now).await?);
            }
            Ok(())
        }
        .await;
        if let Some(record) = &record {
            shared.release(record.len());
        }
        if result.is_err() {
            shared.io_failed(
                sink.unflushed
                    .saturating_add(u64::from(record.is_some() && !current_counted)),
            );
            storage = None;
        } else {
            let mut state = shared.state.lock().unwrap();
            if state.state != CollectorState::Stopping {
                state.state = CollectorState::Running;
            }
            drop(state);
            shared.reporter.tick_succeeded();
        }
    }
    if let Some(mut sink) = storage {
        let result: std::io::Result<()> = async {
            sink.append_control(&control(&shared, &config, EventKind::Shutdown))
                .await?;
            shared.flushed(sink.flush().await?);
            shared.inventory(sink.prune(chrono::Utc::now().timestamp_millis()).await?);
            Ok(())
        }
        .await;
        if result.is_err() {
            shared.io_failed(sink.unflushed);
        }
    }
    shared.state.lock().unwrap().state = CollectorState::Stopped;
}

impl Drop for PerformanceLog {
    fn drop(&mut self) {
        self.sender.get_mut().unwrap().take();
        if let Some(worker) = self.worker.get_mut().as_ref() {
            worker.abort();
        }
    }
}
