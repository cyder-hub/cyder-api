use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, mpsc as std_mpsc},
    thread,
    time::Duration,
};

use bytes::Bytes;
use chrono::Utc;
use rand::Rng;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactCaptureCompletion, ArtifactCaptureHandle, ArtifactCaptureRequestPartsV2,
    ArtifactCaptureRequestV2, ArtifactFailureCodeV2, ArtifactInitialManifestV2,
    ArtifactRuntimeLifecycle, ArtifactRuntimeSnapshot, ArtifactStore,
    CompleteArtifactManifestInputV2, FailedArtifactManifestInputV2,
    local::{
        LocalArtifactRoot, LocalArtifactWriteError, LocalArtifactWriteSuccess,
        LocalFilesystemCapacity,
    },
};
use crate::{config::RequestArtifactConfig, service::request_evidence::RequestRecordId};

pub(crate) struct ArtifactWriter {
    sender: Mutex<Option<mpsc::Sender<ArtifactSubmission>>>,
    dispatcher: Mutex<Option<JoinHandle<()>>>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    worker_capacity: Arc<Semaphore>,
    force_shutdown: CancellationToken,
    pub(super) root: Arc<LocalArtifactRoot>,
    shared: Arc<ArtifactWriterShared>,
    completion_timeout: Duration,
    shutdown_drain_timeout: Duration,
}

impl ArtifactWriter {
    pub(crate) async fn start(root: Arc<LocalArtifactRoot>, config: RequestArtifactConfig) -> Self {
        Self::start_inner(
            root,
            config,
            #[cfg(test)]
            Arc::new(NoopArtifactWorkerHook),
        )
        .await
    }

    async fn start_inner(
        root: Arc<LocalArtifactRoot>,
        config: RequestArtifactConfig,
        #[cfg(test)] worker_hook: Arc<dyn ArtifactWorkerHook>,
    ) -> Self {
        let worker_capacity = Arc::new(Semaphore::new(config.worker_concurrency));
        let shared = Arc::new(ArtifactWriterShared::new(
            &config,
            root.unknown_root_entries() > 0,
        ));
        let initial_probe =
            run_capacity_probe(Arc::clone(&root), Arc::clone(&worker_capacity)).await;
        shared.apply_probe(initial_probe, true);

        let (sender, receiver) = mpsc::channel(config.queue_capacity);
        let force_shutdown = CancellationToken::new();
        let completion_timeout = Duration::from_secs(config.completion_timeout_seconds);
        let blocking_executor = Arc::new(ArtifactBlockingExecutor::new(config.worker_concurrency));
        let dispatcher = tokio::spawn(run_dispatcher(
            receiver,
            Arc::clone(&worker_capacity),
            Arc::clone(&blocking_executor),
            force_shutdown.clone(),
            Arc::clone(&shared),
            Arc::clone(&root),
            #[cfg(test)]
            Arc::clone(&worker_hook),
        ));

        Self {
            sender: Mutex::new(Some(sender)),
            dispatcher: Mutex::new(Some(dispatcher)),
            blocking_executor,
            worker_capacity,
            force_shutdown,
            root,
            shared,
            completion_timeout,
            shutdown_drain_timeout: Duration::from_secs(config.shutdown_drain_timeout_seconds),
        }
    }

    pub(crate) async fn probe_and_recover(&self) {
        let result =
            run_capacity_probe(Arc::clone(&self.root), Arc::clone(&self.worker_capacity)).await;
        self.shared.apply_probe(result, false);
    }

    #[cfg(test)]
    pub(crate) fn capture(&self, request: ArtifactCaptureRequestV2) -> ArtifactCaptureHandle {
        self.capture_inner(request, None)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV2> {
        match self.shared.try_reserve_plaintext(plaintext_bytes) {
            Ok(reservation) => Ok(reservation),
            Err(code) => {
                self.shared.record_failure(code);
                Err(code)
            }
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequestV2,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        self.capture_inner(request, Some(reservation))
    }

    pub(crate) fn runtime_snapshot(&self) -> ArtifactRuntimeSnapshot {
        self.shared.snapshot()
    }

    pub(crate) fn owns_artifact(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKindV2,
    ) -> bool {
        self.shared.owns_artifact(request_id, artifact_kind)
    }

    pub(crate) async fn acquire_blocking_permit(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.worker_capacity).acquire_owned().await.ok()
    }

    pub(crate) fn mark_storage_degraded(&self) {
        self.shared.mark_degraded();
    }

    pub(crate) fn mark_observation_degraded(&self) {
        self.shared.mark_observation_degraded();
    }

    pub(crate) fn record_reconcile_tick(&self, tick: ArtifactReconcileTick) {
        self.shared.record_reconcile_tick(tick);
    }

    pub(crate) async fn close_and_drain(&self) {
        self.shared.begin_draining();
        self.sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .take();
        let dispatcher = self
            .dispatcher
            .lock()
            .expect("Artifact Writer dispatcher mutex poisoned")
            .take();
        let Some(mut dispatcher) = dispatcher else {
            self.shared.mark_closed();
            return;
        };

        if tokio::time::timeout(self.shutdown_drain_timeout, &mut dispatcher)
            .await
            .is_err()
        {
            self.force_shutdown.cancel();
            let _ = dispatcher.await;
        }
        self.blocking_executor.close();
        self.shared.mark_closed();
    }

    fn capture_inner(
        &self,
        request: ArtifactCaptureRequestV2,
        plaintext_reservation: Option<ArtifactPlaintextReservation>,
    ) -> ArtifactCaptureHandle {
        let parts = request.into_parts();
        let metadata = CaptureMetadata::from_parts(&parts);
        let Some(sender) = self
            .sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .as_ref()
            .cloned()
        else {
            return self.ready_failure(metadata, ArtifactFailureCodeV2::WriterUnavailable);
        };

        if !self.shared.is_accepting() {
            return self.ready_failure(metadata, ArtifactFailureCodeV2::WriterUnavailable);
        }

        let item_permit = match Arc::clone(&self.shared.item_capacity).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCodeV2::ItemCapacityExhausted);
            }
        };
        let disk_reservation = match gzip_worst_case_reservation(parts.body.len()) {
            Some(value) => value,
            None => {
                return self.ready_failure(metadata, ArtifactFailureCodeV2::DiskReserveExhausted);
            }
        };
        let mut plaintext_reservation = match plaintext_reservation {
            Some(reservation) => reservation,
            None => match self.shared.try_reserve_plaintext(parts.body.len()) {
                Ok(reservation) => reservation,
                Err(code) => return self.ready_failure(metadata, code),
            },
        };
        if let Err(error) = plaintext_reservation.shrink_to(parts.body.len()) {
            let code = match error {
                ArtifactPlaintextReservationError::CannotGrow => {
                    ArtifactFailureCodeV2::ByteCapacityExhausted
                }
                ArtifactPlaintextReservationError::AlreadyTransferred
                | ArtifactPlaintextReservationError::DifferentWriter => {
                    ArtifactFailureCodeV2::WriterUnavailable
                }
            };
            return self.ready_failure(metadata, code);
        }
        let plaintext_reservation = match plaintext_reservation.transfer_to(&self.shared) {
            Ok(reservation) => reservation,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCodeV2::WriterUnavailable);
            }
        };
        let disk_reservation = match self.shared.try_reserve_disk(disk_reservation) {
            Ok(reservation) => reservation,
            Err(code) => return self.ready_failure(metadata, code),
        };
        let queue = QueueReservation::new(Arc::clone(&self.shared), item_permit);
        let ownership = ArtifactOwnershipGuard::new(
            Arc::clone(&self.shared),
            metadata.request_id.clone(),
            metadata.artifact_kind,
        );
        let fallback = metadata.failed_manifest(ArtifactFailureCodeV2::WriterUnavailable);
        let (completion, handle) =
            ArtifactCaptureHandle::pending_owned(fallback, ownership.clone());
        let submission = ArtifactSubmission {
            metadata,
            body: parts.body,
            completion,
            deadline: tokio::time::Instant::now() + self.completion_timeout,
            _ownership: ownership,
            _plaintext_reservation: plaintext_reservation,
            _disk_reservation: disk_reservation,
            _queue: queue,
        };

        match sender.try_send(submission) {
            Ok(()) => handle,
            Err(error) => {
                let (code, submission) = match error {
                    mpsc::error::TrySendError::Closed(submission) => {
                        (ArtifactFailureCodeV2::WriterUnavailable, submission)
                    }
                    mpsc::error::TrySendError::Full(submission) => {
                        (ArtifactFailureCodeV2::ItemCapacityExhausted, submission)
                    }
                };
                self.shared.record_failure(code);
                submission.complete_failed(code);
                handle
            }
        }
    }

    fn ready_failure(
        &self,
        metadata: CaptureMetadata,
        code: ArtifactFailureCodeV2,
    ) -> ArtifactCaptureHandle {
        self.shared.record_failure(code);
        ArtifactCaptureHandle::ready(metadata.failed_manifest(code))
    }
}

impl ArtifactStore for ArtifactWriter {
    fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV2> {
        ArtifactWriter::try_reserve_plaintext(self, plaintext_bytes)
    }

    fn capture(&self, request: ArtifactCaptureRequestV2) -> ArtifactCaptureHandle {
        self.capture_inner(request, None)
    }

    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequestV2,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        ArtifactWriter::capture_with_plaintext_reservation(self, request, reservation)
    }
}

impl fmt::Debug for ArtifactWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactWriter")
            .field("completion_timeout", &self.completion_timeout)
            .field("shutdown_drain_timeout", &self.shutdown_drain_timeout)
            .finish_non_exhaustive()
    }
}

impl Drop for ArtifactWriter {
    fn drop(&mut self) {
        self.sender
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        self.force_shutdown.cancel();
        self.blocking_executor.close();
    }
}

type ArtifactBlockingJob = Box<dyn FnOnce() + Send + 'static>;

/// Fixed-size blocking executor dedicated to Artifact compression and filesystem I/O.
///
/// Its threads are deliberately independent from Tokio's blocking pool. Closing the
/// writer disconnects idle workers and detaches any operation that exceeded the
/// configured deadline, so Tokio runtime shutdown is never held hostage by an
/// uninterruptible filesystem call.
struct ArtifactBlockingExecutor {
    sender: Mutex<Option<std_mpsc::SyncSender<ArtifactBlockingJob>>>,
}

impl ArtifactBlockingExecutor {
    fn new(worker_count: usize) -> Self {
        let (sender, receiver) = std_mpsc::sync_channel::<ArtifactBlockingJob>(worker_count);
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..worker_count {
            let receiver = Arc::clone(&receiver);
            thread::Builder::new()
                .name(format!("cyder-artifact-{index}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let receiver = receiver
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            receiver.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        job();
                    }
                })
                .expect("Artifact blocking worker thread should start");
        }
        Self {
            sender: Mutex::new(Some(sender)),
        }
    }

    fn submit<T>(
        &self,
        operation: impl FnOnce() -> T + Send + 'static,
    ) -> Result<tokio::sync::oneshot::Receiver<thread::Result<T>>, ()>
    where
        T: Send + 'static,
    {
        let (result_sender, result_receiver) = tokio::sync::oneshot::channel();
        let job = Box::new(move || {
            let result = catch_unwind(AssertUnwindSafe(operation));
            let _ = result_sender.send(result);
        });
        let sender = self
            .sender
            .lock()
            .expect("Artifact blocking executor sender mutex poisoned")
            .as_ref()
            .cloned()
            .ok_or(())?;
        sender.try_send(job).map_err(|_| ())?;
        Ok(result_receiver)
    }

    fn close(&self) {
        self.sender
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
    }
}

async fn run_capacity_probe(
    root: Arc<LocalArtifactRoot>,
    worker_capacity: Arc<Semaphore>,
) -> Result<LocalFilesystemCapacity, CapacityProbeFailure> {
    let permit = worker_capacity
        .acquire_owned()
        .await
        .map_err(|_| CapacityProbeFailure::Unavailable)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        root.filesystem_capacity()
            .map_err(|_| CapacityProbeFailure::Storage)
    })
    .await
    .map_err(|_| CapacityProbeFailure::Panicked)?
}

async fn run_dispatcher(
    mut receiver: mpsc::Receiver<ArtifactSubmission>,
    worker_capacity: Arc<Semaphore>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    force_shutdown: CancellationToken,
    shared: Arc<ArtifactWriterShared>,
    root: Arc<LocalArtifactRoot>,
    #[cfg(test)] worker_hook: Arc<dyn ArtifactWorkerHook>,
) {
    let mut tasks = JoinSet::new();
    let mut intake_open = true;

    loop {
        if !intake_open && tasks.is_empty() {
            break;
        }
        tokio::select! {
            biased;
            () = force_shutdown.cancelled() => {
                receiver.close();
                while let Ok(submission) = receiver.try_recv() {
                    shared.record_failure(ArtifactFailureCodeV2::ShutdownInterrupted);
                    submission.complete_failed(ArtifactFailureCodeV2::ShutdownInterrupted);
                }
                while tasks.join_next().await.is_some() {}
                break;
            }
            result = tasks.join_next(), if !tasks.is_empty() => {
                if result.is_some_and(|result| result.is_err()) {
                    shared.mark_degraded();
                }
            }
            submission = receiver.recv(), if intake_open => {
                let Some(submission) = submission else {
                    intake_open = false;
                    continue;
                };
                let deadline = submission.deadline;
                let permit = tokio::select! {
                    biased;
                    () = force_shutdown.cancelled() => {
                        shared.record_failure(ArtifactFailureCodeV2::ShutdownInterrupted);
                        submission.complete_failed(ArtifactFailureCodeV2::ShutdownInterrupted);
                        continue;
                    }
                    () = tokio::time::sleep_until(deadline) => {
                        shared.record_failure(ArtifactFailureCodeV2::CompletionTimeout);
                        submission.complete_failed(ArtifactFailureCodeV2::CompletionTimeout);
                        continue;
                    }
                    permit = Arc::clone(&worker_capacity).acquire_owned() => permit,
                };
                let Ok(permit) = permit else {
                    shared.record_failure(ArtifactFailureCodeV2::WriterUnavailable);
                    submission.complete_failed(ArtifactFailureCodeV2::WriterUnavailable);
                    continue;
                };
                tasks.spawn(run_submission(
                    submission,
                    permit,
                    Arc::clone(&blocking_executor),
                    Arc::clone(&shared),
                    Arc::clone(&root),
                    force_shutdown.clone(),
                    #[cfg(test)]
                    Arc::clone(&worker_hook),
                ));
            }
        }
    }
}

async fn run_submission(
    submission: ArtifactSubmission,
    worker_permit: OwnedSemaphorePermit,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    shared: Arc<ArtifactWriterShared>,
    root: Arc<LocalArtifactRoot>,
    force_shutdown: CancellationToken,
    #[cfg(test)] worker_hook: Arc<dyn ArtifactWorkerHook>,
) {
    let ArtifactSubmission {
        metadata,
        body,
        completion,
        deadline,
        _ownership: ownership,
        _plaintext_reservation: plaintext_reservation,
        _disk_reservation: disk_reservation,
        _queue: queue,
    } = submission;
    drop(queue);
    let in_flight = InFlightReservation::new(Arc::clone(&shared));
    let worker_metadata = metadata.clone();
    let worker_shared = Arc::clone(&shared);
    let worker = blocking_executor.submit(move || {
        let _worker_permit = worker_permit;
        let _plaintext_reservation = plaintext_reservation;
        let _disk_reservation = disk_reservation;
        let _in_flight = in_flight;
        let _ownership = ownership;
        #[cfg(test)]
        worker_hook.before_execute();
        execute_blocking_write(root, worker_shared, worker_metadata, body)
    });

    let Ok(mut worker) = worker else {
        shared.record_failure(ArtifactFailureCodeV2::WriterUnavailable);
        shared.mark_degraded();
        let _ =
            completion.complete(metadata.failed_manifest(ArtifactFailureCodeV2::WriterUnavailable));
        return;
    };

    enum CompletionResult {
        Worker(Result<LocalArtifactWriteSuccess, ArtifactFailureCodeV2>),
        WorkerPanicked,
        Timeout,
        Shutdown,
    }

    let result = tokio::select! {
        biased;
        () = force_shutdown.cancelled() => CompletionResult::Shutdown,
        result = &mut worker => match result {
            Ok(Ok(result)) => CompletionResult::Worker(result),
            Ok(Err(_)) | Err(_) => CompletionResult::WorkerPanicked,
        },
        () = tokio::time::sleep_until(deadline) => CompletionResult::Timeout,
    };

    let manifest = match result {
        CompletionResult::Worker(Ok(success)) => {
            shared.record_success();
            metadata.complete_manifest(success)
        }
        CompletionResult::Worker(Err(code)) => {
            shared.record_failure(code);
            metadata.failed_manifest(code)
        }
        CompletionResult::WorkerPanicked => {
            shared.record_failure(ArtifactFailureCodeV2::WriterUnavailable);
            shared.mark_degraded();
            metadata.failed_manifest(ArtifactFailureCodeV2::WriterUnavailable)
        }
        CompletionResult::Timeout => {
            shared.record_failure(ArtifactFailureCodeV2::CompletionTimeout);
            shared.mark_degraded();
            metadata.failed_manifest(ArtifactFailureCodeV2::CompletionTimeout)
        }
        CompletionResult::Shutdown => {
            shared.record_failure(ArtifactFailureCodeV2::ShutdownInterrupted);
            metadata.failed_manifest(ArtifactFailureCodeV2::ShutdownInterrupted)
        }
    };
    let _ = completion.complete(manifest);
}

fn execute_blocking_write(
    root: Arc<LocalArtifactRoot>,
    shared: Arc<ArtifactWriterShared>,
    metadata: CaptureMetadata,
    body: Bytes,
) -> Result<LocalArtifactWriteSuccess, ArtifactFailureCodeV2> {
    let capacity = root.filesystem_capacity().map_err(|_| {
        shared.mark_degraded();
        ArtifactFailureCodeV2::WriterUnavailable
    })?;
    shared.validate_worker_probe(capacity)?;
    let nonce = super::local::ArtifactStagingNonceV1::from_bytes(rand::rng().random());
    root.write_artifact(metadata.request_id, metadata.artifact_kind, &body, nonce)
        .map_err(map_local_write_error)
}

fn map_local_write_error(error: LocalArtifactWriteError) -> ArtifactFailureCodeV2 {
    match error {
        LocalArtifactWriteError::Compression => ArtifactFailureCodeV2::CompressionFailed,
        LocalArtifactWriteError::ObjectConflict => ArtifactFailureCodeV2::ObjectConflict,
        LocalArtifactWriteError::Finalize(_)
        | LocalArtifactWriteError::InspectExisting(_)
        | LocalArtifactWriteError::InspectExistingIo { .. }
        | LocalArtifactWriteError::InspectExistingChanged => {
            ArtifactFailureCodeV2::ObjectFinalizeFailed
        }
        LocalArtifactWriteError::Create(_)
        | LocalArtifactWriteError::Write
        | LocalArtifactWriteError::SyncFile(_)
        | LocalArtifactWriteError::SizeOverflow => ArtifactFailureCodeV2::ObjectWriteFailed,
        #[cfg(test)]
        LocalArtifactWriteError::Injected { .. } => ArtifactFailureCodeV2::ObjectWriteFailed,
    }
}

#[derive(Clone)]
struct CaptureMetadata {
    request_id: RequestRecordId,
    artifact_kind: super::ArtifactKindV2,
    content_type: super::ArtifactContentTypeV2,
    content_encoding: super::ArtifactContentEncodingV2,
    original_size_bytes: i64,
    captured_at: i64,
}

impl CaptureMetadata {
    fn from_parts(parts: &ArtifactCaptureRequestPartsV2) -> Self {
        Self {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: parts.original_size_bytes,
            captured_at: parts.captured_at,
        }
    }

    fn failed_manifest(&self, failure_code: ArtifactFailureCodeV2) -> ArtifactInitialManifestV2 {
        ArtifactInitialManifestV2::try_failed(FailedArtifactManifestInputV2 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            failure_code,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes: Some(self.original_size_bytes),
            captured_at: self.captured_at,
        })
        .expect("validated capture metadata must create a failed Artifact manifest")
    }

    fn complete_manifest(&self, success: LocalArtifactWriteSuccess) -> ArtifactInitialManifestV2 {
        ArtifactInitialManifestV2::try_complete(CompleteArtifactManifestInputV2 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes: self.original_size_bytes,
            stored_size_bytes: success.stored_size_bytes,
            content_sha256: success.content_sha256,
            object_sha256: success.object_sha256,
            object_key: success.final_key.object_key().clone(),
            captured_at: self.captured_at,
        })
        .expect("validated Local write result must create a complete Artifact manifest")
    }
}

struct ArtifactSubmission {
    metadata: CaptureMetadata,
    body: Bytes,
    completion: ArtifactCaptureCompletion,
    deadline: tokio::time::Instant,
    _ownership: ArtifactOwnershipGuard,
    _plaintext_reservation: ArtifactPlaintextTransfer,
    _disk_reservation: ArtifactDiskReservation,
    _queue: QueueReservation,
}

#[derive(Clone)]
pub(crate) struct ArtifactOwnershipGuard(Arc<ArtifactOwnershipLease>);

struct ArtifactOwnershipLease {
    shared: Arc<ArtifactWriterShared>,
    request_id: RequestRecordId,
    artifact_kind: super::ArtifactKindV2,
}

impl ArtifactOwnershipGuard {
    fn new(
        shared: Arc<ArtifactWriterShared>,
        request_id: RequestRecordId,
        artifact_kind: super::ArtifactKindV2,
    ) -> Self {
        shared.mark_artifact_owned(&request_id, artifact_kind);
        Self(Arc::new(ArtifactOwnershipLease {
            shared,
            request_id,
            artifact_kind,
        }))
    }

    pub(crate) fn matches(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKindV2,
    ) -> bool {
        self.0.request_id == *request_id && self.0.artifact_kind == artifact_kind
    }
}

impl fmt::Debug for ArtifactOwnershipGuard {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactOwnershipGuard")
            .field("request_id", &self.0.request_id)
            .field("artifact_kind", &self.0.artifact_kind)
            .finish()
    }
}

impl PartialEq for ArtifactOwnershipGuard {
    fn eq(&self, other: &Self) -> bool {
        self.matches(&other.0.request_id, other.0.artifact_kind)
    }
}

impl Eq for ArtifactOwnershipGuard {}

impl Drop for ArtifactOwnershipLease {
    fn drop(&mut self) {
        self.shared
            .release_artifact_owned(&self.request_id, self.artifact_kind);
    }
}

impl ArtifactSubmission {
    fn complete_failed(self, code: ArtifactFailureCodeV2) {
        let manifest = self.metadata.failed_manifest(code);
        let _ = self.completion.complete(manifest);
    }
}

struct QueueReservation {
    shared: Arc<ArtifactWriterShared>,
    _permit: OwnedSemaphorePermit,
}

impl QueueReservation {
    fn new(shared: Arc<ArtifactWriterShared>, permit: OwnedSemaphorePermit) -> Self {
        shared.mark_queued();
        Self {
            shared,
            _permit: permit,
        }
    }
}

impl Drop for QueueReservation {
    fn drop(&mut self) {
        self.shared.release_queue();
    }
}

pub(crate) struct ArtifactPlaintextReservation {
    shared: Option<Arc<ArtifactWriterShared>>,
    plaintext_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactPlaintextReservationError {
    AlreadyTransferred,
    CannotGrow,
    DifferentWriter,
}

impl ArtifactPlaintextReservation {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn reserved_bytes(&self) -> usize {
        self.plaintext_bytes
    }

    pub(crate) fn shrink_to(
        &mut self,
        plaintext_bytes: usize,
    ) -> Result<(), ArtifactPlaintextReservationError> {
        let Some(shared) = self.shared.as_ref() else {
            return Err(ArtifactPlaintextReservationError::AlreadyTransferred);
        };
        if plaintext_bytes > self.plaintext_bytes {
            return Err(ArtifactPlaintextReservationError::CannotGrow);
        }
        let released = self.plaintext_bytes - plaintext_bytes;
        if released > 0 {
            shared.release_plaintext(released);
            self.plaintext_bytes = plaintext_bytes;
        }
        Ok(())
    }

    fn transfer_to(
        &mut self,
        expected_shared: &Arc<ArtifactWriterShared>,
    ) -> Result<ArtifactPlaintextTransfer, ArtifactPlaintextReservationError> {
        let Some(shared) = self.shared.as_ref() else {
            return Err(ArtifactPlaintextReservationError::AlreadyTransferred);
        };
        if !Arc::ptr_eq(shared, expected_shared) {
            return Err(ArtifactPlaintextReservationError::DifferentWriter);
        }
        let shared = self
            .shared
            .take()
            .expect("checked Artifact plaintext reservation must remain active");
        let plaintext_bytes = std::mem::take(&mut self.plaintext_bytes);
        Ok(ArtifactPlaintextTransfer {
            shared,
            plaintext_bytes,
        })
    }
}

impl fmt::Debug for ArtifactPlaintextReservation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactPlaintextReservation")
            .field("reserved_bytes", &self.plaintext_bytes)
            .field("transferred", &self.shared.is_none())
            .finish()
    }
}

impl Drop for ArtifactPlaintextReservation {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.take() {
            shared.release_plaintext(self.plaintext_bytes);
            self.plaintext_bytes = 0;
        }
    }
}

struct ArtifactPlaintextTransfer {
    shared: Arc<ArtifactWriterShared>,
    plaintext_bytes: usize,
}

impl Drop for ArtifactPlaintextTransfer {
    fn drop(&mut self) {
        self.shared.release_plaintext(self.plaintext_bytes);
    }
}

struct ArtifactDiskReservation {
    shared: Arc<ArtifactWriterShared>,
    disk_bytes: u64,
}

impl Drop for ArtifactDiskReservation {
    fn drop(&mut self) {
        self.shared.release_disk(self.disk_bytes);
    }
}

struct InFlightReservation {
    shared: Arc<ArtifactWriterShared>,
}

impl InFlightReservation {
    fn new(shared: Arc<ArtifactWriterShared>) -> Self {
        shared.mark_in_flight();
        Self { shared }
    }
}

impl Drop for InFlightReservation {
    fn drop(&mut self) {
        self.shared.release_in_flight();
    }
}

struct ArtifactWriterShared {
    item_capacity: Arc<Semaphore>,
    max_buffered_plaintext_bytes: usize,
    min_free_bytes: u64,
    min_free_percent: u8,
    root_has_unknown_entries: bool,
    state: Mutex<ArtifactWriterRuntimeState>,
}

struct ArtifactWriterRuntimeState {
    lifecycle: ArtifactRuntimeLifecycle,
    accepting: bool,
    queue_capacity: usize,
    queue_depth: usize,
    queue_high_water: usize,
    buffered_plaintext_bytes: usize,
    buffered_plaintext_high_water: usize,
    in_flight: usize,
    in_flight_high_water: usize,
    owned_artifacts: HashMap<(RequestRecordId, super::ArtifactKindV2), usize>,
    success_total: u64,
    failure_total: u64,
    failures_by_reason: BTreeMap<ArtifactFailureCodeV2, u64>,
    disk_reserved_bytes: u64,
    disk_reserved_high_water: u64,
    disk_free_threshold_bytes: u64,
    filesystem_capacity: Option<LocalFilesystemCapacity>,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
    observation_degraded: bool,
    reconcile_passes: u64,
    reconcile_cursor_generation: u64,
    reconcile_last_run_at: Option<i64>,
    reconcile_examined: u64,
    reconcile_deleted: u64,
    reconcile_missing: u64,
    reconcile_corrupt: u64,
    reconcile_errors: u64,
}

impl ArtifactWriterShared {
    fn new(config: &RequestArtifactConfig, root_has_unknown_entries: bool) -> Self {
        Self {
            item_capacity: Arc::new(Semaphore::new(config.queue_capacity)),
            max_buffered_plaintext_bytes: config.max_buffered_plaintext_bytes,
            min_free_bytes: config.min_free_bytes,
            min_free_percent: config.min_free_percent,
            root_has_unknown_entries,
            state: Mutex::new(ArtifactWriterRuntimeState {
                lifecycle: ArtifactRuntimeLifecycle::Starting,
                accepting: false,
                queue_capacity: config.queue_capacity,
                queue_depth: 0,
                queue_high_water: 0,
                buffered_plaintext_bytes: 0,
                buffered_plaintext_high_water: 0,
                in_flight: 0,
                in_flight_high_water: 0,
                owned_artifacts: HashMap::new(),
                success_total: 0,
                failure_total: 0,
                failures_by_reason: BTreeMap::new(),
                disk_reserved_bytes: 0,
                disk_reserved_high_water: 0,
                disk_free_threshold_bytes: 0,
                filesystem_capacity: None,
                last_success_at: None,
                last_error_at: None,
                last_recovery_at: None,
                observation_degraded: root_has_unknown_entries,
                reconcile_passes: 0,
                reconcile_cursor_generation: 0,
                reconcile_last_run_at: None,
                reconcile_examined: 0,
                reconcile_deleted: 0,
                reconcile_missing: 0,
                reconcile_corrupt: 0,
                reconcile_errors: 0,
            }),
        }
    }

    fn apply_probe(
        &self,
        result: Result<LocalFilesystemCapacity, CapacityProbeFailure>,
        initial: bool,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if matches!(
            state.lifecycle,
            ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
        ) {
            return;
        }
        match result {
            Ok(capacity) => {
                let Some(threshold) = free_threshold(
                    capacity.total_bytes,
                    self.min_free_bytes,
                    self.min_free_percent,
                ) else {
                    state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
                    state.accepting = false;
                    state.last_error_at = Some(now_millis());
                    return;
                };
                state.disk_free_threshold_bytes = threshold;
                state.filesystem_capacity = Some(capacity);
                state.accepting = capacity
                    .free_bytes
                    .checked_sub(state.disk_reserved_bytes)
                    .is_some_and(|remaining| remaining >= threshold);
                state.lifecycle = if state.accepting
                    && !self.root_has_unknown_entries
                    && !state.observation_degraded
                {
                    ArtifactRuntimeLifecycle::Open
                } else {
                    ArtifactRuntimeLifecycle::Degraded
                };
                if state.accepting && !initial {
                    state.last_recovery_at = Some(now_millis());
                }
            }
            Err(_) => {
                state.filesystem_capacity = None;
                state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
                state.accepting = false;
                state.last_error_at = Some(now_millis());
            }
        }
    }

    fn is_accepting(&self) -> bool {
        self.state
            .lock()
            .expect("Artifact Writer state mutex poisoned")
            .accepting
    }

    fn try_reserve_plaintext(
        self: &Arc<Self>,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV2> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV2::WriterUnavailable);
        }
        let buffered = state
            .buffered_plaintext_bytes
            .checked_add(plaintext_bytes)
            .ok_or(ArtifactFailureCodeV2::ByteCapacityExhausted)?;
        if buffered > self.max_buffered_plaintext_bytes {
            return Err(ArtifactFailureCodeV2::ByteCapacityExhausted);
        }
        state.buffered_plaintext_bytes = buffered;
        state.buffered_plaintext_high_water = state.buffered_plaintext_high_water.max(buffered);
        Ok(ArtifactPlaintextReservation {
            shared: Some(Arc::clone(self)),
            plaintext_bytes,
        })
    }

    fn try_reserve_disk(
        self: &Arc<Self>,
        disk_bytes: u64,
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV2> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV2::WriterUnavailable);
        }
        let reserved = state
            .disk_reserved_bytes
            .checked_add(disk_bytes)
            .ok_or(ArtifactFailureCodeV2::DiskReserveExhausted)?;
        let capacity = state
            .filesystem_capacity
            .ok_or(ArtifactFailureCodeV2::WriterUnavailable)?;
        if capacity
            .free_bytes
            .checked_sub(reserved)
            .is_none_or(|remaining| remaining < state.disk_free_threshold_bytes)
        {
            return Err(ArtifactFailureCodeV2::DiskReserveExhausted);
        }
        state.disk_reserved_bytes = reserved;
        state.disk_reserved_high_water = state.disk_reserved_high_water.max(reserved);
        Ok(ArtifactDiskReservation {
            shared: Arc::clone(self),
            disk_bytes,
        })
    }

    fn validate_worker_probe(
        &self,
        capacity: LocalFilesystemCapacity,
    ) -> Result<(), ArtifactFailureCodeV2> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let threshold = free_threshold(
            capacity.total_bytes,
            self.min_free_bytes,
            self.min_free_percent,
        )
        .ok_or(ArtifactFailureCodeV2::DiskReserveExhausted)?;
        state.filesystem_capacity = Some(capacity);
        state.disk_free_threshold_bytes = threshold;
        if capacity
            .free_bytes
            .checked_sub(state.disk_reserved_bytes)
            .is_none_or(|remaining| remaining < threshold)
        {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
            state.last_error_at = Some(now_millis());
            return Err(ArtifactFailureCodeV2::DiskReserveExhausted);
        }
        Ok(())
    }

    fn release_plaintext(&self, plaintext_bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.buffered_plaintext_bytes = state
            .buffered_plaintext_bytes
            .checked_sub(plaintext_bytes)
            .expect("Artifact plaintext reservation underflow");
    }

    fn release_disk(&self, disk_bytes: u64) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.disk_reserved_bytes = state
            .disk_reserved_bytes
            .checked_sub(disk_bytes)
            .expect("Artifact disk reservation underflow");
    }

    fn mark_queued(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queue_depth += 1;
        state.queue_high_water = state.queue_high_water.max(state.queue_depth);
    }

    fn release_queue(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queue_depth = state
            .queue_depth
            .checked_sub(1)
            .expect("Artifact queue reservation underflow");
    }

    fn mark_in_flight(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.in_flight += 1;
        state.in_flight_high_water = state.in_flight_high_water.max(state.in_flight);
    }

    fn release_in_flight(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.in_flight = state
            .in_flight
            .checked_sub(1)
            .expect("Artifact in-flight reservation underflow");
    }

    fn mark_artifact_owned(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKindV2,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        *state
            .owned_artifacts
            .entry((request_id.clone(), artifact_kind))
            .or_default() += 1;
    }

    fn release_artifact_owned(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKindV2,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let key = (request_id.clone(), artifact_kind);
        let count = state
            .owned_artifacts
            .get_mut(&key)
            .expect("Artifact ownership reservation underflow");
        *count = count
            .checked_sub(1)
            .expect("Artifact ownership reservation underflow");
        if *count == 0 {
            state.owned_artifacts.remove(&key);
        }
    }

    fn owns_artifact(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKindV2,
    ) -> bool {
        self.state
            .lock()
            .expect("Artifact Writer state mutex poisoned")
            .owned_artifacts
            .contains_key(&(request_id.clone(), artifact_kind))
    }

    fn record_success(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.success_total = state.success_total.saturating_add(1);
        state.last_success_at = Some(now_millis());
    }

    fn record_failure(&self, code: ArtifactFailureCodeV2) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.failure_total = state.failure_total.saturating_add(1);
        let count = state.failures_by_reason.entry(code).or_default();
        *count = count.saturating_add(1);
        state.last_error_at = Some(now_millis());
        if is_storage_degrading_failure(code)
            && !matches!(
                state.lifecycle,
                ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
            )
        {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
        }
    }

    fn mark_degraded(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !matches!(
            state.lifecycle,
            ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
        ) {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
            state.last_error_at = Some(now_millis());
        }
    }

    fn mark_observation_degraded(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !matches!(
            state.lifecycle,
            ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
        ) {
            state.observation_degraded = true;
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.last_error_at = Some(now_millis());
        }
    }

    fn record_reconcile_tick(&self, tick: ArtifactReconcileTick) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.reconcile_passes = state.reconcile_passes.saturating_add(1);
        state.reconcile_cursor_generation = tick.cursor_generation;
        state.reconcile_last_run_at = Some(tick.ran_at);
        state.reconcile_examined = state.reconcile_examined.saturating_add(tick.examined);
        state.reconcile_deleted = state.reconcile_deleted.saturating_add(tick.deleted);
        state.reconcile_missing = state.reconcile_missing.saturating_add(tick.missing);
        state.reconcile_corrupt = state.reconcile_corrupt.saturating_add(tick.corrupt);
        state.reconcile_errors = state.reconcile_errors.saturating_add(tick.errors);
    }

    fn begin_draining(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if state.lifecycle != ArtifactRuntimeLifecycle::Closed {
            state.lifecycle = ArtifactRuntimeLifecycle::Draining;
            state.accepting = false;
        }
    }

    fn mark_closed(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.lifecycle = ArtifactRuntimeLifecycle::Closed;
        state.accepting = false;
    }

    fn snapshot(&self) -> ArtifactRuntimeSnapshot {
        let state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        ArtifactRuntimeSnapshot {
            lifecycle: state.lifecycle,
            accepting: state.accepting,
            queue_capacity: state.queue_capacity,
            queue_depth: state.queue_depth,
            queue_high_water: state.queue_high_water,
            max_buffered_plaintext_bytes: self.max_buffered_plaintext_bytes,
            buffered_plaintext_bytes: state.buffered_plaintext_bytes,
            buffered_plaintext_high_water: state.buffered_plaintext_high_water,
            in_flight: state.in_flight,
            in_flight_high_water: state.in_flight_high_water,
            success_total: state.success_total,
            failure_total: state.failure_total,
            failures_by_reason: state.failures_by_reason.clone(),
            disk_reserved_bytes: state.disk_reserved_bytes,
            disk_reserved_high_water: state.disk_reserved_high_water,
            disk_free_bytes: state
                .filesystem_capacity
                .map(|capacity| capacity.free_bytes),
            disk_free_threshold_bytes: state.disk_free_threshold_bytes,
            last_success_at: state.last_success_at,
            last_error_at: state.last_error_at,
            last_recovery_at: state.last_recovery_at,
            reconcile_passes: state.reconcile_passes,
            reconcile_cursor_generation: state.reconcile_cursor_generation,
            reconcile_last_run_at: state.reconcile_last_run_at,
            reconcile_examined: state.reconcile_examined,
            reconcile_deleted: state.reconcile_deleted,
            reconcile_missing: state.reconcile_missing,
            reconcile_corrupt: state.reconcile_corrupt,
            reconcile_errors: state.reconcile_errors,
        }
    }

    #[cfg(test)]
    fn set_capacity_for_test(&self, capacity: LocalFilesystemCapacity) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.filesystem_capacity = Some(capacity);
        state.disk_free_threshold_bytes = free_threshold(
            capacity.total_bytes,
            self.min_free_bytes,
            self.min_free_percent,
        )
        .unwrap();
        state.lifecycle = ArtifactRuntimeLifecycle::Open;
        state.accepting = true;
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ArtifactReconcileTick {
    pub(crate) ran_at: i64,
    pub(crate) cursor_generation: u64,
    pub(crate) examined: u64,
    pub(crate) deleted: u64,
    pub(crate) missing: u64,
    pub(crate) corrupt: u64,
    pub(crate) errors: u64,
}

fn is_storage_degrading_failure(code: ArtifactFailureCodeV2) -> bool {
    matches!(
        code,
        ArtifactFailureCodeV2::DiskReserveExhausted
            | ArtifactFailureCodeV2::WriterUnavailable
            | ArtifactFailureCodeV2::CompressionFailed
            | ArtifactFailureCodeV2::ObjectWriteFailed
            | ArtifactFailureCodeV2::ObjectFinalizeFailed
            | ArtifactFailureCodeV2::ObjectConflict
            | ArtifactFailureCodeV2::CompletionTimeout
    )
}

fn free_threshold(total_bytes: u64, min_free_bytes: u64, min_free_percent: u8) -> Option<u64> {
    let percent = total_bytes
        .checked_mul(u64::from(min_free_percent))?
        .checked_add(99)?
        / 100;
    Some(min_free_bytes.max(percent))
}

fn gzip_worst_case_reservation(plaintext_bytes: usize) -> Option<u64> {
    let source = u64::try_from(plaintext_bytes).ok()?;
    source
        .checked_add(source >> 12)?
        .checked_add(source >> 14)?
        .checked_add(source >> 25)?
        .checked_add(32)
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug)]
enum CapacityProbeFailure {
    Unavailable,
    Storage,
    Panicked,
}

#[cfg(test)]
trait ArtifactWorkerHook: Send + Sync {
    fn before_execute(&self);
}

#[cfg(test)]
struct NoopArtifactWorkerHook;

#[cfg(test)]
impl ArtifactWorkerHook for NoopArtifactWorkerHook {
    fn before_execute(&self) {}
}

#[cfg(test)]
mod tests {
    use std::{
        io::Write,
        sync::{
            Condvar,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use flate2::{Compression, GzBuilder};

    use super::*;
    use crate::service::artifact::{
        ArtifactCaptureOutcomeV2, ArtifactContentEncodingV2, ArtifactContentTypeV2, ArtifactKindV2,
        local::LocalArtifactRootPolicy,
    };

    const REQUEST_IDS: [&str; 8] = [
        "1f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "2f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "4f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "6f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "7f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        "8f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    ];

    fn config() -> RequestArtifactConfig {
        RequestArtifactConfig {
            queue_capacity: 4,
            worker_concurrency: 1,
            max_buffered_plaintext_bytes: 1024 * 1024,
            completion_timeout_seconds: 30,
            shutdown_drain_timeout_seconds: 30,
            min_free_bytes: 1,
            min_free_percent: 1,
            ..RequestArtifactConfig::default()
        }
    }

    fn root_fixture() -> (tempfile::TempDir, Arc<LocalArtifactRoot>) {
        let temp = tempfile::tempdir().unwrap();
        let root = Arc::new(
            LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
                temp.path().join("artifacts"),
                temp.path().join("data"),
                temp.path().join("config"),
                temp.path().join("db"),
                temp.path().join("repo"),
                None,
            ))
            .unwrap(),
        );
        (temp, root)
    }

    fn request(index: usize, body: Bytes) -> ArtifactCaptureRequestV2 {
        ArtifactCaptureRequestV2::try_new(
            REQUEST_IDS[index],
            ArtifactKindV2::DownstreamRequest,
            ArtifactContentTypeV2::Json,
            ArtifactContentEncodingV2::Identity,
            body,
            1_724_000_000_000 + index as i64,
        )
        .unwrap()
    }

    async fn wait_until(mut predicate: impl FnMut() -> bool) {
        for _ in 0..500 {
            if predicate() {
                return;
            }
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(2)))
                .await
                .unwrap();
        }
        assert!(predicate(), "condition did not become true");
    }

    struct BlockingHook {
        started: AtomicUsize,
        release: (Mutex<bool>, Condvar),
    }

    impl BlockingHook {
        fn new() -> Self {
            Self {
                started: AtomicUsize::new(0),
                release: (Mutex::new(false), Condvar::new()),
            }
        }

        async fn wait_started(&self) {
            while self.started.load(Ordering::SeqCst) == 0 {
                // Keep the paused Tokio runtime runnable while the dedicated
                // OS worker starts; parking here would auto-advance deadlines.
                tokio::task::yield_now().await;
                std::thread::yield_now();
            }
        }

        fn release(&self) {
            *self.release.0.lock().unwrap() = true;
            self.release.1.notify_all();
        }
    }

    impl ArtifactWorkerHook for BlockingHook {
        fn before_execute(&self) {
            self.started.fetch_add(1, Ordering::SeqCst);
            let mut released = self.release.0.lock().unwrap();
            while !*released {
                released = self.release.1.wait(released).unwrap();
            }
        }
    }

    struct PanicHook(AtomicBool);

    impl ArtifactWorkerHook for PanicHook {
        fn before_execute(&self) {
            if !self.0.swap(true, Ordering::SeqCst) {
                panic!("injected Artifact worker panic");
            }
        }
    }

    #[tokio::test]
    async fn successful_capture_returns_complete_manifest_and_releases_all_budgets() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(root, config()).await;
        let body = Bytes::from_static(b"{\"hello\":\"world\"}");
        let retained = body.clone();
        let capture = request(0, body);
        assert_eq!(capture.body().as_ptr(), retained.as_ptr());

        let manifest = writer.capture(capture).resolve().await.unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        assert_eq!(manifest.original_size_bytes(), Some(retained.len() as i64));
        assert!(manifest.stored_size_bytes().is_some_and(|size| size > 0));
        assert!(manifest.content_sha256().is_some());
        assert!(manifest.object_sha256().is_some());

        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.queue_depth == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
                && snapshot.in_flight == 0
        })
        .await;
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.success_total, 1);
        assert_eq!(snapshot.failure_total, 0);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn plaintext_reservation_is_immediate_exact_shrinkable_and_drop_released() {
        let (_temp, root) = root_fixture();
        let mut writer_config = config();
        writer_config.max_buffered_plaintext_bytes = 10;
        let writer = ArtifactWriter::start(root, writer_config).await;

        let mut decoded_limit_reservation = writer
            .try_reserve_plaintext(10)
            .expect("decoded hard-limit reservation should fit exactly");
        assert_eq!(decoded_limit_reservation.reserved_bytes(), 10);
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 10);
        assert_eq!(
            writer.try_reserve_plaintext(1).unwrap_err(),
            ArtifactFailureCodeV2::ByteCapacityExhausted
        );

        decoded_limit_reservation
            .shrink_to(6)
            .expect("completed decode should release unused plaintext immediately");
        assert_eq!(decoded_limit_reservation.reserved_bytes(), 6);
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 6);
        assert_eq!(
            decoded_limit_reservation.shrink_to(7),
            Err(ArtifactPlaintextReservationError::CannotGrow)
        );
        drop(decoded_limit_reservation);
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 0);
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_high_water, 10);
        let shutdown_reservation = writer.try_reserve_plaintext(4).unwrap();
        writer.close_and_drain().await;
        let shutdown_manifest = writer
            .capture_with_plaintext_reservation(
                request(0, Bytes::from_static(b"four")),
                shutdown_reservation,
            )
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            shutdown_manifest.failure_code(),
            Some(ArtifactFailureCodeV2::WriterUnavailable)
        );
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 0);
    }

    #[tokio::test]
    async fn rejected_plaintext_reservations_record_failure_telemetry_exactly_once() {
        let (_temp, root) = root_fixture();
        let mut writer_config = config();
        writer_config.max_buffered_plaintext_bytes = 4;
        let writer = ArtifactWriter::start(root, writer_config).await;

        let reservation = writer
            .try_reserve_plaintext(4)
            .expect("the exact shared plaintext budget should be reservable");
        assert_eq!(
            writer.try_reserve_plaintext(1).unwrap_err(),
            ArtifactFailureCodeV2::ByteCapacityExhausted
        );
        let capacity_snapshot = writer.runtime_snapshot();
        assert_eq!(capacity_snapshot.failure_total, 1);
        assert_eq!(
            capacity_snapshot.failures_by_reason[&ArtifactFailureCodeV2::ByteCapacityExhausted],
            1
        );
        assert!(capacity_snapshot.last_error_at.is_some());

        drop(reservation);
        writer.close_and_drain().await;
        assert_eq!(
            writer.try_reserve_plaintext(1).unwrap_err(),
            ArtifactFailureCodeV2::WriterUnavailable
        );
        let closed_snapshot = writer.runtime_snapshot();
        assert_eq!(closed_snapshot.failure_total, 2);
        assert_eq!(
            closed_snapshot.failures_by_reason[&ArtifactFailureCodeV2::ByteCapacityExhausted],
            1
        );
        assert_eq!(
            closed_snapshot.failures_by_reason[&ArtifactFailureCodeV2::WriterUnavailable],
            1
        );
        assert!(closed_snapshot.last_error_at.is_some());
    }

    #[tokio::test]
    async fn plaintext_reservation_transfers_to_capture_without_double_counting() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let mut writer_config = config();
        writer_config.max_buffered_plaintext_bytes = 10;
        let writer = ArtifactWriter::start_inner(root, writer_config, hook.clone()).await;
        let mut reservation = writer
            .try_reserve_plaintext(10)
            .expect("decoded hard-limit reservation should fit");
        reservation
            .shrink_to(8)
            .expect("actual decoded size should shrink the reservation");

        let handle = writer.capture_with_plaintext_reservation(
            request(0, Bytes::from_static(b"12345678")),
            reservation,
        );
        hook.wait_started().await;
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.buffered_plaintext_bytes, 8);
        assert_eq!(snapshot.buffered_plaintext_high_water, 10);

        hook.release();
        assert_eq!(
            handle.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        wait_until(|| writer.runtime_snapshot().buffered_plaintext_bytes == 0).await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn plaintext_reservation_rejects_double_transfer_and_cross_writer_transfer() {
        let (_first_temp, first_root) = root_fixture();
        let first = ArtifactWriter::start(first_root, config()).await;
        let mut reservation = first.try_reserve_plaintext(4).unwrap();
        let transfer = reservation
            .transfer_to(&first.shared)
            .expect("first transfer should succeed");
        assert!(matches!(
            reservation.transfer_to(&first.shared),
            Err(ArtifactPlaintextReservationError::AlreadyTransferred)
        ));
        drop(transfer);
        assert_eq!(first.runtime_snapshot().buffered_plaintext_bytes, 0);

        let (_second_temp, second_root) = root_fixture();
        let second = ArtifactWriter::start(second_root, config()).await;
        let reservation = first.try_reserve_plaintext(4).unwrap();
        let manifest = second
            .capture_with_plaintext_reservation(
                request(1, Bytes::from_static(b"four")),
                reservation,
            )
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::WriterUnavailable)
        );
        assert_eq!(first.runtime_snapshot().buffered_plaintext_bytes, 0);
        assert_eq!(second.runtime_snapshot().buffered_plaintext_bytes, 0);
        first.close_and_drain().await;
        second.close_and_drain().await;
    }

    #[tokio::test]
    async fn item_and_plaintext_admission_are_immediate_bounded_and_raii_released() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let mut writer_config = config();
        writer_config.queue_capacity = 1;
        writer_config.max_buffered_plaintext_bytes = 10;
        let writer = ArtifactWriter::start_inner(root, writer_config, hook.clone()).await;

        let first = writer.capture(request(0, Bytes::from_static(b"12345678")));
        hook.wait_started().await;
        let second = writer.capture(request(1, Bytes::from_static(b"x")));
        let external_reservation = writer.try_reserve_plaintext(1).unwrap();
        let item_rejected = writer.capture_with_plaintext_reservation(
            request(2, Bytes::from_static(b"y")),
            external_reservation,
        );
        let item_manifest = item_rejected.resolve().await.unwrap();
        assert_eq!(
            item_manifest.failure_code(),
            Some(ArtifactFailureCodeV2::ItemCapacityExhausted)
        );
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 9);

        hook.release();
        assert_eq!(
            first.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        assert_eq!(
            second.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        wait_until(|| writer.runtime_snapshot().buffered_plaintext_bytes == 0).await;
        writer.close_and_drain().await;

        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let mut writer_config = config();
        writer_config.queue_capacity = 2;
        writer_config.max_buffered_plaintext_bytes = 10;
        let writer = ArtifactWriter::start_inner(root, writer_config, hook.clone()).await;
        let first = writer.capture(request(3, Bytes::from_static(b"12345678")));
        hook.wait_started().await;
        let byte_rejected = writer.capture(request(4, Bytes::from_static(b"12345678")));
        assert_eq!(
            byte_rejected.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV2::ByteCapacityExhausted)
        );
        hook.release();
        let _ = first.resolve().await.unwrap();
        wait_until(|| writer.runtime_snapshot().buffered_plaintext_bytes == 0).await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn disk_reservation_fail_closes_then_explicit_probe_recovers_only_new_requests() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(root, config()).await;
        writer
            .shared
            .set_capacity_for_test(LocalFilesystemCapacity {
                total_bytes: 1_000,
                free_bytes: 40,
            });
        let rejected = writer.capture(request(0, Bytes::from(vec![1_u8; 100])));
        assert_eq!(
            rejected.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV2::DiskReserveExhausted)
        );
        assert!(!writer.runtime_snapshot().accepting);

        writer.probe_and_recover().await;
        assert!(writer.runtime_snapshot().accepting);
        let recovered = writer.capture(request(1, Bytes::from_static(b"new request")));
        assert_eq!(
            recovered.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        assert!(writer.runtime_snapshot().last_recovery_at.is_some());
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn concurrent_disk_reservations_never_oversell_cached_free_space() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let writer = ArtifactWriter::start_inner(root, config(), hook.clone()).await;
        writer
            .shared
            .set_capacity_for_test(LocalFilesystemCapacity {
                total_bytes: 1_000,
                free_bytes: 300,
            });
        let first = writer.capture(request(0, Bytes::from(vec![1_u8; 100])));
        hook.wait_started().await;
        let second = writer.capture(request(1, Bytes::from(vec![2_u8; 100])));
        let rejected = writer.capture(request(2, Bytes::from(vec![3_u8; 100])));
        assert_eq!(
            rejected.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV2::DiskReserveExhausted)
        );
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.disk_reserved_bytes, 264);
        assert_eq!(snapshot.disk_reserved_high_water, 264);
        assert!(snapshot.disk_reserved_bytes <= 300 - snapshot.disk_free_threshold_bytes);

        hook.release();
        assert_eq!(
            first.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        assert_eq!(
            second.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn low_disk_at_start_keeps_process_alive_but_writer_degraded_and_not_accepting() {
        let (_temp, root) = root_fixture();
        let mut writer_config = config();
        writer_config.min_free_bytes = u64::MAX;
        let writer = ArtifactWriter::start(root, writer_config).await;
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.lifecycle, ArtifactRuntimeLifecycle::Degraded);
        assert!(!snapshot.accepting);
        let manifest = writer
            .capture(request(0, Bytes::from_static(b"not admitted")))
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::WriterUnavailable)
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn existing_final_is_idempotent_for_same_bytes_and_conflict_for_different_bytes() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(root, config()).await;
        let first = writer
            .capture(request(0, Bytes::from_static(b"stable")))
            .resolve()
            .await
            .unwrap();
        let reused = writer
            .capture(request(0, Bytes::from_static(b"stable")))
            .resolve()
            .await
            .unwrap();
        assert_eq!(first.object_sha256(), reused.object_sha256());
        assert_eq!(reused.capture_outcome(), ArtifactCaptureOutcomeV2::Complete);

        let conflict = writer
            .capture(request(0, Bytes::from_static(b"changed")))
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            conflict.failure_code(),
            Some(ArtifactFailureCodeV2::ObjectConflict)
        );
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.in_flight == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        assert_eq!(writer.runtime_snapshot().success_total, 2);
        assert!(!writer.runtime_snapshot().accepting);
        writer.close_and_drain().await;
    }

    #[tokio::test(start_paused = true)]
    async fn timeout_freezes_once_and_late_worker_only_releases_resources() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let mut writer_config = config();
        writer_config.completion_timeout_seconds = 120;
        let writer = ArtifactWriter::start_inner(root, writer_config, hook.clone()).await;
        let handle = writer.capture(request(0, Bytes::from_static(b"slow")));
        hook.wait_started().await;
        let queued = writer.capture(request(1, Bytes::from_static(b"queued behind slow")));

        tokio::time::advance(Duration::from_secs(121)).await;
        let manifest = handle.resolve().await.unwrap();
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::CompletionTimeout)
        );
        assert_eq!(
            queued.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV2::CompletionTimeout),
            "completion timeout starts at admission, not worker start"
        );
        hook.release();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.in_flight == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        assert_eq!(writer.runtime_snapshot().success_total, 0);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn worker_panic_returns_typed_failure_and_unwinds_every_reservation() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(PanicHook(AtomicBool::new(false)));
        let writer = ArtifactWriter::start_inner(root, config(), hook).await;
        let manifest = writer
            .capture(request(0, Bytes::from_static(b"panic")))
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::WriterUnavailable)
        );
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.in_flight == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        writer.close_and_drain().await;
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_timeout_freezes_running_and_queued_handles_without_leaking_budgets() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let mut writer_config = config();
        writer_config.completion_timeout_seconds = 360;
        writer_config.shutdown_drain_timeout_seconds = 120;
        let writer = Arc::new(ArtifactWriter::start_inner(root, writer_config, hook.clone()).await);
        let running = writer.capture(request(0, Bytes::from_static(b"running")));
        hook.wait_started().await;
        let queued = writer.capture(request(1, Bytes::from_static(b"queued")));

        let shutdown_writer = Arc::clone(&writer);
        let shutdown = tokio::spawn(async move { shutdown_writer.close_and_drain().await });
        while writer.runtime_snapshot().lifecycle != ArtifactRuntimeLifecycle::Draining {
            tokio::task::yield_now().await;
        }
        tokio::time::advance(Duration::from_secs(121)).await;
        shutdown.await.unwrap();
        assert_eq!(
            running.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV2::ShutdownInterrupted)
        );
        assert_eq!(
            queued.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV2::ShutdownInterrupted)
        );
        hook.release();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.in_flight == 0
                && snapshot.queue_depth == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        assert_eq!(
            writer.runtime_snapshot().lifecycle,
            ArtifactRuntimeLifecycle::Closed
        );
    }

    #[test]
    fn timed_out_blocking_write_does_not_hold_tokio_runtime_shutdown() {
        let hook = Arc::new(BlockingHook::new());
        let worker_hook = Arc::clone(&hook);
        let (exited_sender, exited_receiver) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let (_temp, root) = root_fixture();
                let mut writer_config = config();
                writer_config.completion_timeout_seconds = 360;
                writer_config.shutdown_drain_timeout_seconds = 0;
                let writer =
                    ArtifactWriter::start_inner(root, writer_config, worker_hook.clone()).await;
                let _running = writer.capture(request(0, Bytes::from_static(b"blocked")));
                worker_hook.wait_started().await;
                writer.close_and_drain().await;
            });
            drop(runtime);
            let _ = exited_sender.send(());
        });

        let exited = exited_receiver.recv_timeout(Duration::from_secs(1)).is_ok();
        hook.release();
        assert!(
            exited,
            "Artifact I/O past its deadline must not keep Tokio runtime shutdown alive"
        );
    }

    #[tokio::test]
    async fn dropping_capture_handle_does_not_cancel_or_duplicate_the_business_write() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(root, config()).await;
        drop(writer.capture(request(0, Bytes::from_static(b"cancelled waiter"))));
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.success_total == 1
                && snapshot.in_flight == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        assert_eq!(writer.runtime_snapshot().failure_total, 0);
        writer.close_and_drain().await;
    }

    #[test]
    fn gzip_reservation_bound_and_free_threshold_use_checked_conservative_arithmetic() {
        for size in [0, 1, 16_384, 1024 * 1024, 512 * 1024 * 1024] {
            assert!(gzip_worst_case_reservation(size).unwrap() >= size as u64 + 18);
        }
        let mut value = 0x1234_5678_u32;
        let incompressible = (0..2 * 1024 * 1024)
            .map(|_| {
                value ^= value << 13;
                value ^= value >> 17;
                value ^= value << 5;
                value as u8
            })
            .collect::<Vec<_>>();
        let mut encoder = GzBuilder::new()
            .mtime(0)
            .operating_system(255)
            .write(Vec::new(), Compression::new(6));
        encoder.write_all(&incompressible).unwrap();
        let stored = encoder.finish().unwrap();
        assert!(stored.len() as u64 <= gzip_worst_case_reservation(incompressible.len()).unwrap());
        assert_eq!(free_threshold(1_001, 1, 5), Some(51));
        assert_eq!(free_threshold(1_000, 100, 5), Some(100));
        assert_eq!(free_threshold(u64::MAX, 1, 50), None);
    }
}
