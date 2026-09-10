use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use futures::FutureExt;
use thiserror::Error;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactObjectBackend, ArtifactObjectFileError, ArtifactObjectReadOpenError,
    ArtifactObjectScanCursor, ArtifactObjectScanError, ArtifactObjectScannedEntry,
    ArtifactObjectStateV4, ArtifactReconcileTick, ArtifactStorageBackendV4, ArtifactWriter,
};
use crate::config::RequestArtifactConfig;
use crate::service::lifecycle::{TaskFailureCategory, TaskReporter, TaskTerminalGuard};
use cyder_database::{
    request_artifact::ArtifactLifecycleCursor, request_record::RequestRecordRepository,
    runtime::DatabaseRuntime,
};

pub(crate) struct ArtifactReconciler {
    database: Arc<DatabaseRuntime>,
    writer: Arc<ArtifactWriter>,
    backend: Arc<ArtifactObjectBackend>,
    staging_cursor: Option<Arc<Mutex<ArtifactObjectScanCursor>>>,
    final_cursor: Arc<Mutex<ArtifactObjectScanCursor>>,
    probe_cursor: Option<Arc<Mutex<ArtifactObjectScanCursor>>>,
    multipart_cursor: Option<Arc<Mutex<ArtifactObjectScanCursor>>>,
    database_cursor: Mutex<DatabaseCursorState>,
    batch_size: usize,
    orphan_grace_millis: i64,
    interval: Duration,
    cancellation: CancellationToken,
    worker: Mutex<Option<JoinHandle<()>>>,
    task_reporter: Option<TaskReporter>,
    terminal_guard: Option<TaskTerminalGuard>,
    #[cfg(test)]
    tick_notify: tokio::sync::Notify,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ArtifactReconcilerDrainReport {
    pub(crate) completed: bool,
    pub(crate) completed_count: usize,
    pub(crate) timed_out: bool,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
}

impl ArtifactReconciler {
    #[cfg(test)]
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        writer: Arc<ArtifactWriter>,
        backend: Arc<ArtifactObjectBackend>,
        config: &RequestArtifactConfig,
    ) -> Result<Self, ArtifactReconcilerError> {
        Self::new_inner(database, writer, backend, config, None)
    }

    pub(crate) fn new_with_task_reporter(
        database: Arc<DatabaseRuntime>,
        writer: Arc<ArtifactWriter>,
        backend: Arc<ArtifactObjectBackend>,
        config: &RequestArtifactConfig,
        task_reporter: TaskReporter,
    ) -> Result<Self, ArtifactReconcilerError> {
        Self::new_inner(database, writer, backend, config, Some(task_reporter))
    }

    fn new_inner(
        database: Arc<DatabaseRuntime>,
        writer: Arc<ArtifactWriter>,
        backend: Arc<ArtifactObjectBackend>,
        config: &RequestArtifactConfig,
        task_reporter: Option<TaskReporter>,
    ) -> Result<Self, ArtifactReconcilerError> {
        let orphan_grace_millis = i64::try_from(config.orphan_grace().as_millis())
            .map_err(|_| ArtifactReconcilerError::DurationOverflow)?;
        let (staging_cursor, probe_cursor, multipart_cursor) = match backend.storage_backend() {
            ArtifactStorageBackendV4::Local => (
                Some(Arc::new(Mutex::new(backend.staging_scan_cursor()?))),
                None,
                None,
            ),
            ArtifactStorageBackendV4::S3 => (
                None,
                Some(Arc::new(Mutex::new(backend.probe_scan_cursor()?))),
                Some(Arc::new(Mutex::new(backend.multipart_scan_cursor()?))),
            ),
        };
        let final_cursor = Arc::new(Mutex::new(backend.final_scan_cursor()));
        let terminal_guard = task_reporter.as_ref().map(TaskReporter::terminal_guard);
        Ok(Self {
            database,
            writer,
            staging_cursor,
            final_cursor,
            probe_cursor,
            multipart_cursor,
            backend,
            database_cursor: Mutex::new(DatabaseCursorState::default()),
            batch_size: config.reconcile_batch_size,
            orphan_grace_millis,
            interval: config.reconcile_interval(),
            cancellation: CancellationToken::new(),
            worker: Mutex::new(None),
            task_reporter,
            terminal_guard,
            #[cfg(test)]
            tick_notify: tokio::sync::Notify::new(),
        })
    }

    pub(crate) fn start(self: &Arc<Self>) {
        let mut worker = self
            .worker
            .lock()
            .expect("Artifact Reconciler worker mutex poisoned");
        if worker.is_some() {
            return;
        }
        let reconciler = Arc::clone(self);
        let task_reporter = self.task_reporter.clone();
        *worker = Some(tokio::spawn(supervise_reconciler_worker(
            async move {
                reconciler.tick(now_millis()).await;
                let mut interval = tokio::time::interval_at(
                    tokio::time::Instant::now() + reconciler.interval,
                    reconciler.interval,
                );
                loop {
                    tokio::select! {
                        biased;
                        () = reconciler.cancellation.cancelled() => break,
                        _ = interval.tick() => {
                            reconciler.tick(now_millis()).await;
                        },
                    }
                }
            },
            Arc::clone(&self.writer),
            task_reporter,
        )));
    }

    pub(crate) fn request_stop(&self) {
        if let Some(guard) = self.terminal_guard.as_ref() {
            guard.request_stop();
        }
        self.cancellation.cancel();
    }

    #[cfg(test)]
    pub(crate) async fn shutdown(&self) -> ArtifactReconcilerDrainReport {
        self.shutdown_until(tokio::time::Instant::now() + self.interval)
            .await
    }

    #[cfg(test)]
    async fn abort_worker_for_test(&self) {
        let worker = self
            .worker
            .lock()
            .expect("Artifact Reconciler worker mutex poisoned")
            .take();
        if let Some(worker) = worker {
            worker.abort();
            let result = worker.await;
            assert!(result.is_err(), "aborted reconciler should fail its Join");
            self.writer.mark_observation_degraded();
            if let Some(terminal_guard) = self.terminal_guard.as_ref() {
                terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
            }
        }
    }

    pub(crate) async fn shutdown_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> ArtifactReconcilerDrainReport {
        self.request_stop();
        let worker = self
            .worker
            .lock()
            .expect("Artifact Reconciler worker mutex poisoned")
            .take();
        if let Some(mut worker) = worker {
            let (result, timed_out, aborted) =
                match tokio::time::timeout_at(deadline, &mut worker).await {
                    Ok(result) => (Some(result), false, 0),
                    Err(_) => {
                        worker.abort();
                        (None, true, 1)
                    }
                };
            let unsupervised_join_failure = result.as_ref().is_some_and(Result::is_err)
                && self
                    .terminal_guard
                    .as_ref()
                    .is_none_or(|guard| !guard.stop_requested());
            if unsupervised_join_failure {
                self.writer.mark_observation_degraded();
            }
            if let Some(terminal_guard) = self.terminal_guard.as_ref() {
                if unsupervised_join_failure {
                    terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
                } else if result.is_some() {
                    terminal_guard.report_stopped();
                }
            }
            if timed_out {
                self.worker
                    .lock()
                    .expect("Artifact Reconciler worker mutex poisoned")
                    .replace(worker);
            }
            return ArtifactReconcilerDrainReport {
                completed: !timed_out,
                completed_count: usize::from(!timed_out),
                timed_out,
                aborted,
                unfinished: usize::from(timed_out),
            };
        }
        ArtifactReconcilerDrainReport {
            completed: true,
            completed_count: 1,
            ..ArtifactReconcilerDrainReport::default()
        }
    }

    pub(crate) async fn tick(&self, ran_at: i64) -> ArtifactReconcileTick {
        let mut tick = ArtifactReconcileTick {
            ran_at,
            ..ArtifactReconcileTick::default()
        };
        self.writer.probe_and_recover().await;
        if self.backend.storage_backend() == ArtifactStorageBackendV4::S3 {
            self.reconcile_probes(ran_at, &mut tick).await;
            self.reconcile_multipart(ran_at, &mut tick).await;
        } else {
            self.reconcile_staging(ran_at, &mut tick).await;
        }
        self.reconcile_final_orphans(ran_at, &mut tick).await;
        self.reconcile_present_rows(&mut tick).await;
        if tick.errors > 0 {
            self.writer.mark_observation_degraded();
            crate::warn_event!(
                "artifact.reconcile_tick_degraded",
                examined = tick.examined,
                deleted = tick.deleted,
                missing = tick.missing,
                corrupt = tick.corrupt,
                errors = tick.errors,
            );
        } else if tick.deleted > 0 || tick.missing > 0 || tick.corrupt > 0 {
            crate::debug_event!(
                "artifact.reconcile_tick_completed",
                examined = tick.examined,
                deleted = tick.deleted,
                missing = tick.missing,
                corrupt = tick.corrupt,
            );
        }
        tick.cursor_generation = self.cursor_generation().await;
        self.writer.record_reconcile_tick(tick);
        report_reconcile_task_tick(self.task_reporter.as_ref(), tick);
        #[cfg(test)]
        self.tick_notify.notify_one();
        tick
    }

    #[cfg(test)]
    async fn wait_for_passes(&self, expected: u64) {
        while self.writer.runtime_snapshot().reconcile_passes < expected {
            self.tick_notify.notified().await;
        }
    }

    async fn reconcile_staging(&self, ran_at: i64, tick: &mut ArtifactReconcileTick) {
        let Some(permit) = self.writer.acquire_blocking_permit().await else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let Some(cursor) = self.staging_cursor.as_ref().map(Arc::clone) else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let backend = Arc::clone(&self.backend);
        let writer = Arc::clone(&self.writer);
        let batch_size = self.batch_size;
        let grace = self.orphan_grace_millis;
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cursor = cursor
                .lock()
                .map_err(|_| ArtifactReconcilerError::CursorPoisoned)?;
            let batch = backend.scan_batch(&mut cursor, batch_size)?;
            let mut deleted = 0_u64;
            let mut errors = batch.unknown as u64;
            for entry in batch.entries {
                if let ArtifactObjectScannedEntry::Staging {
                    key,
                    modified_at_millis,
                } = entry
                    && is_stale(ran_at, modified_at_millis, grace)
                    && !writer.owns_artifact(key.request_id(), key.artifact_kind())
                {
                    match backend.remove_staging(&key) {
                        Ok(()) => deleted = deleted.saturating_add(1),
                        Err(error) => {
                            if let Some(error) = error.object_store_error() {
                                writer.record_backend_error(error);
                            }
                            errors = errors.saturating_add(1);
                        }
                    }
                }
            }
            Ok::<_, ArtifactReconcilerError>((batch.examined as u64, deleted, errors))
        })
        .await;
        match result {
            Ok(Ok((examined, deleted, errors))) => {
                tick.examined = tick.examined.saturating_add(examined);
                tick.deleted = tick.deleted.saturating_add(deleted);
                tick.errors = tick.errors.saturating_add(errors);
            }
            Ok(Err(error)) => {
                record_reconciler_error(&self.writer, &error);
                tick.errors = tick.errors.saturating_add(1);
            }
            Err(_) => tick.errors = tick.errors.saturating_add(1),
        }
    }

    async fn reconcile_final_orphans(&self, ran_at: i64, tick: &mut ArtifactReconcileTick) {
        let Some(permit) = self.writer.acquire_blocking_permit().await else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let cursor = Arc::clone(&self.final_cursor);
        let backend = Arc::clone(&self.backend);
        let batch_size = self.batch_size;
        let grace = self.orphan_grace_millis;
        let scanned = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cursor = cursor
                .lock()
                .map_err(|_| ArtifactReconcilerError::CursorPoisoned)?;
            let batch = backend.scan_batch(&mut cursor, batch_size)?;
            let candidates = batch
                .entries
                .into_iter()
                .filter_map(|entry| match entry {
                    ArtifactObjectScannedEntry::Final {
                        key,
                        modified_at_millis,
                    } if is_stale(ran_at, modified_at_millis, grace) => Some(key),
                    _ => None,
                })
                .collect::<Vec<_>>();
            Ok::<_, ArtifactReconcilerError>((
                batch.examined as u64,
                batch.unknown as u64,
                candidates,
            ))
        })
        .await;
        let (examined, errors, candidates) = match scanned {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                record_reconciler_error(&self.writer, &error);
                tick.errors = tick.errors.saturating_add(1);
                return;
            }
            Err(_) => {
                tick.errors = tick.errors.saturating_add(1);
                return;
            }
        };
        tick.examined = tick.examined.saturating_add(examined);
        tick.errors = tick.errors.saturating_add(errors);

        for key in candidates {
            if self
                .writer
                .owns_artifact(key.request_id(), key.artifact_kind())
            {
                continue;
            }
            let exists = RequestRecordRepository::final_artifact_reference_exists(
                &self.database,
                key.request_id(),
                key.artifact_kind(),
            )
            .await;
            match exists {
                Ok(true) => continue,
                Err(_) => {
                    tick.errors = tick.errors.saturating_add(1);
                    continue;
                }
                Ok(false) => {}
            }
            let Some(permit) = self.writer.acquire_blocking_permit().await else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let backend = Arc::clone(&self.backend);
            match tokio::task::spawn_blocking(move || {
                let _permit = permit;
                backend.remove_final(&key)
            })
            .await
            {
                Ok(Ok(())) => tick.deleted = tick.deleted.saturating_add(1),
                Ok(Err(ArtifactObjectFileError::NotFound)) => {}
                Ok(Err(error)) => {
                    if let Some(error) = error.object_store_error() {
                        self.writer.record_backend_error(error);
                    }
                    tick.errors = tick.errors.saturating_add(1);
                }
                Err(_) => tick.errors = tick.errors.saturating_add(1),
            }
        }
    }

    async fn reconcile_probes(&self, ran_at: i64, tick: &mut ArtifactReconcileTick) {
        let Some(cursor) = self.probe_cursor.as_ref().map(Arc::clone) else {
            return;
        };
        let Some(permit) = self.writer.acquire_blocking_permit().await else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let backend = Arc::clone(&self.backend);
        let writer = Arc::clone(&self.writer);
        let batch_size = self.batch_size;
        let grace = self.orphan_grace_millis;
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cursor = cursor
                .lock()
                .map_err(|_| ArtifactReconcilerError::CursorPoisoned)?;
            let batch = backend.scan_batch(&mut cursor, batch_size)?;
            let mut deleted = 0_u64;
            let mut errors = batch.unknown as u64;
            for entry in batch.entries {
                if let ArtifactObjectScannedEntry::Probe {
                    key,
                    modified_at_millis,
                } = entry
                    && is_stale(ran_at, modified_at_millis, grace)
                {
                    match backend.remove_probe(&key) {
                        Ok(()) | Err(ArtifactObjectFileError::NotFound) => {
                            deleted = deleted.saturating_add(1)
                        }
                        Err(error) => {
                            if let Some(error) = error.object_store_error() {
                                writer.record_backend_error(error);
                            }
                            errors = errors.saturating_add(1);
                        }
                    }
                }
            }
            Ok::<_, ArtifactReconcilerError>((batch.examined as u64, deleted, errors))
        })
        .await;
        apply_blocking_counts(tick, result, &self.writer);
    }

    async fn reconcile_multipart(&self, ran_at: i64, tick: &mut ArtifactReconcileTick) {
        let Some(cursor) = self.multipart_cursor.as_ref().map(Arc::clone) else {
            return;
        };
        let Some(permit) = self.writer.acquire_blocking_permit().await else {
            tick.errors = tick.errors.saturating_add(1);
            return;
        };
        let backend = Arc::clone(&self.backend);
        let writer = Arc::clone(&self.writer);
        let batch_size = self.batch_size;
        let grace = self.orphan_grace_millis;
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cursor = cursor
                .lock()
                .map_err(|_| ArtifactReconcilerError::CursorPoisoned)?;
            let batch = backend.scan_batch(&mut cursor, batch_size)?;
            let mut deleted = 0_u64;
            let mut errors = batch.unknown as u64;
            for entry in batch.entries {
                if let ArtifactObjectScannedEntry::Multipart {
                    business,
                    upload,
                    initiated_at_millis,
                } = entry
                    && is_stale(ran_at, initiated_at_millis, grace)
                    && !writer.owns_artifact(business.request_id(), business.artifact_kind())
                {
                    match backend.abort_multipart(upload) {
                        Ok(()) | Err(ArtifactObjectFileError::NotFound) => {
                            deleted = deleted.saturating_add(1)
                        }
                        Err(error) => {
                            if let Some(error) = error.object_store_error() {
                                writer.record_backend_error(error);
                            }
                            errors = errors.saturating_add(1);
                        }
                    }
                }
            }
            Ok::<_, ArtifactReconcilerError>((batch.examined as u64, deleted, errors))
        })
        .await;
        apply_blocking_counts(tick, result, &self.writer);
    }

    async fn reconcile_present_rows(&self, tick: &mut ArtifactReconcileTick) {
        let cursor = self
            .database_cursor
            .lock()
            .expect("Artifact database cursor mutex poisoned")
            .cursor
            .clone();
        let rows = match RequestRecordRepository::list_present_artifacts(
            &self.database,
            cursor,
            self.batch_size,
        )
        .await
        {
            Ok(rows) => rows,
            Err(_) => {
                tick.errors = tick.errors.saturating_add(1);
                return;
            }
        };
        tick.examined = tick.examined.saturating_add(rows.len() as u64);
        {
            let mut cursor = self
                .database_cursor
                .lock()
                .expect("Artifact database cursor mutex poisoned");
            if rows.len() < self.batch_size {
                cursor.cursor = None;
                cursor.generation = cursor.generation.saturating_add(1);
            } else if let Some(last) = rows.last() {
                cursor.cursor = Some(ArtifactLifecycleCursor {
                    request_record_id: last.artifact.request_record_id,
                    artifact_kind: last.artifact.initial_manifest.artifact_kind(),
                });
            }
        }

        for row in rows {
            let manifest = &row.artifact.initial_manifest;
            if manifest.storage_backend() != Some(self.backend.storage_backend()) {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            }
            let Some(stored_size) = manifest
                .stored_size_bytes()
                .and_then(|value| u64::try_from(value).ok())
            else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let Some(object_key) = manifest.object_key() else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let artifact_kind = manifest.artifact_kind();
            let Some(permit) = self.writer.acquire_blocking_permit().await else {
                tick.errors = tick.errors.saturating_add(1);
                continue;
            };
            let backend = Arc::clone(&self.backend);
            let request_id = row.request_id.clone();
            let object_key = object_key.clone();
            let presence = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                backend.head(request_id, artifact_kind, &object_key, stored_size)
            })
            .await;
            let transition = match presence {
                Ok(Ok(())) => continue,
                Ok(Err(ArtifactObjectReadOpenError::NotFound)) => {
                    Some((ArtifactObjectStateV4::Missing, ReconcileTransition::Missing))
                }
                Ok(Err(
                    ArtifactObjectReadOpenError::SizeMismatch
                    | ArtifactObjectReadOpenError::SizeInvalid
                    | ArtifactObjectReadOpenError::KeyInvalid,
                )) => Some((ArtifactObjectStateV4::Corrupt, ReconcileTransition::Corrupt)),
                Ok(Err(ArtifactObjectReadOpenError::Storage(error))) => {
                    tick.errors = tick.errors.saturating_add(1);
                    self.writer.record_backend_error(error);
                    None
                }
                Err(_) => {
                    tick.errors = tick.errors.saturating_add(1);
                    self.writer.mark_storage_degraded();
                    None
                }
            };
            let Some((next_state, transition)) = transition else {
                continue;
            };
            match RequestRecordRepository::transition_artifact_state(
                &self.database,
                &row.request_id,
                manifest.artifact_kind(),
                ArtifactObjectStateV4::Present,
                next_state,
                tick.ran_at,
            )
            .await
            {
                Ok(true) => match transition {
                    ReconcileTransition::Missing => tick.missing = tick.missing.saturating_add(1),
                    ReconcileTransition::Corrupt => tick.corrupt = tick.corrupt.saturating_add(1),
                },
                Ok(false) => {}
                Err(_) => tick.errors = tick.errors.saturating_add(1),
            }
        }
    }

    async fn cursor_generation(&self) -> u64 {
        let staging = self.staging_cursor.as_ref().map_or(0, |cursor| {
            cursor
                .lock()
                .expect("Artifact staging cursor mutex poisoned")
                .generation()
        });
        let final_generation = self
            .final_cursor
            .lock()
            .expect("Artifact final cursor mutex poisoned")
            .generation();
        let probe_generation = self.probe_cursor.as_ref().map_or(0, |cursor| {
            cursor
                .lock()
                .expect("Artifact probe cursor mutex poisoned")
                .generation()
        });
        let multipart_generation = self.multipart_cursor.as_ref().map_or(0, |cursor| {
            cursor
                .lock()
                .expect("Artifact multipart cursor mutex poisoned")
                .generation()
        });
        let database = self
            .database_cursor
            .lock()
            .expect("Artifact database cursor mutex poisoned")
            .generation;
        staging
            .max(final_generation)
            .max(probe_generation)
            .max(multipart_generation)
            .max(database)
    }
}

fn report_reconcile_task_tick(reporter: Option<&TaskReporter>, tick: ArtifactReconcileTick) {
    if let Some(reporter) = reporter {
        if tick.errors == 0 {
            reporter.tick_succeeded();
        } else {
            reporter.tick_failed();
        }
    }
}

async fn supervise_reconciler_worker<F>(
    worker: F,
    writer: Arc<ArtifactWriter>,
    task_reporter: Option<TaskReporter>,
) where
    F: std::future::Future<Output = ()> + Send,
{
    if let Some(reporter) = task_reporter.as_ref() {
        reporter.entered_run_body();
    }
    let panicked = AssertUnwindSafe(worker).catch_unwind().await.is_err();
    let stop_requested = task_reporter
        .as_ref()
        .is_some_and(TaskReporter::stop_requested);
    if panicked {
        writer.mark_observation_degraded();
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic);
        }
        crate::error_event!("artifact.reconciler_worker_panicked");
    } else if task_reporter.is_some() && !stop_requested {
        writer.mark_observation_degraded();
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::UnexpectedReturn);
        }
        crate::error_event!("artifact.reconciler_worker_returned");
    }
}

#[derive(Default)]
struct DatabaseCursorState {
    cursor: Option<ArtifactLifecycleCursor>,
    generation: u64,
}

enum ReconcileTransition {
    Missing,
    Corrupt,
}

fn is_stale(now: i64, modified_at: i64, grace: i64) -> bool {
    now.checked_sub(modified_at).is_some_and(|age| age > grace)
}

fn apply_blocking_counts(
    tick: &mut ArtifactReconcileTick,
    result: Result<Result<(u64, u64, u64), ArtifactReconcilerError>, tokio::task::JoinError>,
    writer: &ArtifactWriter,
) {
    match result {
        Ok(Ok((examined, deleted, errors))) => {
            tick.examined = tick.examined.saturating_add(examined);
            tick.deleted = tick.deleted.saturating_add(deleted);
            tick.errors = tick.errors.saturating_add(errors);
        }
        Ok(Err(error)) => {
            record_reconciler_error(writer, &error);
            tick.errors = tick.errors.saturating_add(1);
        }
        Err(_) => tick.errors = tick.errors.saturating_add(1),
    }
}

fn record_reconciler_error(writer: &ArtifactWriter, error: &ArtifactReconcilerError) {
    if let ArtifactReconcilerError::Scan(error) = error
        && let Some(error) = error.object_store_error()
    {
        writer.record_backend_error(error);
    }
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactReconcilerError {
    #[error("Artifact reconcile duration cannot be represented")]
    DurationOverflow,
    #[error("Artifact reconcile cursor lock is unavailable")]
    CursorPoisoned,
    #[error(transparent)]
    Scan(#[from] ArtifactObjectScanError),
}

#[cfg(test)]
mod tests;
