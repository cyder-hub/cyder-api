use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc as std_mpsc,
    },
    thread,
    time::Duration,
};

use bytes::Bytes;
use chrono::Utc;
use rand::Rng;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactCaptureCompletion, ArtifactCaptureHandle, ArtifactCaptureRequestPartsV3,
    ArtifactCaptureRequestV3, ArtifactFailureCodeV3, ArtifactInitialManifestV3,
    ArtifactPartialReasonV3, ArtifactRuntimeLifecycle, ArtifactRuntimeSnapshot, ArtifactStore,
    ArtifactStreamAppendErrorV3, ArtifactStreamCapture, ArtifactStreamCaptureRequestPartsV3,
    ArtifactStreamCaptureRequestV3, ArtifactStreamFinalOutcomeV3, ArtifactStreamSession,
    ArtifactStreamSessionBackend, CompleteArtifactManifestInputV3, FailedArtifactManifestInputV3,
    PartialArtifactManifestInputV3,
    local::{
        LocalArtifactRoot, LocalArtifactStreamWriter, LocalArtifactWriteError,
        LocalArtifactWriteSuccess, LocalFilesystemCapacity,
    },
};
use crate::{config::RequestArtifactConfig, service::request_evidence::RequestRecordId};

pub(crate) struct ArtifactWriter {
    sender: Mutex<Option<mpsc::Sender<ArtifactWriterCommand>>>,
    dispatcher: Mutex<Option<JoinHandle<()>>>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    worker_capacity: Arc<Semaphore>,
    force_shutdown: CancellationToken,
    pub(super) root: Arc<LocalArtifactRoot>,
    shared: Arc<ArtifactWriterShared>,
    stream_cores: Mutex<Vec<Weak<ArtifactStreamCore>>>,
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
            stream_cores: Mutex::new(Vec::new()),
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
    pub(crate) fn capture(&self, request: ArtifactCaptureRequestV3) -> ArtifactCaptureHandle {
        self.capture_inner(request, None)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV3> {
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
        request: ArtifactCaptureRequestV3,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        self.capture_inner(request, Some(reservation))
    }

    pub(crate) fn runtime_snapshot(&self) -> ArtifactRuntimeSnapshot {
        self.shared.snapshot()
    }

    #[cfg(test)]
    pub(crate) fn start_stream(
        &self,
        request: ArtifactStreamCaptureRequestV3,
    ) -> ArtifactStreamCapture {
        self.start_stream_inner(request)
    }

    pub(crate) fn owns_artifact(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKindV3,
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
        self.force_stream_sessions(ArtifactFailureCodeV3::ShutdownInterrupted);
        self.blocking_executor.close();
        self.shared.mark_closed();
    }

    fn capture_inner(
        &self,
        request: ArtifactCaptureRequestV3,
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
            return self.ready_failure(metadata, ArtifactFailureCodeV3::WriterUnavailable);
        };

        if !self.shared.is_accepting() {
            return self.ready_failure(metadata, ArtifactFailureCodeV3::WriterUnavailable);
        }

        let item_permit = match Arc::clone(&self.shared.item_capacity).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCodeV3::ItemCapacityExhausted);
            }
        };
        let disk_reservation = match gzip_worst_case_reservation(parts.body.len()) {
            Some(value) => value,
            None => {
                return self.ready_failure(metadata, ArtifactFailureCodeV3::DiskReserveExhausted);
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
                    ArtifactFailureCodeV3::ByteCapacityExhausted
                }
                ArtifactPlaintextReservationError::AlreadyTransferred
                | ArtifactPlaintextReservationError::DifferentWriter => {
                    ArtifactFailureCodeV3::WriterUnavailable
                }
            };
            return self.ready_failure(metadata, code);
        }
        let plaintext_reservation = match plaintext_reservation.transfer_to(&self.shared) {
            Ok(reservation) => reservation,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCodeV3::WriterUnavailable);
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
        let fallback = metadata.failed_manifest(ArtifactFailureCodeV3::WriterUnavailable);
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

        match sender.try_send(ArtifactWriterCommand::Finite(submission)) {
            Ok(()) => handle,
            Err(error) => {
                let (code, submission) = match error {
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Finite(
                        submission,
                    )) => (ArtifactFailureCodeV3::WriterUnavailable, submission),
                    mpsc::error::TrySendError::Full(ArtifactWriterCommand::Finite(submission)) => {
                        (ArtifactFailureCodeV3::ItemCapacityExhausted, submission)
                    }
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Stream(_))
                    | mpsc::error::TrySendError::Full(ArtifactWriterCommand::Stream(_)) => {
                        unreachable!("finite submission must remain finite on send failure")
                    }
                };
                self.shared.record_failure(code);
                submission.complete_failed(code);
                handle
            }
        }
    }

    fn start_stream_inner(&self, request: ArtifactStreamCaptureRequestV3) -> ArtifactStreamCapture {
        let parts = request.into_parts();
        let metadata = CaptureMetadata::from_stream_parts(&parts);
        let Some(sender) = self
            .sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .as_ref()
            .cloned()
        else {
            let handle = self.ready_failure(metadata, ArtifactFailureCodeV3::WriterUnavailable);
            return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
        };
        if !self.shared.is_accepting() {
            let handle = self.ready_failure(metadata, ArtifactFailureCodeV3::WriterUnavailable);
            return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
        }
        let item_permit = match Arc::clone(&self.shared.item_capacity).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                let handle =
                    self.ready_failure(metadata, ArtifactFailureCodeV3::ItemCapacityExhausted);
                return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
            }
        };
        let disk_bytes = match gzip_worst_case_reservation(0) {
            Some(bytes) => bytes,
            None => {
                let handle =
                    self.ready_failure(metadata, ArtifactFailureCodeV3::DiskReserveExhausted);
                return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
            }
        };
        let disk_reservation = match self.shared.try_reserve_stream_disk(disk_bytes) {
            Ok(reservation) => reservation,
            Err(code) => {
                let handle = self.ready_failure(metadata, code);
                return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
            }
        };
        let ownership = ArtifactOwnershipGuard::new(
            Arc::clone(&self.shared),
            metadata.request_id.clone(),
            metadata.artifact_kind,
        );
        let fallback = metadata.failed_manifest(ArtifactFailureCodeV3::WriterUnavailable);
        let (completion, handle) =
            ArtifactCaptureHandle::pending_owned(fallback, ownership.clone());
        let core = Arc::new(ArtifactStreamCore::new(
            metadata,
            Arc::clone(&self.shared),
            completion,
            ownership,
            disk_reservation,
        ));
        self.shared.mark_stream_started();
        {
            let mut cores = self
                .stream_cores
                .lock()
                .expect("Artifact stream registry mutex poisoned");
            cores.retain(|core| core.strong_count() > 0);
            cores.push(Arc::downgrade(&core));
        }

        let (successor, predecessor) = oneshot::channel();
        let command = ArtifactStreamCommand {
            core: Arc::clone(&core),
            operation: ArtifactStreamOperation::Start,
            predecessor: None,
            _sequence_completion: StreamSequenceCompletion::new(successor),
            _queue: StreamQueueReservation::operation(Arc::clone(&self.shared), item_permit),
            _plaintext_reservation: None,
            deadline: None,
        };
        match sender.try_send(ArtifactWriterCommand::Stream(command)) {
            Ok(()) => {
                let backend = ActiveArtifactStreamSession {
                    sender,
                    core,
                    predecessor: Some(predecessor),
                    accepted_plaintext_bytes: 0,
                    degradation: None,
                    completion_timeout: self.completion_timeout,
                    force_shutdown: self.force_shutdown.clone(),
                };
                ArtifactStreamCapture::new(ArtifactStreamSession::active(backend), handle)
            }
            Err(error) => {
                let code = match error {
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Stream(_)) => {
                        ArtifactFailureCodeV3::WriterUnavailable
                    }
                    mpsc::error::TrySendError::Full(ArtifactWriterCommand::Stream(_)) => {
                        ArtifactFailureCodeV3::ItemCapacityExhausted
                    }
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Finite(_))
                    | mpsc::error::TrySendError::Full(ArtifactWriterCommand::Finite(_)) => {
                        unreachable!("stream submission must remain stream on send failure")
                    }
                };
                core.complete_failed(code);
                core.release_disk_lease();
                ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle)
            }
        }
    }

    fn ready_failure(
        &self,
        metadata: CaptureMetadata,
        code: ArtifactFailureCodeV3,
    ) -> ArtifactCaptureHandle {
        self.shared.record_failure(code);
        ArtifactCaptureHandle::ready(metadata.failed_manifest(code))
    }

    fn force_stream_sessions(&self, code: ArtifactFailureCodeV3) {
        let mut cores = self
            .stream_cores
            .lock()
            .expect("Artifact stream registry mutex poisoned");
        for core in cores.iter().filter_map(Weak::upgrade) {
            core.complete_failed(code);
            core.release_disk_lease();
        }
        cores.clear();
    }
}

impl ArtifactStore for ArtifactWriter {
    fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV3> {
        ArtifactWriter::try_reserve_plaintext(self, plaintext_bytes)
    }

    fn capture(&self, request: ArtifactCaptureRequestV3) -> ArtifactCaptureHandle {
        self.capture_inner(request, None)
    }

    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequestV3,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        ArtifactWriter::capture_with_plaintext_reservation(self, request, reservation)
    }

    fn start_stream(&self, request: ArtifactStreamCaptureRequestV3) -> ArtifactStreamCapture {
        self.start_stream_inner(request)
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
        self.force_stream_sessions(ArtifactFailureCodeV3::ShutdownInterrupted);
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
    mut receiver: mpsc::Receiver<ArtifactWriterCommand>,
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
                while let Ok(command) = receiver.try_recv() {
                    command.complete_failed(
                        ArtifactFailureCodeV3::ShutdownInterrupted,
                        &shared,
                    );
                }
                while tasks.join_next().await.is_some() {}
                break;
            }
            result = tasks.join_next(), if !tasks.is_empty() => {
                if result.is_some_and(|result| result.is_err()) {
                    shared.mark_degraded();
                }
            }
            command = receiver.recv(), if intake_open => {
                let Some(command) = command else {
                    intake_open = false;
                    continue;
                };
                let submission = match command {
                    ArtifactWriterCommand::Finite(submission) => submission,
                    ArtifactWriterCommand::Stream(command) => {
                        tasks.spawn(run_stream_command(
                            command,
                            Arc::clone(&worker_capacity),
                            Arc::clone(&blocking_executor),
                            Arc::clone(&shared),
                            Arc::clone(&root),
                            force_shutdown.clone(),
                            #[cfg(test)]
                            Arc::clone(&worker_hook),
                        ));
                        continue;
                    }
                };
                let deadline = submission.deadline;
                let permit = tokio::select! {
                    biased;
                    () = force_shutdown.cancelled() => {
                        shared.record_failure(ArtifactFailureCodeV3::ShutdownInterrupted);
                        submission.complete_failed(ArtifactFailureCodeV3::ShutdownInterrupted);
                        continue;
                    }
                    () = tokio::time::sleep_until(deadline) => {
                        shared.record_failure(ArtifactFailureCodeV3::CompletionTimeout);
                        submission.complete_failed(ArtifactFailureCodeV3::CompletionTimeout);
                        continue;
                    }
                    permit = Arc::clone(&worker_capacity).acquire_owned() => permit,
                };
                let Ok(permit) = permit else {
                    shared.record_failure(ArtifactFailureCodeV3::WriterUnavailable);
                    submission.complete_failed(ArtifactFailureCodeV3::WriterUnavailable);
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
        shared.record_failure(ArtifactFailureCodeV3::WriterUnavailable);
        shared.mark_degraded();
        let _ =
            completion.complete(metadata.failed_manifest(ArtifactFailureCodeV3::WriterUnavailable));
        return;
    };

    enum CompletionResult {
        Worker(Result<LocalArtifactWriteSuccess, ArtifactFailureCodeV3>),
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
            shared.record_failure(ArtifactFailureCodeV3::WriterUnavailable);
            shared.mark_degraded();
            metadata.failed_manifest(ArtifactFailureCodeV3::WriterUnavailable)
        }
        CompletionResult::Timeout => {
            shared.record_failure(ArtifactFailureCodeV3::CompletionTimeout);
            shared.mark_degraded();
            metadata.failed_manifest(ArtifactFailureCodeV3::CompletionTimeout)
        }
        CompletionResult::Shutdown => {
            shared.record_failure(ArtifactFailureCodeV3::ShutdownInterrupted);
            metadata.failed_manifest(ArtifactFailureCodeV3::ShutdownInterrupted)
        }
    };
    let _ = completion.complete(manifest);
}

async fn run_stream_command(
    mut command: ArtifactStreamCommand,
    worker_capacity: Arc<Semaphore>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    shared: Arc<ArtifactWriterShared>,
    root: Arc<LocalArtifactRoot>,
    force_shutdown: CancellationToken,
    #[cfg(test)] worker_hook: Arc<dyn ArtifactWorkerHook>,
) {
    enum AwaitResult<T> {
        Ready(T),
        Timeout,
        Shutdown,
    }

    let wait_for_turn = async {
        if let Some(predecessor) = command.predecessor.take() {
            let _ = predecessor.await;
        }
    };
    let turn = match command.deadline {
        Some(deadline) => tokio::select! {
            biased;
            () = force_shutdown.cancelled() => AwaitResult::Shutdown,
            () = tokio::time::sleep_until(deadline) => AwaitResult::Timeout,
            () = wait_for_turn => AwaitResult::Ready(()),
        },
        None => tokio::select! {
            biased;
            () = force_shutdown.cancelled() => AwaitResult::Shutdown,
            () = wait_for_turn => AwaitResult::Ready(()),
        },
    };
    match turn {
        AwaitResult::Ready(()) => {}
        AwaitResult::Timeout => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV3::CompletionTimeout);
            return;
        }
        AwaitResult::Shutdown => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV3::ShutdownInterrupted);
            return;
        }
    }

    let acquire = Arc::clone(&worker_capacity).acquire_owned();
    let permit = match command.deadline {
        Some(deadline) => tokio::select! {
            biased;
            () = force_shutdown.cancelled() => AwaitResult::Shutdown,
            () = tokio::time::sleep_until(deadline) => AwaitResult::Timeout,
            permit = acquire => AwaitResult::Ready(permit),
        },
        None => tokio::select! {
            biased;
            () = force_shutdown.cancelled() => AwaitResult::Shutdown,
            permit = acquire => AwaitResult::Ready(permit),
        },
    };
    let permit = match permit {
        AwaitResult::Ready(Ok(permit)) => permit,
        AwaitResult::Ready(Err(_)) => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV3::WriterUnavailable);
            return;
        }
        AwaitResult::Timeout => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV3::CompletionTimeout);
            return;
        }
        AwaitResult::Shutdown => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV3::ShutdownInterrupted);
            return;
        }
    };

    let operation = command.operation;
    let terminal = operation.is_terminal();
    let stream_disk = if terminal {
        command.core.take_disk_lease()
    } else {
        command.core.disk_lease()
    };
    let core = Arc::clone(&command.core);
    let plaintext_reservation = command._plaintext_reservation.take();
    drop(command._queue);
    let in_flight = InFlightReservation::new(Arc::clone(&shared));
    let worker_core = Arc::clone(&core);
    let worker_shared = Arc::clone(&shared);
    #[cfg(test)]
    let operation_kind = operation.kind();
    let worker = blocking_executor.submit(move || {
        let _worker_permit = permit;
        let _plaintext_reservation = plaintext_reservation;
        let _stream_disk = stream_disk;
        let _in_flight = in_flight;
        #[cfg(test)]
        {
            worker_hook.before_execute();
            if let Some(code) = worker_hook.stream_failure(operation_kind) {
                return Err(code);
            }
        }
        execute_blocking_stream_operation(root, worker_shared, worker_core, operation)
    });
    let Ok(mut worker) = worker else {
        shared.mark_degraded();
        core.complete_failed(ArtifactFailureCodeV3::WriterUnavailable);
        return;
    };

    enum WorkerResult {
        Completed(Result<Option<ArtifactInitialManifestV3>, ArtifactFailureCodeV3>),
        Panicked,
        Timeout,
        Shutdown,
    }
    let result = match command.deadline {
        Some(deadline) => tokio::select! {
            biased;
            () = force_shutdown.cancelled() => WorkerResult::Shutdown,
            () = tokio::time::sleep_until(deadline) => WorkerResult::Timeout,
            result = &mut worker => match result {
                Ok(Ok(result)) => WorkerResult::Completed(result),
                Ok(Err(_)) | Err(_) => WorkerResult::Panicked,
            },
        },
        None => tokio::select! {
            biased;
            () = force_shutdown.cancelled() => WorkerResult::Shutdown,
            result = &mut worker => match result {
                Ok(Ok(result)) => WorkerResult::Completed(result),
                Ok(Err(_)) | Err(_) => WorkerResult::Panicked,
            },
        },
    };
    match result {
        WorkerResult::Completed(Ok(Some(manifest))) => core.complete_manifest(manifest),
        WorkerResult::Completed(Ok(None)) => {}
        WorkerResult::Completed(Err(code)) => core.complete_failed(code),
        WorkerResult::Panicked => {
            shared.mark_degraded();
            core.complete_failed(ArtifactFailureCodeV3::WriterUnavailable);
        }
        WorkerResult::Timeout => {
            shared.mark_degraded();
            core.complete_failed(ArtifactFailureCodeV3::CompletionTimeout);
        }
        WorkerResult::Shutdown => {
            core.complete_failed(ArtifactFailureCodeV3::ShutdownInterrupted);
        }
    }
}

fn execute_blocking_stream_operation(
    root: Arc<LocalArtifactRoot>,
    shared: Arc<ArtifactWriterShared>,
    core: Arc<ArtifactStreamCore>,
    operation: ArtifactStreamOperation,
) -> Result<Option<ArtifactInitialManifestV3>, ArtifactFailureCodeV3> {
    let mut state = core
        .worker_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match operation {
        ArtifactStreamOperation::Start => {
            if !matches!(*state, ArtifactStreamWorkerState::Pending) {
                return Err(ArtifactFailureCodeV3::WriterUnavailable);
            }
            let capacity = root.filesystem_capacity().map_err(|_| {
                shared.mark_degraded();
                ArtifactFailureCodeV3::WriterUnavailable
            })?;
            shared.validate_worker_probe(capacity)?;
            let nonce = super::local::ArtifactStagingNonceV1::from_bytes(rand::rng().random());
            let writer = root
                .start_artifact_stream(
                    core.metadata.request_id.clone(),
                    core.metadata.artifact_kind,
                    nonce,
                )
                .map_err(map_local_write_error)?;
            *state = ArtifactStreamWorkerState::Active(writer);
            Ok(None)
        }
        ArtifactStreamOperation::Append(batch) => {
            let ArtifactStreamWorkerState::Active(writer) = &mut *state else {
                return match *state {
                    ArtifactStreamWorkerState::Failed(code) => Err(code),
                    _ => Err(ArtifactFailureCodeV3::WriterUnavailable),
                };
            };
            if let Err(error) = writer.append(&batch) {
                let code = map_local_write_error(error);
                let previous =
                    std::mem::replace(&mut *state, ArtifactStreamWorkerState::Failed(code));
                if let ArtifactStreamWorkerState::Active(writer) = previous {
                    let _ = writer.abort(&root);
                }
                return Err(code);
            }
            Ok(None)
        }
        ArtifactStreamOperation::Finish(outcome) => {
            let previous = std::mem::replace(&mut *state, ArtifactStreamWorkerState::Finalized);
            match previous {
                ArtifactStreamWorkerState::Active(writer) => {
                    let (success, original_size_bytes) =
                        writer.finalize(&root).map_err(map_local_write_error)?;
                    let manifest = match outcome {
                        ArtifactStreamFinalOutcomeV3::Complete => core
                            .metadata
                            .complete_stream_manifest(success, original_size_bytes),
                        ArtifactStreamFinalOutcomeV3::Partial(reason) => core
                            .metadata
                            .partial_stream_manifest(success, original_size_bytes, reason),
                    };
                    Ok(Some(manifest))
                }
                ArtifactStreamWorkerState::Failed(code) => Err(code),
                ArtifactStreamWorkerState::Pending | ArtifactStreamWorkerState::Finalized => {
                    Err(ArtifactFailureCodeV3::WriterUnavailable)
                }
            }
        }
        ArtifactStreamOperation::Abort(code) => {
            let previous = std::mem::replace(&mut *state, ArtifactStreamWorkerState::Finalized);
            if let ArtifactStreamWorkerState::Active(writer) = previous {
                let _ = writer.abort(&root);
            }
            core.complete_aborted(code);
            Ok(None)
        }
    }
}

fn execute_blocking_write(
    root: Arc<LocalArtifactRoot>,
    shared: Arc<ArtifactWriterShared>,
    metadata: CaptureMetadata,
    body: Bytes,
) -> Result<LocalArtifactWriteSuccess, ArtifactFailureCodeV3> {
    let capacity = root.filesystem_capacity().map_err(|_| {
        shared.mark_degraded();
        ArtifactFailureCodeV3::WriterUnavailable
    })?;
    shared.validate_worker_probe(capacity)?;
    let nonce = super::local::ArtifactStagingNonceV1::from_bytes(rand::rng().random());
    root.write_artifact(metadata.request_id, metadata.artifact_kind, &body, nonce)
        .map_err(map_local_write_error)
}

fn map_local_write_error(error: LocalArtifactWriteError) -> ArtifactFailureCodeV3 {
    match error {
        LocalArtifactWriteError::Compression => ArtifactFailureCodeV3::CompressionFailed,
        LocalArtifactWriteError::ObjectConflict => ArtifactFailureCodeV3::ObjectConflict,
        LocalArtifactWriteError::Finalize(_)
        | LocalArtifactWriteError::InspectExisting(_)
        | LocalArtifactWriteError::InspectExistingIo { .. }
        | LocalArtifactWriteError::InspectExistingChanged => {
            ArtifactFailureCodeV3::ObjectFinalizeFailed
        }
        LocalArtifactWriteError::Create(_)
        | LocalArtifactWriteError::Write
        | LocalArtifactWriteError::SyncFile(_)
        | LocalArtifactWriteError::SizeOverflow => ArtifactFailureCodeV3::ObjectWriteFailed,
        #[cfg(test)]
        LocalArtifactWriteError::Injected { .. } => ArtifactFailureCodeV3::ObjectWriteFailed,
    }
}

#[derive(Clone)]
struct CaptureMetadata {
    request_id: RequestRecordId,
    artifact_kind: super::ArtifactKindV3,
    content_type: super::ArtifactContentTypeV3,
    content_encoding: super::ArtifactContentEncodingV3,
    original_size_bytes: i64,
    captured_at: i64,
}

impl CaptureMetadata {
    fn from_parts(parts: &ArtifactCaptureRequestPartsV3) -> Self {
        Self {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: parts.original_size_bytes,
            captured_at: parts.captured_at,
        }
    }

    fn from_stream_parts(parts: &ArtifactStreamCaptureRequestPartsV3) -> Self {
        Self {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: 0,
            captured_at: parts.captured_at,
        }
    }

    fn failed_manifest(&self, failure_code: ArtifactFailureCodeV3) -> ArtifactInitialManifestV3 {
        self.failed_stream_manifest(failure_code, self.original_size_bytes)
    }

    fn failed_stream_manifest(
        &self,
        failure_code: ArtifactFailureCodeV3,
        original_size_bytes: i64,
    ) -> ArtifactInitialManifestV3 {
        self.failed_manifest_with_original_size(failure_code, Some(original_size_bytes))
    }

    fn failed_manifest_with_original_size(
        &self,
        failure_code: ArtifactFailureCodeV3,
        original_size_bytes: Option<i64>,
    ) -> ArtifactInitialManifestV3 {
        ArtifactInitialManifestV3::try_failed(FailedArtifactManifestInputV3 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            failure_code,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes,
            captured_at: self.captured_at,
        })
        .expect("validated capture metadata must create a failed Artifact manifest")
    }

    fn complete_manifest(&self, success: LocalArtifactWriteSuccess) -> ArtifactInitialManifestV3 {
        self.complete_stream_manifest(success, self.original_size_bytes)
    }

    fn complete_stream_manifest(
        &self,
        success: LocalArtifactWriteSuccess,
        original_size_bytes: i64,
    ) -> ArtifactInitialManifestV3 {
        ArtifactInitialManifestV3::try_complete(CompleteArtifactManifestInputV3 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes,
            stored_size_bytes: success.stored_size_bytes,
            content_sha256: success.content_sha256,
            object_sha256: success.object_sha256,
            object_key: success.final_key.object_key().clone(),
            captured_at: self.captured_at,
        })
        .expect("validated Local write result must create a complete Artifact manifest")
    }

    fn partial_stream_manifest(
        &self,
        success: LocalArtifactWriteSuccess,
        original_size_bytes: i64,
        partial_reason: ArtifactPartialReasonV3,
    ) -> ArtifactInitialManifestV3 {
        ArtifactInitialManifestV3::try_partial(PartialArtifactManifestInputV3 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            partial_reason,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes,
            stored_size_bytes: success.stored_size_bytes,
            content_sha256: success.content_sha256,
            object_sha256: success.object_sha256,
            object_key: success.final_key.object_key().clone(),
            captured_at: self.captured_at,
        })
        .expect("validated Local stream result must create a partial Artifact manifest")
    }
}

enum ArtifactWriterCommand {
    Finite(ArtifactSubmission),
    Stream(ArtifactStreamCommand),
}

impl ArtifactWriterCommand {
    fn complete_failed(self, code: ArtifactFailureCodeV3, shared: &ArtifactWriterShared) {
        match self {
            Self::Finite(submission) => {
                shared.record_failure(code);
                submission.complete_failed(code);
            }
            Self::Stream(command) => command.core.complete_failed(code),
        }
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

struct ArtifactStreamCommand {
    core: Arc<ArtifactStreamCore>,
    operation: ArtifactStreamOperation,
    predecessor: Option<oneshot::Receiver<()>>,
    _sequence_completion: StreamSequenceCompletion,
    _queue: StreamQueueReservation,
    _plaintext_reservation: Option<ArtifactPlaintextTransfer>,
    deadline: Option<tokio::time::Instant>,
}

enum ArtifactStreamOperation {
    Start,
    Append(Bytes),
    Finish(ArtifactStreamFinalOutcomeV3),
    Abort(ArtifactFailureCodeV3),
}

impl ArtifactStreamOperation {
    const fn is_terminal(&self) -> bool {
        matches!(self, Self::Finish(_) | Self::Abort(_))
    }

    #[cfg(test)]
    const fn kind(&self) -> ArtifactStreamOperationKind {
        match self {
            Self::Start => ArtifactStreamOperationKind::Start,
            Self::Append(_) => ArtifactStreamOperationKind::Append,
            Self::Finish(_) => ArtifactStreamOperationKind::Finish,
            Self::Abort(_) => ArtifactStreamOperationKind::Abort,
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactStreamOperationKind {
    Start,
    Append,
    Finish,
    Abort,
}

struct StreamSequenceCompletion(Option<oneshot::Sender<()>>);

impl StreamSequenceCompletion {
    const fn new(sender: oneshot::Sender<()>) -> Self {
        Self(Some(sender))
    }
}

impl Drop for StreamSequenceCompletion {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

enum ArtifactStreamWorkerState {
    Pending,
    Active(LocalArtifactStreamWriter),
    Failed(ArtifactFailureCodeV3),
    Finalized,
}

struct ArtifactStreamDiskLease {
    reservation: Mutex<ArtifactDiskReservation>,
}

impl ArtifactStreamDiskLease {
    fn grow_to(&self, target_bytes: u64) -> Result<(), ArtifactFailureCodeV3> {
        self.reservation
            .lock()
            .expect("Artifact stream disk reservation mutex poisoned")
            .grow_to(target_bytes)
    }

    fn shrink_to(&self, target_bytes: u64) {
        self.reservation
            .lock()
            .expect("Artifact stream disk reservation mutex poisoned")
            .shrink_to(target_bytes);
    }
}

struct ArtifactStreamCore {
    metadata: CaptureMetadata,
    shared: Arc<ArtifactWriterShared>,
    worker_state: Arc<Mutex<ArtifactStreamWorkerState>>,
    completion: Mutex<Option<ArtifactCaptureCompletion>>,
    disk_lease: Mutex<Option<Arc<ArtifactStreamDiskLease>>>,
    _ownership: ArtifactOwnershipGuard,
    accepted_plaintext_bytes: AtomicU64,
    terminal: AtomicBool,
}

impl ArtifactStreamCore {
    fn new(
        metadata: CaptureMetadata,
        shared: Arc<ArtifactWriterShared>,
        completion: ArtifactCaptureCompletion,
        ownership: ArtifactOwnershipGuard,
        disk_reservation: ArtifactDiskReservation,
    ) -> Self {
        Self {
            metadata,
            shared,
            worker_state: Arc::new(Mutex::new(ArtifactStreamWorkerState::Pending)),
            completion: Mutex::new(Some(completion)),
            disk_lease: Mutex::new(Some(Arc::new(ArtifactStreamDiskLease {
                reservation: Mutex::new(disk_reservation),
            }))),
            _ownership: ownership,
            accepted_plaintext_bytes: AtomicU64::new(0),
            terminal: AtomicBool::new(false),
        }
    }

    fn disk_lease(&self) -> Option<Arc<ArtifactStreamDiskLease>> {
        self.disk_lease
            .lock()
            .expect("Artifact stream disk lease mutex poisoned")
            .as_ref()
            .map(Arc::clone)
    }

    fn take_disk_lease(&self) -> Option<Arc<ArtifactStreamDiskLease>> {
        self.disk_lease
            .lock()
            .expect("Artifact stream disk lease mutex poisoned")
            .take()
    }

    fn release_disk_lease(&self) {
        self.take_disk_lease();
    }

    fn grow_disk_to(&self, target_bytes: u64) -> Result<(), ArtifactFailureCodeV3> {
        self.disk_lease()
            .ok_or(ArtifactFailureCodeV3::WriterUnavailable)?
            .grow_to(target_bytes)
    }

    fn shrink_disk_to(&self, target_bytes: u64) {
        if let Some(lease) = self.disk_lease() {
            lease.shrink_to(target_bytes);
        }
    }

    fn set_accepted_plaintext_bytes(&self, bytes: usize) {
        self.accepted_plaintext_bytes
            .store(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Release);
    }

    fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Acquire)
    }

    fn complete_failed(&self, code: ArtifactFailureCodeV3) {
        let original_size_bytes =
            i64::try_from(self.accepted_plaintext_bytes.load(Ordering::Acquire))
                .unwrap_or(i64::MAX);
        self.complete_manifest(
            self.metadata
                .failed_stream_manifest(code, original_size_bytes),
        );
    }

    fn complete_aborted(&self, code: ArtifactFailureCodeV3) {
        let original_size_bytes =
            i64::try_from(self.accepted_plaintext_bytes.load(Ordering::Acquire))
                .unwrap_or(i64::MAX);
        self.complete_manifest_inner(
            self.metadata
                .failed_stream_manifest(code, original_size_bytes),
            false,
        );
    }

    fn complete_manifest(&self, manifest: ArtifactInitialManifestV3) {
        self.complete_manifest_inner(manifest, true);
    }

    fn complete_manifest_inner(
        &self,
        manifest: ArtifactInitialManifestV3,
        degrade_storage_failure: bool,
    ) {
        let completion = self
            .completion
            .lock()
            .expect("Artifact stream completion mutex poisoned")
            .take();
        let Some(completion) = completion else {
            return;
        };
        if self.terminal.swap(true, Ordering::AcqRel) {
            return;
        }
        self.release_disk_lease();
        if let Some(code) = manifest.failure_code() {
            if degrade_storage_failure {
                self.shared.record_failure(code);
            } else {
                self.shared.record_non_degrading_failure(code);
            }
        }
        self.shared.record_stream_outcome(&manifest);
        self.shared.release_stream_active();
        let _ = completion.complete(manifest);
    }
}

struct ActiveArtifactStreamSession {
    sender: mpsc::Sender<ArtifactWriterCommand>,
    core: Arc<ArtifactStreamCore>,
    predecessor: Option<oneshot::Receiver<()>>,
    accepted_plaintext_bytes: usize,
    degradation: Option<ArtifactStreamAppendErrorV3>,
    completion_timeout: Duration,
    force_shutdown: CancellationToken,
}

impl ActiveArtifactStreamSession {
    fn degrade(
        &mut self,
        partial_reason: ArtifactPartialReasonV3,
        failure_code: ArtifactFailureCodeV3,
    ) -> ArtifactStreamAppendErrorV3 {
        if let Some(error) = self.degradation {
            return error;
        }
        let error = ArtifactStreamAppendErrorV3::new(partial_reason, failure_code);
        self.core.shared.record_failure(failure_code);
        self.degradation = Some(error);
        error
    }

    fn schedule_terminal(self, requested_outcome: ArtifactStreamFinalOutcomeV3) {
        let outcome = self.degradation.map_or(requested_outcome, |error| {
            ArtifactStreamFinalOutcomeV3::Partial(error.partial_reason())
        });
        self.spawn_terminal(ArtifactStreamOperation::Finish(outcome));
    }

    fn schedule_abort(self) {
        self.spawn_terminal(ArtifactStreamOperation::Abort(
            ArtifactFailureCodeV3::WriterUnavailable,
        ));
    }

    fn spawn_terminal(mut self, operation: ArtifactStreamOperation) {
        let deadline = tokio::time::Instant::now() + self.completion_timeout;
        let sender = self.sender.clone();
        let shared = Arc::clone(&self.core.shared);
        let core = Arc::clone(&self.core);
        let predecessor = self.predecessor.take();
        let force_shutdown = self.force_shutdown.clone();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            core.complete_failed(ArtifactFailureCodeV3::WriterUnavailable);
            core.release_disk_lease();
            return;
        };
        runtime.spawn(async move {
            let permit = tokio::select! {
                biased;
                () = force_shutdown.cancelled() => {
                    core.complete_failed(ArtifactFailureCodeV3::ShutdownInterrupted);
                    return;
                }
                () = tokio::time::sleep_until(deadline) => {
                    core.complete_failed(ArtifactFailureCodeV3::CompletionTimeout);
                    return;
                }
                permit = Arc::clone(&shared.item_capacity).acquire_owned() => permit,
            };
            let Ok(permit) = permit else {
                core.complete_failed(ArtifactFailureCodeV3::WriterUnavailable);
                return;
            };
            let (successor, _tail) = oneshot::channel();
            let command = ArtifactStreamCommand {
                core: Arc::clone(&core),
                operation,
                predecessor,
                _sequence_completion: StreamSequenceCompletion::new(successor),
                _queue: StreamQueueReservation::operation(Arc::clone(&shared), permit),
                _plaintext_reservation: None,
                deadline: Some(deadline),
            };
            if sender
                .send(ArtifactWriterCommand::Stream(command))
                .await
                .is_err()
            {
                core.complete_failed(if force_shutdown.is_cancelled() {
                    ArtifactFailureCodeV3::ShutdownInterrupted
                } else {
                    ArtifactFailureCodeV3::WriterUnavailable
                });
            }
        });
    }
}

impl ArtifactStreamSessionBackend for ActiveArtifactStreamSession {
    fn try_append(&mut self, batch: Bytes) -> Result<(), ArtifactStreamAppendErrorV3> {
        if let Some(error) = self.degradation {
            return Err(error);
        }
        if self.core.is_terminal() {
            let error = ArtifactStreamAppendErrorV3::new(
                ArtifactPartialReasonV3::CaptureStorageInterrupted,
                ArtifactFailureCodeV3::WriterUnavailable,
            );
            self.degradation = Some(error);
            return Err(error);
        }
        if batch.is_empty() {
            return Ok(());
        }
        if self.force_shutdown.is_cancelled() {
            return Err(self.degrade(
                ArtifactPartialReasonV3::ShutdownInterrupted,
                ArtifactFailureCodeV3::ShutdownInterrupted,
            ));
        }
        let item_permit = Arc::clone(&self.core.shared.item_capacity)
            .try_acquire_owned()
            .map_err(|_| {
                self.degrade(
                    ArtifactPartialReasonV3::CaptureCapacityExhausted,
                    ArtifactFailureCodeV3::ItemCapacityExhausted,
                )
            })?;
        let mut plaintext = self
            .core
            .shared
            .try_reserve_plaintext(batch.len())
            .map_err(|code| {
                let reason = if code == ArtifactFailureCodeV3::ByteCapacityExhausted {
                    ArtifactPartialReasonV3::CaptureCapacityExhausted
                } else {
                    ArtifactPartialReasonV3::CaptureStorageInterrupted
                };
                self.degrade(reason, code)
            })?;
        let plaintext = plaintext.transfer_to(&self.core.shared).map_err(|_| {
            self.degrade(
                ArtifactPartialReasonV3::CaptureStorageInterrupted,
                ArtifactFailureCodeV3::WriterUnavailable,
            )
        })?;
        let previous_disk =
            gzip_worst_case_reservation(self.accepted_plaintext_bytes).ok_or_else(|| {
                self.degrade(
                    ArtifactPartialReasonV3::CaptureStorageInterrupted,
                    ArtifactFailureCodeV3::DiskReserveExhausted,
                )
            })?;
        let accepted_plaintext_bytes = self
            .accepted_plaintext_bytes
            .checked_add(batch.len())
            .ok_or_else(|| {
                self.degrade(
                    ArtifactPartialReasonV3::CaptureCapacityExhausted,
                    ArtifactFailureCodeV3::ByteCapacityExhausted,
                )
            })?;
        let target_disk =
            gzip_worst_case_reservation(accepted_plaintext_bytes).ok_or_else(|| {
                self.degrade(
                    ArtifactPartialReasonV3::CaptureStorageInterrupted,
                    ArtifactFailureCodeV3::DiskReserveExhausted,
                )
            })?;
        self.core.grow_disk_to(target_disk).map_err(|code| {
            self.degrade(ArtifactPartialReasonV3::CaptureStorageInterrupted, code)
        })?;

        let predecessor = self
            .predecessor
            .take()
            .expect("active Artifact stream must keep a sequence predecessor");
        let (successor, next_predecessor) = oneshot::channel();
        let command = ArtifactStreamCommand {
            core: Arc::clone(&self.core),
            operation: ArtifactStreamOperation::Append(batch.clone()),
            predecessor: Some(predecessor),
            _sequence_completion: StreamSequenceCompletion::new(successor),
            _queue: StreamQueueReservation::batch(
                Arc::clone(&self.core.shared),
                item_permit,
                batch.len(),
            ),
            _plaintext_reservation: Some(plaintext),
            deadline: None,
        };
        match self.sender.try_send(ArtifactWriterCommand::Stream(command)) {
            Ok(()) => {
                self.predecessor = Some(next_predecessor);
                self.accepted_plaintext_bytes = accepted_plaintext_bytes;
                self.core
                    .set_accepted_plaintext_bytes(accepted_plaintext_bytes);
                Ok(())
            }
            Err(error) => {
                let (code, command) = match error {
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Stream(command)) => {
                        (ArtifactFailureCodeV3::WriterUnavailable, command)
                    }
                    mpsc::error::TrySendError::Full(ArtifactWriterCommand::Stream(command)) => {
                        (ArtifactFailureCodeV3::ItemCapacityExhausted, command)
                    }
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Finite(_))
                    | mpsc::error::TrySendError::Full(ArtifactWriterCommand::Finite(_)) => {
                        unreachable!("stream append must remain stream on send failure")
                    }
                };
                self.predecessor = command.predecessor;
                self.core.shrink_disk_to(previous_disk);
                let reason = if code == ArtifactFailureCodeV3::ItemCapacityExhausted {
                    ArtifactPartialReasonV3::CaptureCapacityExhausted
                } else {
                    ArtifactPartialReasonV3::CaptureStorageInterrupted
                };
                Err(self.degrade(reason, code))
            }
        }
    }

    fn finish(self: Box<Self>, outcome: ArtifactStreamFinalOutcomeV3) {
        (*self).schedule_terminal(outcome);
    }

    fn abort(self: Box<Self>) {
        (*self).schedule_abort();
    }
}

struct StreamQueueReservation {
    shared: Arc<ArtifactWriterShared>,
    _permit: OwnedSemaphorePermit,
    batch_bytes: Option<usize>,
}

impl StreamQueueReservation {
    fn operation(shared: Arc<ArtifactWriterShared>, permit: OwnedSemaphorePermit) -> Self {
        shared.mark_queued();
        Self {
            shared,
            _permit: permit,
            batch_bytes: None,
        }
    }

    fn batch(
        shared: Arc<ArtifactWriterShared>,
        permit: OwnedSemaphorePermit,
        batch_bytes: usize,
    ) -> Self {
        shared.mark_queued();
        shared.mark_stream_batch_queued(batch_bytes);
        Self {
            shared,
            _permit: permit,
            batch_bytes: Some(batch_bytes),
        }
    }
}

impl Drop for StreamQueueReservation {
    fn drop(&mut self) {
        if let Some(batch_bytes) = self.batch_bytes {
            self.shared.release_stream_batch_queued(batch_bytes);
        }
        self.shared.release_queue();
    }
}

#[derive(Clone)]
pub(crate) struct ArtifactOwnershipGuard(Arc<ArtifactOwnershipLease>);

struct ArtifactOwnershipLease {
    shared: Arc<ArtifactWriterShared>,
    request_id: RequestRecordId,
    artifact_kind: super::ArtifactKindV3,
}

impl ArtifactOwnershipGuard {
    fn new(
        shared: Arc<ArtifactWriterShared>,
        request_id: RequestRecordId,
        artifact_kind: super::ArtifactKindV3,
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
        artifact_kind: super::ArtifactKindV3,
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
    fn complete_failed(self, code: ArtifactFailureCodeV3) {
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
    stream: bool,
}

impl ArtifactDiskReservation {
    fn grow_to(&mut self, target_bytes: u64) -> Result<(), ArtifactFailureCodeV3> {
        if target_bytes <= self.disk_bytes {
            return Ok(());
        }
        self.shared
            .try_grow_disk(self.disk_bytes, target_bytes, self.stream)?;
        self.disk_bytes = target_bytes;
        Ok(())
    }

    fn shrink_to(&mut self, target_bytes: u64) {
        if target_bytes >= self.disk_bytes {
            return;
        }
        let released = self.disk_bytes - target_bytes;
        self.shared.release_disk(released, self.stream);
        self.disk_bytes = target_bytes;
    }
}

impl Drop for ArtifactDiskReservation {
    fn drop(&mut self) {
        self.shared.release_disk(self.disk_bytes, self.stream);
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
    active_stream_sessions: usize,
    active_stream_sessions_high_water: usize,
    queued_stream_batches: usize,
    queued_stream_batches_high_water: usize,
    buffered_stream_batch_bytes: usize,
    buffered_stream_batch_bytes_high_water: usize,
    owned_artifacts: HashMap<(RequestRecordId, super::ArtifactKindV3), usize>,
    success_total: u64,
    failure_total: u64,
    failures_by_reason: BTreeMap<ArtifactFailureCodeV3, u64>,
    disk_reserved_bytes: u64,
    disk_reserved_high_water: u64,
    stream_disk_reserved_bytes: u64,
    stream_disk_reserved_high_water: u64,
    stream_complete_total: u64,
    stream_partial_total: u64,
    stream_failed_total: u64,
    stream_partial_by_reason: BTreeMap<ArtifactPartialReasonV3, u64>,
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
                active_stream_sessions: 0,
                active_stream_sessions_high_water: 0,
                queued_stream_batches: 0,
                queued_stream_batches_high_water: 0,
                buffered_stream_batch_bytes: 0,
                buffered_stream_batch_bytes_high_water: 0,
                owned_artifacts: HashMap::new(),
                success_total: 0,
                failure_total: 0,
                failures_by_reason: BTreeMap::new(),
                disk_reserved_bytes: 0,
                disk_reserved_high_water: 0,
                stream_disk_reserved_bytes: 0,
                stream_disk_reserved_high_water: 0,
                stream_complete_total: 0,
                stream_partial_total: 0,
                stream_failed_total: 0,
                stream_partial_by_reason: BTreeMap::new(),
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
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV3> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV3::WriterUnavailable);
        }
        let buffered = state
            .buffered_plaintext_bytes
            .checked_add(plaintext_bytes)
            .ok_or(ArtifactFailureCodeV3::ByteCapacityExhausted)?;
        if buffered > self.max_buffered_plaintext_bytes {
            return Err(ArtifactFailureCodeV3::ByteCapacityExhausted);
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
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV3> {
        self.try_reserve_disk_inner(disk_bytes, false)
    }

    fn try_reserve_stream_disk(
        self: &Arc<Self>,
        disk_bytes: u64,
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV3> {
        self.try_reserve_disk_inner(disk_bytes, true)
    }

    fn try_reserve_disk_inner(
        self: &Arc<Self>,
        disk_bytes: u64,
        stream: bool,
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV3> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV3::WriterUnavailable);
        }
        let reserved = state
            .disk_reserved_bytes
            .checked_add(disk_bytes)
            .ok_or(ArtifactFailureCodeV3::DiskReserveExhausted)?;
        let capacity = state
            .filesystem_capacity
            .ok_or(ArtifactFailureCodeV3::WriterUnavailable)?;
        if capacity
            .free_bytes
            .checked_sub(reserved)
            .is_none_or(|remaining| remaining < state.disk_free_threshold_bytes)
        {
            return Err(ArtifactFailureCodeV3::DiskReserveExhausted);
        }
        state.disk_reserved_bytes = reserved;
        state.disk_reserved_high_water = state.disk_reserved_high_water.max(reserved);
        if stream {
            state.stream_disk_reserved_bytes = state
                .stream_disk_reserved_bytes
                .checked_add(disk_bytes)
                .ok_or(ArtifactFailureCodeV3::DiskReserveExhausted)?;
            state.stream_disk_reserved_high_water = state
                .stream_disk_reserved_high_water
                .max(state.stream_disk_reserved_bytes);
        }
        Ok(ArtifactDiskReservation {
            shared: Arc::clone(self),
            disk_bytes,
            stream,
        })
    }

    fn try_grow_disk(
        &self,
        current_bytes: u64,
        target_bytes: u64,
        stream: bool,
    ) -> Result<(), ArtifactFailureCodeV3> {
        let growth = target_bytes
            .checked_sub(current_bytes)
            .ok_or(ArtifactFailureCodeV3::DiskReserveExhausted)?;
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV3::WriterUnavailable);
        }
        let reserved = state
            .disk_reserved_bytes
            .checked_add(growth)
            .ok_or(ArtifactFailureCodeV3::DiskReserveExhausted)?;
        let capacity = state
            .filesystem_capacity
            .ok_or(ArtifactFailureCodeV3::WriterUnavailable)?;
        if capacity
            .free_bytes
            .checked_sub(reserved)
            .is_none_or(|remaining| remaining < state.disk_free_threshold_bytes)
        {
            return Err(ArtifactFailureCodeV3::DiskReserveExhausted);
        }
        state.disk_reserved_bytes = reserved;
        state.disk_reserved_high_water = state.disk_reserved_high_water.max(reserved);
        if stream {
            state.stream_disk_reserved_bytes = state
                .stream_disk_reserved_bytes
                .checked_add(growth)
                .ok_or(ArtifactFailureCodeV3::DiskReserveExhausted)?;
            state.stream_disk_reserved_high_water = state
                .stream_disk_reserved_high_water
                .max(state.stream_disk_reserved_bytes);
        }
        Ok(())
    }

    fn validate_worker_probe(
        &self,
        capacity: LocalFilesystemCapacity,
    ) -> Result<(), ArtifactFailureCodeV3> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let threshold = free_threshold(
            capacity.total_bytes,
            self.min_free_bytes,
            self.min_free_percent,
        )
        .ok_or(ArtifactFailureCodeV3::DiskReserveExhausted)?;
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
            return Err(ArtifactFailureCodeV3::DiskReserveExhausted);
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

    fn release_disk(&self, disk_bytes: u64, stream: bool) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.disk_reserved_bytes = state
            .disk_reserved_bytes
            .checked_sub(disk_bytes)
            .expect("Artifact disk reservation underflow");
        if stream {
            state.stream_disk_reserved_bytes = state
                .stream_disk_reserved_bytes
                .checked_sub(disk_bytes)
                .expect("Artifact stream disk reservation underflow");
        }
    }

    fn mark_stream_started(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.active_stream_sessions += 1;
        state.active_stream_sessions_high_water = state
            .active_stream_sessions_high_water
            .max(state.active_stream_sessions);
    }

    fn release_stream_active(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.active_stream_sessions = state
            .active_stream_sessions
            .checked_sub(1)
            .expect("Artifact active stream session underflow");
    }

    fn mark_stream_batch_queued(&self, batch_bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queued_stream_batches += 1;
        state.queued_stream_batches_high_water = state
            .queued_stream_batches_high_water
            .max(state.queued_stream_batches);
        state.buffered_stream_batch_bytes = state
            .buffered_stream_batch_bytes
            .checked_add(batch_bytes)
            .expect("Artifact buffered stream batch bytes overflow");
        state.buffered_stream_batch_bytes_high_water = state
            .buffered_stream_batch_bytes_high_water
            .max(state.buffered_stream_batch_bytes);
    }

    fn release_stream_batch_queued(&self, batch_bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queued_stream_batches = state
            .queued_stream_batches
            .checked_sub(1)
            .expect("Artifact queued stream batch underflow");
        state.buffered_stream_batch_bytes = state
            .buffered_stream_batch_bytes
            .checked_sub(batch_bytes)
            .expect("Artifact buffered stream batch bytes underflow");
    }

    fn record_stream_outcome(&self, manifest: &ArtifactInitialManifestV3) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        match manifest.capture_outcome() {
            super::ArtifactCaptureOutcomeV3::Complete => {
                state.stream_complete_total = state.stream_complete_total.saturating_add(1);
                state.success_total = state.success_total.saturating_add(1);
                state.last_success_at = Some(now_millis());
            }
            super::ArtifactCaptureOutcomeV3::Partial => {
                state.stream_partial_total = state.stream_partial_total.saturating_add(1);
                if let Some(reason) = manifest.partial_reason() {
                    let count = state.stream_partial_by_reason.entry(reason).or_default();
                    *count = count.saturating_add(1);
                }
                state.last_error_at = Some(now_millis());
            }
            super::ArtifactCaptureOutcomeV3::Failed => {
                state.stream_failed_total = state.stream_failed_total.saturating_add(1);
            }
        }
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
        artifact_kind: super::ArtifactKindV3,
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
        artifact_kind: super::ArtifactKindV3,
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
        artifact_kind: super::ArtifactKindV3,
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

    fn record_failure(&self, code: ArtifactFailureCodeV3) {
        self.record_failure_inner(code, true);
    }

    fn record_non_degrading_failure(&self, code: ArtifactFailureCodeV3) {
        self.record_failure_inner(code, false);
    }

    fn record_failure_inner(&self, code: ArtifactFailureCodeV3, degrade_storage: bool) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.failure_total = state.failure_total.saturating_add(1);
        let count = state.failures_by_reason.entry(code).or_default();
        *count = count.saturating_add(1);
        state.last_error_at = Some(now_millis());
        if degrade_storage
            && is_storage_degrading_failure(code)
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
            active_stream_sessions: state.active_stream_sessions,
            active_stream_sessions_high_water: state.active_stream_sessions_high_water,
            queued_stream_batches: state.queued_stream_batches,
            queued_stream_batches_high_water: state.queued_stream_batches_high_water,
            buffered_stream_batch_bytes: state.buffered_stream_batch_bytes,
            buffered_stream_batch_bytes_high_water: state.buffered_stream_batch_bytes_high_water,
            success_total: state.success_total,
            failure_total: state.failure_total,
            failures_by_reason: state.failures_by_reason.clone(),
            disk_reserved_bytes: state.disk_reserved_bytes,
            disk_reserved_high_water: state.disk_reserved_high_water,
            stream_disk_reserved_bytes: state.stream_disk_reserved_bytes,
            stream_disk_reserved_high_water: state.stream_disk_reserved_high_water,
            stream_complete_total: state.stream_complete_total,
            stream_partial_total: state.stream_partial_total,
            stream_failed_total: state.stream_failed_total,
            stream_partial_by_reason: state.stream_partial_by_reason.clone(),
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

fn is_storage_degrading_failure(code: ArtifactFailureCodeV3) -> bool {
    matches!(
        code,
        ArtifactFailureCodeV3::DiskReserveExhausted
            | ArtifactFailureCodeV3::WriterUnavailable
            | ArtifactFailureCodeV3::CompressionFailed
            | ArtifactFailureCodeV3::ObjectWriteFailed
            | ArtifactFailureCodeV3::ObjectFinalizeFailed
            | ArtifactFailureCodeV3::ObjectConflict
            | ArtifactFailureCodeV3::CompletionTimeout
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

    fn stream_failure(
        &self,
        _operation: ArtifactStreamOperationKind,
    ) -> Option<ArtifactFailureCodeV3> {
        None
    }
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
        io::{Read, Write},
        sync::{
            Condvar,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use flate2::{Compression, GzBuilder, read::GzDecoder};

    use super::*;
    use crate::service::artifact::{
        ArtifactCaptureOutcomeV3, ArtifactContentEncodingV3, ArtifactContentTypeV3, ArtifactKindV3,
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

    fn request(index: usize, body: Bytes) -> ArtifactCaptureRequestV3 {
        ArtifactCaptureRequestV3::try_new(
            REQUEST_IDS[index],
            ArtifactKindV3::DownstreamRequest,
            ArtifactContentTypeV3::Json,
            ArtifactContentEncodingV3::Identity,
            body,
            1_724_000_000_000 + index as i64,
        )
        .unwrap()
    }

    fn stream_request(index: usize) -> ArtifactStreamCaptureRequestV3 {
        ArtifactStreamCaptureRequestV3::try_new(
            REQUEST_IDS[index],
            ArtifactKindV3::UpstreamResponse,
            ArtifactContentTypeV3::Text,
            ArtifactContentEncodingV3::Identity,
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

    struct FailStreamAppendHook;

    impl ArtifactWorkerHook for FailStreamAppendHook {
        fn before_execute(&self) {}

        fn stream_failure(
            &self,
            operation: ArtifactStreamOperationKind,
        ) -> Option<ArtifactFailureCodeV3> {
            (operation == ArtifactStreamOperationKind::Append)
                .then_some(ArtifactFailureCodeV3::ObjectWriteFailed)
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
            ArtifactCaptureOutcomeV3::Complete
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
    async fn stream_batches_are_ordered_single_member_and_idle_session_releases_worker() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(Arc::clone(&root), config()).await;
        let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
        assert!(session.is_active());
        let batches = [
            Bytes::from_static(b"data: first\r\n\r\n"),
            Bytes::from_static(b":comment\n"),
            Bytes::from_static(b"data: second\n\n"),
        ];
        for batch in &batches {
            session.try_append(batch.clone()).unwrap();
        }
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.queue_depth == 0
                && snapshot.in_flight == 0
                && snapshot.buffered_plaintext_bytes == 0
        })
        .await;
        let active = writer.runtime_snapshot();
        assert_eq!(active.active_stream_sessions, 1);
        assert!(active.stream_disk_reserved_bytes > 0);

        let finite = writer.capture(request(1, Bytes::from_static(b"finite while stream idle")));
        assert_eq!(
            finite.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
        );

        session.finish(ArtifactStreamFinalOutcomeV3::Complete);
        let manifest = handle.resolve().await.unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
        );
        let expected = batches.concat();
        assert_eq!(manifest.original_size_bytes(), Some(expected.len() as i64));
        let final_key = super::super::local::LocalFinalObjectKeyV1::for_request(
            RequestRecordId::parse(REQUEST_IDS[0]).unwrap(),
            ArtifactKindV3::UpstreamResponse,
        );
        let mut decoder = GzDecoder::new(std::fs::File::from(root.open_final(&final_key).unwrap()));
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).unwrap();
        assert_eq!(decoded, expected);

        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.active_stream_sessions == 0
                && snapshot.queued_stream_batches == 0
                && snapshot.buffered_stream_batch_bytes == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.stream_disk_reserved_bytes == 0
                && snapshot.disk_reserved_bytes == 0
                && snapshot.in_flight == 0
        })
        .await;
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.stream_complete_total, 1);
        assert_eq!(snapshot.stream_partial_total, 0);
        assert_eq!(snapshot.stream_failed_total, 0);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn two_workers_interleave_stream_batches_and_finite_capture_without_reordering() {
        let (_temp, root) = root_fixture();
        let mut test_config = config();
        test_config.queue_capacity = 16;
        test_config.worker_concurrency = 2;
        let writer = ArtifactWriter::start(Arc::clone(&root), test_config).await;
        let (mut first, first_handle) = writer.start_stream(stream_request(0)).into_parts();
        let (mut second, second_handle) = writer.start_stream(stream_request(1)).into_parts();
        first.try_append(Bytes::from_static(b"first-a|")).unwrap();
        second.try_append(Bytes::from_static(b"second-a|")).unwrap();
        first.try_append(Bytes::from_static(b"first-b")).unwrap();
        second.try_append(Bytes::from_static(b"second-b")).unwrap();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.queue_depth == 0 && snapshot.in_flight == 0
        })
        .await;
        let active = writer.runtime_snapshot();
        assert_eq!(active.active_stream_sessions, 2);
        assert_eq!(active.active_stream_sessions_high_water, 2);

        assert_eq!(
            writer
                .capture(request(2, Bytes::from_static(b"finite")))
                .resolve()
                .await
                .unwrap()
                .capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
        );
        first.finish(ArtifactStreamFinalOutcomeV3::Complete);
        second.finish(ArtifactStreamFinalOutcomeV3::Complete);
        assert_eq!(
            first_handle.resolve().await.unwrap().original_size_bytes(),
            Some(15)
        );
        assert_eq!(
            second_handle.resolve().await.unwrap().original_size_bytes(),
            Some(17)
        );

        for (index, expected) in [
            (0, b"first-a|first-b".as_slice()),
            (1, b"second-a|second-b"),
        ] {
            let key = super::super::local::LocalFinalObjectKeyV1::for_request(
                RequestRecordId::parse(REQUEST_IDS[index]).unwrap(),
                ArtifactKindV3::UpstreamResponse,
            );
            let mut decoder = GzDecoder::new(std::fs::File::from(root.open_final(&key).unwrap()));
            let mut decoded = Vec::new();
            decoder.read_to_end(&mut decoded).unwrap();
            assert_eq!(decoded, expected);
        }
        wait_until(|| writer.runtime_snapshot().active_stream_sessions == 0).await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn all_planned_partial_reasons_finalize_readable_zero_byte_prefixes() {
        let (_temp, root) = root_fixture();
        let mut test_config = config();
        test_config.queue_capacity = 16;
        test_config.worker_concurrency = 2;
        let writer = ArtifactWriter::start(root, test_config).await;

        let mut handles = Vec::new();
        for (index, reason) in ArtifactPartialReasonV3::ALL.into_iter().enumerate() {
            let (session, handle) = writer.start_stream(stream_request(index)).into_parts();
            session.finish(ArtifactStreamFinalOutcomeV3::Partial(reason));
            handles.push((reason, handle));
        }
        for (reason, handle) in handles {
            let manifest = handle.resolve().await.unwrap();
            assert_eq!(
                manifest.capture_outcome(),
                ArtifactCaptureOutcomeV3::Partial
            );
            assert_eq!(manifest.partial_reason(), Some(reason));
            assert_eq!(manifest.original_size_bytes(), Some(0));
            assert!(manifest.stored_size_bytes().is_some_and(|bytes| bytes > 0));
        }
        wait_until(|| writer.runtime_snapshot().active_stream_sessions == 0).await;
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.stream_partial_total, 7);
        for reason in ArtifactPartialReasonV3::ALL {
            assert_eq!(snapshot.stream_partial_by_reason.get(&reason), Some(&1));
        }
        assert_eq!(snapshot.stream_disk_reserved_bytes, 0);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn stream_queue_capacity_failure_preserves_prior_prefix_as_partial() {
        let (_temp, root) = root_fixture();
        let mut test_config = config();
        test_config.queue_capacity = 1;
        let hook = Arc::new(BlockingHook::new());
        let writer = ArtifactWriter::start_inner(root, test_config, hook.clone()).await;
        let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
        hook.wait_started().await;
        session
            .try_append(Bytes::from_static(b"data: retained\n\n"))
            .unwrap();
        let error = session
            .try_append(Bytes::from_static(b"data: rejected\n\n"))
            .unwrap_err();
        assert_eq!(
            error.partial_reason(),
            ArtifactPartialReasonV3::CaptureCapacityExhausted
        );
        assert_eq!(
            error.failure_code(),
            ArtifactFailureCodeV3::ItemCapacityExhausted
        );
        session.finish(ArtifactStreamFinalOutcomeV3::Complete);
        hook.release();
        let manifest = handle.resolve().await.unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV3::Partial
        );
        assert_eq!(
            manifest.partial_reason(),
            Some(ArtifactPartialReasonV3::CaptureCapacityExhausted)
        );
        assert_eq!(manifest.original_size_bytes(), Some(16));
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.active_stream_sessions == 0
                && snapshot.queue_depth == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn stream_plaintext_failure_is_immediate_and_injected_write_failure_is_typed() {
        let (_temp, root) = root_fixture();
        let mut test_config = config();
        test_config.max_buffered_plaintext_bytes = 4;
        let writer = ArtifactWriter::start(root, test_config).await;
        let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
        let error = session
            .try_append(Bytes::from_static(b"12345"))
            .unwrap_err();
        assert_eq!(
            error.partial_reason(),
            ArtifactPartialReasonV3::CaptureCapacityExhausted
        );
        assert_eq!(
            error.failure_code(),
            ArtifactFailureCodeV3::ByteCapacityExhausted
        );
        session.finish(ArtifactStreamFinalOutcomeV3::Complete);
        let manifest = handle.resolve().await.unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV3::Partial
        );
        assert_eq!(manifest.original_size_bytes(), Some(0));
        wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
        writer.close_and_drain().await;

        let (_temp, root) = root_fixture();
        let writer =
            ArtifactWriter::start_inner(root, config(), Arc::new(FailStreamAppendHook)).await;
        let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
        session.try_append(Bytes::from_static(b"write")).unwrap();
        assert_eq!(
            handle.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::ObjectWriteFailed)
        );
        assert_eq!(writer.runtime_snapshot().stream_disk_reserved_bytes, 0);
        assert_eq!(writer.runtime_snapshot().disk_reserved_bytes, 0);
        writer.probe_and_recover().await;
        assert!(writer.runtime_snapshot().accepting);
        let terminal_error = session.try_append(Bytes::new()).unwrap_err();
        assert_eq!(
            terminal_error.partial_reason(),
            ArtifactPartialReasonV3::CaptureStorageInterrupted
        );
        assert_eq!(
            terminal_error.failure_code(),
            ArtifactFailureCodeV3::WriterUnavailable
        );
        assert!(writer.runtime_snapshot().accepting);
        drop(session);
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.active_stream_sessions == 0
                && snapshot.buffered_plaintext_bytes == 0
                && snapshot.disk_reserved_bytes == 0
        })
        .await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn stream_disk_growth_failure_happens_before_batch_acceptance() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(root, config()).await;
        let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.queue_depth == 0 && snapshot.in_flight == 0
        })
        .await;
        writer
            .shared
            .set_capacity_for_test(LocalFilesystemCapacity {
                total_bytes: 1_000,
                free_bytes: 40,
            });
        let error = session.try_append(Bytes::from_static(b"x")).unwrap_err();
        assert_eq!(
            error.partial_reason(),
            ArtifactPartialReasonV3::CaptureStorageInterrupted
        );
        assert_eq!(
            error.failure_code(),
            ArtifactFailureCodeV3::DiskReserveExhausted
        );
        session.finish(ArtifactStreamFinalOutcomeV3::Complete);
        let manifest = handle.resolve().await.unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV3::Partial
        );
        assert_eq!(manifest.original_size_bytes(), Some(0));
        wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn stream_conflict_and_missing_staging_finalize_fail_typed_and_release_resources() {
        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(Arc::clone(&root), config()).await;
        let (mut first, first_handle) = writer.start_stream(stream_request(0)).into_parts();
        first.try_append(Bytes::from_static(b"stable")).unwrap();
        first.finish(ArtifactStreamFinalOutcomeV3::Complete);
        assert_eq!(
            first_handle.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
        );

        let (mut conflict, conflict_handle) = writer.start_stream(stream_request(0)).into_parts();
        conflict.try_append(Bytes::from_static(b"changed")).unwrap();
        conflict.finish(ArtifactStreamFinalOutcomeV3::Complete);
        assert_eq!(
            conflict_handle.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::ObjectConflict)
        );
        wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
        assert!(!writer.runtime_snapshot().accepting);
        writer.close_and_drain().await;

        let (_temp, root) = root_fixture();
        let writer = ArtifactWriter::start(Arc::clone(&root), config()).await;
        let (mut missing, missing_handle) = writer.start_stream(stream_request(1)).into_parts();
        missing
            .try_append(Bytes::from_static(b"finalize without staging"))
            .unwrap();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.queue_depth == 0 && snapshot.in_flight == 0
        })
        .await;
        let mut cursor = root.staging_scan_cursor().unwrap();
        let staging_key = root
            .scan_batch(&mut cursor, 32)
            .unwrap()
            .entries
            .into_iter()
            .find_map(|entry| match entry {
                super::super::local::LocalArtifactScannedEntry::Staging { key, .. }
                    if key.request_id().as_str() == REQUEST_IDS[1] =>
                {
                    Some(key)
                }
                _ => None,
            })
            .expect("active stream staging should be discoverable");
        root.remove_staging(&staging_key).unwrap();
        missing.finish(ArtifactStreamFinalOutcomeV3::Complete);
        assert_eq!(
            missing_handle.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::ObjectFinalizeFailed)
        );
        wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
        writer.close_and_drain().await;
    }

    #[tokio::test(start_paused = true)]
    async fn stream_completion_timeout_starts_only_when_terminal_is_requested() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(BlockingHook::new());
        let mut writer_config = config();
        writer_config.completion_timeout_seconds = 120;
        let writer = ArtifactWriter::start_inner(root, writer_config, hook.clone()).await;
        let (session, handle) = writer.start_stream(stream_request(0)).into_parts();
        hook.wait_started().await;
        tokio::time::advance(Duration::from_secs(121)).await;
        assert_eq!(
            writer.runtime_snapshot().active_stream_sessions,
            1,
            "an open stream has no completion deadline"
        );
        session.finish(ArtifactStreamFinalOutcomeV3::Complete);
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(121)).await;
        assert_eq!(
            handle.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::CompletionTimeout)
        );
        hook.release();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.active_stream_sessions == 0
                && snapshot.disk_reserved_bytes == 0
                && snapshot.buffered_plaintext_bytes == 0
        })
        .await;
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn stream_worker_panic_resolves_once_and_unwinds_session_reservations() {
        let (_temp, root) = root_fixture();
        let hook = Arc::new(PanicHook(AtomicBool::new(false)));
        let writer = ArtifactWriter::start_inner(root, config(), hook).await;
        let (session, handle) = writer.start_stream(stream_request(0)).into_parts();
        assert_eq!(
            handle.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::WriterUnavailable)
        );
        drop(session);
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.active_stream_sessions == 0
                && snapshot.disk_reserved_bytes == 0
                && snapshot.buffered_plaintext_bytes == 0
        })
        .await;
        assert_eq!(writer.runtime_snapshot().stream_failed_total, 1);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn dropped_stream_aborts_once_and_forced_shutdown_releases_idle_session_resources() {
        let (_temp, root) = root_fixture();
        let mut test_config = config();
        test_config.shutdown_drain_timeout_seconds = 1;
        let writer = ArtifactWriter::start(root, test_config).await;
        let (mut dropped, dropped_handle) = writer.start_stream(stream_request(0)).into_parts();
        dropped
            .try_append(Bytes::from_static(b"data: abandoned\n\n"))
            .unwrap();
        drop(dropped);
        let dropped_manifest = dropped_handle.resolve().await.unwrap();
        assert_eq!(
            dropped_manifest.capture_outcome(),
            ArtifactCaptureOutcomeV3::Failed
        );
        assert_eq!(
            dropped_manifest.failure_code(),
            Some(ArtifactFailureCodeV3::WriterUnavailable)
        );

        let (idle, idle_handle) = writer.start_stream(stream_request(1)).into_parts();
        wait_until(|| {
            let snapshot = writer.runtime_snapshot();
            snapshot.active_stream_sessions == 1
                && snapshot.queue_depth == 0
                && snapshot.in_flight == 0
        })
        .await;
        writer.close_and_drain().await;
        let idle_manifest = idle_handle.resolve().await.unwrap();
        assert_eq!(
            idle_manifest.capture_outcome(),
            ArtifactCaptureOutcomeV3::Failed
        );
        assert_eq!(
            idle_manifest.failure_code(),
            Some(ArtifactFailureCodeV3::ShutdownInterrupted)
        );
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.active_stream_sessions, 0);
        assert_eq!(snapshot.stream_disk_reserved_bytes, 0);
        assert_eq!(snapshot.disk_reserved_bytes, 0);
        drop(idle);
        assert_eq!(writer.runtime_snapshot().stream_failed_total, 2);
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
            ArtifactFailureCodeV3::ByteCapacityExhausted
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
            Some(ArtifactFailureCodeV3::WriterUnavailable)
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
            ArtifactFailureCodeV3::ByteCapacityExhausted
        );
        let capacity_snapshot = writer.runtime_snapshot();
        assert_eq!(capacity_snapshot.failure_total, 1);
        assert_eq!(
            capacity_snapshot.failures_by_reason[&ArtifactFailureCodeV3::ByteCapacityExhausted],
            1
        );
        assert!(capacity_snapshot.last_error_at.is_some());

        drop(reservation);
        writer.close_and_drain().await;
        assert_eq!(
            writer.try_reserve_plaintext(1).unwrap_err(),
            ArtifactFailureCodeV3::WriterUnavailable
        );
        let closed_snapshot = writer.runtime_snapshot();
        assert_eq!(closed_snapshot.failure_total, 2);
        assert_eq!(
            closed_snapshot.failures_by_reason[&ArtifactFailureCodeV3::ByteCapacityExhausted],
            1
        );
        assert_eq!(
            closed_snapshot.failures_by_reason[&ArtifactFailureCodeV3::WriterUnavailable],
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
            ArtifactCaptureOutcomeV3::Complete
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
            Some(ArtifactFailureCodeV3::WriterUnavailable)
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
            Some(ArtifactFailureCodeV3::ItemCapacityExhausted)
        );
        assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 9);

        hook.release();
        assert_eq!(
            first.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
        );
        assert_eq!(
            second.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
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
            Some(ArtifactFailureCodeV3::ByteCapacityExhausted)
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
            Some(ArtifactFailureCodeV3::DiskReserveExhausted)
        );
        assert!(!writer.runtime_snapshot().accepting);

        writer.probe_and_recover().await;
        assert!(writer.runtime_snapshot().accepting);
        let recovered = writer.capture(request(1, Bytes::from_static(b"new request")));
        assert_eq!(
            recovered.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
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
            Some(ArtifactFailureCodeV3::DiskReserveExhausted)
        );
        let snapshot = writer.runtime_snapshot();
        assert_eq!(snapshot.disk_reserved_bytes, 264);
        assert_eq!(snapshot.disk_reserved_high_water, 264);
        assert!(snapshot.disk_reserved_bytes <= 300 - snapshot.disk_free_threshold_bytes);

        hook.release();
        assert_eq!(
            first.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
        );
        assert_eq!(
            second.resolve().await.unwrap().capture_outcome(),
            ArtifactCaptureOutcomeV3::Complete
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
            Some(ArtifactFailureCodeV3::WriterUnavailable)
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
        assert_eq!(reused.capture_outcome(), ArtifactCaptureOutcomeV3::Complete);

        let conflict = writer
            .capture(request(0, Bytes::from_static(b"changed")))
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            conflict.failure_code(),
            Some(ArtifactFailureCodeV3::ObjectConflict)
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
            Some(ArtifactFailureCodeV3::CompletionTimeout)
        );
        assert_eq!(
            queued.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::CompletionTimeout),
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
            Some(ArtifactFailureCodeV3::WriterUnavailable)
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
            Some(ArtifactFailureCodeV3::ShutdownInterrupted)
        );
        assert_eq!(
            queued.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV3::ShutdownInterrupted)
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
