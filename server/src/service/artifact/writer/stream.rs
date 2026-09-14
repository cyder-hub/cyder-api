use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use rand::Rng;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::super::{
    ArtifactCaptureCompletion, ArtifactFailureCodeV4, ArtifactInitialManifestV4,
    ArtifactManifestMetadata, ArtifactObjectBackend, ArtifactObjectStreamWriter,
    ArtifactPartialReasonV4, ArtifactS3MemoryAccount, ArtifactStagingNonceV1,
    ArtifactStreamAppendErrorV4, ArtifactStreamFinalOutcomeV4, ArtifactStreamSessionBackend,
};
#[cfg(test)]
use super::state::ArtifactWorkerHook;
use super::{
    admission::{
        ArtifactDiskReservation, ArtifactOwnershipGuard, ArtifactPlaintextTransfer,
        InFlightReservation, QueueReservation,
    },
    dispatcher::ArtifactBlockingExecutor,
    finite::map_backend_write_error,
    state::{ArtifactWriterShared, gzip_worst_case_reservation},
};

pub(super) async fn run_stream_command(
    mut command: ArtifactStreamCommand,
    worker_capacity: Arc<Semaphore>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    shared: Arc<ArtifactWriterShared>,
    backend: Arc<ArtifactObjectBackend>,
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
                .complete_failed(ArtifactFailureCodeV4::CompletionTimeout);
            return;
        }
        AwaitResult::Shutdown => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV4::ShutdownInterrupted);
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
                .complete_failed(ArtifactFailureCodeV4::WriterUnavailable);
            return;
        }
        AwaitResult::Timeout => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV4::CompletionTimeout);
            return;
        }
        AwaitResult::Shutdown => {
            command
                .core
                .complete_failed(ArtifactFailureCodeV4::ShutdownInterrupted);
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
    let worker_cancellation = force_shutdown.clone();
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
        execute_blocking_stream_operation(
            backend,
            worker_shared,
            worker_core,
            operation,
            worker_cancellation,
        )
    });
    let Ok(mut worker) = worker else {
        shared.mark_degraded();
        core.complete_failed(ArtifactFailureCodeV4::WriterUnavailable);
        return;
    };

    enum WorkerResult {
        Completed(Result<Option<ArtifactInitialManifestV4>, ArtifactFailureCodeV4>),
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
            core.complete_failed(ArtifactFailureCodeV4::WriterUnavailable);
        }
        WorkerResult::Timeout => {
            shared.mark_degraded();
            core.complete_failed(ArtifactFailureCodeV4::CompletionTimeout);
        }
        WorkerResult::Shutdown => {
            core.complete_failed(ArtifactFailureCodeV4::ShutdownInterrupted);
        }
    }
}

pub(super) fn execute_blocking_stream_operation(
    backend: Arc<ArtifactObjectBackend>,
    shared: Arc<ArtifactWriterShared>,
    core: Arc<ArtifactStreamCore>,
    operation: ArtifactStreamOperation,
    cancellation: CancellationToken,
) -> Result<Option<ArtifactInitialManifestV4>, ArtifactFailureCodeV4> {
    let mut state = core
        .worker_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match operation {
        ArtifactStreamOperation::Start => {
            if !matches!(*state, ArtifactStreamWorkerState::Pending) {
                return Err(ArtifactFailureCodeV4::WriterUnavailable);
            }
            let capacity = backend.capacity().map_err(|_| {
                shared.mark_degraded();
                ArtifactFailureCodeV4::WriterUnavailable
            })?;
            shared.validate_worker_probe(capacity)?;
            let nonce = ArtifactStagingNonceV1::from_bytes(rand::rng().random());
            let writer = backend
                .start_stream(
                    core.metadata.request_id.clone(),
                    core.metadata.artifact_kind,
                    nonce,
                    Arc::clone(&shared) as Arc<dyn ArtifactS3MemoryAccount>,
                )
                .map_err(|error| map_backend_write_error(&shared, error))?;
            *state = ArtifactStreamWorkerState::Active(writer);
            Ok(None)
        }
        ArtifactStreamOperation::Append(batch) => {
            let ArtifactStreamWorkerState::Active(writer) = &mut *state else {
                return match *state {
                    ArtifactStreamWorkerState::Failed(code) => Err(code),
                    _ => Err(ArtifactFailureCodeV4::WriterUnavailable),
                };
            };
            if let Err(error) = backend.append_stream(writer, &batch, &cancellation) {
                let code = map_backend_write_error(&shared, error);
                let previous =
                    std::mem::replace(&mut *state, ArtifactStreamWorkerState::Failed(code));
                if let ArtifactStreamWorkerState::Active(writer) = previous {
                    let _ = backend.abort_stream(writer);
                }
                return Err(code);
            }
            Ok(None)
        }
        ArtifactStreamOperation::Finish(outcome) => {
            let previous = std::mem::replace(&mut *state, ArtifactStreamWorkerState::Finalized);
            match previous {
                ArtifactStreamWorkerState::Active(writer) => {
                    let (success, original_size_bytes) = backend
                        .finalize_stream(writer, &cancellation)
                        .map_err(|error| map_backend_write_error(&shared, error))?;
                    let manifest = match outcome {
                        ArtifactStreamFinalOutcomeV4::Complete => core
                            .metadata
                            .complete_stream_manifest(success, original_size_bytes),
                        ArtifactStreamFinalOutcomeV4::Partial(reason) => core
                            .metadata
                            .partial_stream_manifest(success, original_size_bytes, reason),
                    };
                    Ok(Some(manifest))
                }
                ArtifactStreamWorkerState::Failed(code) => Err(code),
                ArtifactStreamWorkerState::Pending | ArtifactStreamWorkerState::Finalized => {
                    Err(ArtifactFailureCodeV4::WriterUnavailable)
                }
            }
        }
        ArtifactStreamOperation::Abort(code) => {
            let previous = std::mem::replace(&mut *state, ArtifactStreamWorkerState::Finalized);
            if let ArtifactStreamWorkerState::Active(writer) = previous {
                let _ = backend.abort_stream(writer);
            }
            core.complete_aborted(code);
            Ok(None)
        }
    }
}

pub(super) enum ArtifactWriterCommand {
    Finite(ArtifactSubmission),
    Stream(ArtifactStreamCommand),
}

impl ArtifactWriterCommand {
    pub(super) fn complete_failed(
        self,
        code: ArtifactFailureCodeV4,
        shared: &ArtifactWriterShared,
    ) {
        match self {
            Self::Finite(submission) => {
                shared.record_failure(code);
                submission.complete_failed(code);
            }
            Self::Stream(command) => command.core.complete_failed(code),
        }
    }
}

pub(super) struct ArtifactSubmission {
    pub(super) metadata: ArtifactManifestMetadata,
    pub(super) body: Bytes,
    pub(super) completion: ArtifactCaptureCompletion,
    pub(super) deadline: tokio::time::Instant,
    pub(super) _ownership: ArtifactOwnershipGuard,
    pub(super) _plaintext_reservation: ArtifactPlaintextTransfer,
    pub(super) _disk_reservation: ArtifactDiskReservation,
    pub(super) _queue: QueueReservation,
}

pub(super) struct ArtifactStreamCommand {
    pub(super) core: Arc<ArtifactStreamCore>,
    pub(super) operation: ArtifactStreamOperation,
    pub(super) predecessor: Option<oneshot::Receiver<()>>,
    pub(super) _sequence_completion: StreamSequenceCompletion,
    pub(super) _queue: StreamQueueReservation,
    pub(super) _plaintext_reservation: Option<ArtifactPlaintextTransfer>,
    pub(super) deadline: Option<tokio::time::Instant>,
}

pub(super) enum ArtifactStreamOperation {
    Start,
    Append(Bytes),
    Finish(ArtifactStreamFinalOutcomeV4),
    Abort(ArtifactFailureCodeV4),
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
pub(super) enum ArtifactStreamOperationKind {
    Start,
    Append,
    Finish,
    Abort,
}

pub(super) struct StreamSequenceCompletion(Option<oneshot::Sender<()>>);

impl StreamSequenceCompletion {
    pub(super) const fn new(sender: oneshot::Sender<()>) -> Self {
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

pub(super) enum ArtifactStreamWorkerState {
    Pending,
    Active(ArtifactObjectStreamWriter),
    Failed(ArtifactFailureCodeV4),
    Finalized,
}

pub(super) struct ArtifactStreamDiskLease {
    reservation: Mutex<ArtifactDiskReservation>,
}

impl ArtifactStreamDiskLease {
    pub(super) fn grow_to(&self, target_bytes: u64) -> Result<(), ArtifactFailureCodeV4> {
        self.reservation
            .lock()
            .expect("Artifact stream disk reservation mutex poisoned")
            .grow_to(target_bytes)
    }

    pub(super) fn shrink_to(&self, target_bytes: u64) {
        self.reservation
            .lock()
            .expect("Artifact stream disk reservation mutex poisoned")
            .shrink_to(target_bytes);
    }
}

pub(super) struct ArtifactStreamCore {
    pub(super) metadata: ArtifactManifestMetadata,
    pub(super) shared: Arc<ArtifactWriterShared>,
    pub(super) worker_state: Arc<Mutex<ArtifactStreamWorkerState>>,
    pub(super) completion: Mutex<Option<ArtifactCaptureCompletion>>,
    pub(super) disk_lease: Mutex<Option<Arc<ArtifactStreamDiskLease>>>,
    pub(super) _ownership: ArtifactOwnershipGuard,
    pub(super) accepted_plaintext_bytes: AtomicU64,
    pub(super) terminal: AtomicBool,
}

impl ArtifactStreamCore {
    pub(super) fn new(
        metadata: ArtifactManifestMetadata,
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

    pub(super) fn disk_lease(&self) -> Option<Arc<ArtifactStreamDiskLease>> {
        self.disk_lease
            .lock()
            .expect("Artifact stream disk lease mutex poisoned")
            .as_ref()
            .map(Arc::clone)
    }

    pub(super) fn take_disk_lease(&self) -> Option<Arc<ArtifactStreamDiskLease>> {
        self.disk_lease
            .lock()
            .expect("Artifact stream disk lease mutex poisoned")
            .take()
    }

    pub(super) fn release_disk_lease(&self) {
        self.take_disk_lease();
    }

    pub(super) fn grow_disk_to(&self, target_bytes: u64) -> Result<(), ArtifactFailureCodeV4> {
        self.disk_lease()
            .ok_or(ArtifactFailureCodeV4::WriterUnavailable)?
            .grow_to(target_bytes)
    }

    pub(super) fn shrink_disk_to(&self, target_bytes: u64) {
        if let Some(lease) = self.disk_lease() {
            lease.shrink_to(target_bytes);
        }
    }

    pub(super) fn set_accepted_plaintext_bytes(&self, bytes: usize) {
        self.accepted_plaintext_bytes
            .store(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Release);
    }

    pub(super) fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Acquire)
    }

    pub(super) fn complete_failed(&self, code: ArtifactFailureCodeV4) {
        let original_size_bytes =
            i64::try_from(self.accepted_plaintext_bytes.load(Ordering::Acquire))
                .unwrap_or(i64::MAX);
        self.complete_manifest(
            self.metadata
                .failed_stream_manifest(code, original_size_bytes),
        );
    }

    pub(super) fn complete_aborted(&self, code: ArtifactFailureCodeV4) {
        let original_size_bytes =
            i64::try_from(self.accepted_plaintext_bytes.load(Ordering::Acquire))
                .unwrap_or(i64::MAX);
        self.complete_manifest_inner(
            self.metadata
                .failed_stream_manifest(code, original_size_bytes),
            false,
        );
    }

    pub(super) fn complete_manifest(&self, manifest: ArtifactInitialManifestV4) {
        self.complete_manifest_inner(manifest, true);
    }

    pub(super) fn complete_manifest_inner(
        &self,
        manifest: ArtifactInitialManifestV4,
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

pub(super) struct ActiveArtifactStreamSession {
    pub(super) sender: mpsc::Sender<ArtifactWriterCommand>,
    pub(super) core: Arc<ArtifactStreamCore>,
    pub(super) predecessor: Option<oneshot::Receiver<()>>,
    pub(super) accepted_plaintext_bytes: usize,
    pub(super) degradation: Option<ArtifactStreamAppendErrorV4>,
    pub(super) completion_timeout: Duration,
    pub(super) force_shutdown: CancellationToken,
}

impl ActiveArtifactStreamSession {
    pub(super) fn degrade(
        &mut self,
        partial_reason: ArtifactPartialReasonV4,
        failure_code: ArtifactFailureCodeV4,
    ) -> ArtifactStreamAppendErrorV4 {
        if let Some(error) = self.degradation {
            return error;
        }
        let error = ArtifactStreamAppendErrorV4::new(partial_reason, failure_code);
        self.core.shared.record_failure(failure_code);
        self.degradation = Some(error);
        error
    }

    pub(super) fn schedule_terminal(self, requested_outcome: ArtifactStreamFinalOutcomeV4) {
        let outcome = self.degradation.map_or(requested_outcome, |error| {
            ArtifactStreamFinalOutcomeV4::Partial(error.partial_reason())
        });
        self.spawn_terminal(ArtifactStreamOperation::Finish(outcome));
    }

    pub(super) fn schedule_abort(self) {
        self.spawn_terminal(ArtifactStreamOperation::Abort(
            ArtifactFailureCodeV4::WriterUnavailable,
        ));
    }

    pub(super) fn spawn_terminal(mut self, operation: ArtifactStreamOperation) {
        let deadline = tokio::time::Instant::now() + self.completion_timeout;
        let sender = self.sender.clone();
        let shared = Arc::clone(&self.core.shared);
        let core = Arc::clone(&self.core);
        let predecessor = self.predecessor.take();
        let force_shutdown = self.force_shutdown.clone();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            core.complete_failed(ArtifactFailureCodeV4::WriterUnavailable);
            core.release_disk_lease();
            return;
        };
        runtime.spawn(async move {
            let permit = tokio::select! {
                biased;
                () = force_shutdown.cancelled() => {
                    core.complete_failed(ArtifactFailureCodeV4::ShutdownInterrupted);
                    return;
                }
                () = tokio::time::sleep_until(deadline) => {
                    core.complete_failed(ArtifactFailureCodeV4::CompletionTimeout);
                    return;
                }
                permit = Arc::clone(&shared.item_capacity).acquire_owned() => permit,
            };
            let Ok(permit) = permit else {
                core.complete_failed(ArtifactFailureCodeV4::WriterUnavailable);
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
                    ArtifactFailureCodeV4::ShutdownInterrupted
                } else {
                    ArtifactFailureCodeV4::WriterUnavailable
                });
            }
        });
    }
}

impl ArtifactStreamSessionBackend for ActiveArtifactStreamSession {
    fn try_append(&mut self, batch: Bytes) -> Result<(), ArtifactStreamAppendErrorV4> {
        if let Some(error) = self.degradation {
            return Err(error);
        }
        if self.core.is_terminal() {
            let error = ArtifactStreamAppendErrorV4::new(
                ArtifactPartialReasonV4::CaptureStorageInterrupted,
                ArtifactFailureCodeV4::WriterUnavailable,
            );
            self.degradation = Some(error);
            return Err(error);
        }
        if batch.is_empty() {
            return Ok(());
        }
        if self.force_shutdown.is_cancelled() {
            return Err(self.degrade(
                ArtifactPartialReasonV4::ShutdownInterrupted,
                ArtifactFailureCodeV4::ShutdownInterrupted,
            ));
        }
        let item_permit = Arc::clone(&self.core.shared.item_capacity)
            .try_acquire_owned()
            .map_err(|_| {
                self.degrade(
                    ArtifactPartialReasonV4::CaptureCapacityExhausted,
                    ArtifactFailureCodeV4::ItemCapacityExhausted,
                )
            })?;
        self.append_admitted(batch, item_permit)
    }

    fn append_when_available(
        &mut self,
        batch: Bytes,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(), ArtifactStreamAppendErrorV4>> + Send + '_>,
    > {
        Box::pin(async move {
            if let Some(error) = self.degradation {
                return Err(error);
            }
            if self.core.is_terminal() {
                let error = ArtifactStreamAppendErrorV4::new(
                    ArtifactPartialReasonV4::CaptureStorageInterrupted,
                    ArtifactFailureCodeV4::WriterUnavailable,
                );
                self.degradation = Some(error);
                return Err(error);
            }
            if batch.is_empty() {
                return Ok(());
            }
            if self.force_shutdown.is_cancelled() {
                return Err(self.degrade(
                    ArtifactPartialReasonV4::ShutdownInterrupted,
                    ArtifactFailureCodeV4::ShutdownInterrupted,
                ));
            }

            let deadline = tokio::time::Instant::now() + self.completion_timeout;
            let force_shutdown = self.force_shutdown.clone();
            let item_capacity = Arc::clone(&self.core.shared.item_capacity);
            let permit = tokio::select! {
                biased;
                () = force_shutdown.cancelled() => Err((
                    ArtifactPartialReasonV4::ShutdownInterrupted,
                    ArtifactFailureCodeV4::ShutdownInterrupted,
                )),
                () = tokio::time::sleep_until(deadline) => Err((
                    ArtifactPartialReasonV4::Timeout,
                    ArtifactFailureCodeV4::CompletionTimeout,
                )),
                permit = item_capacity.acquire_owned() => permit
                    .map_err(|_| (
                        ArtifactPartialReasonV4::CaptureStorageInterrupted,
                        ArtifactFailureCodeV4::WriterUnavailable,
                    )),
            };
            let item_permit = match permit {
                Ok(permit) => permit,
                Err((reason, code)) => return Err(self.degrade(reason, code)),
            };
            self.append_admitted(batch, item_permit)
        })
    }

    fn finish(self: Box<Self>, outcome: ArtifactStreamFinalOutcomeV4) {
        (*self).schedule_terminal(outcome);
    }

    fn abort(self: Box<Self>) {
        (*self).schedule_abort();
    }
}

impl ActiveArtifactStreamSession {
    fn append_admitted(
        &mut self,
        batch: Bytes,
        item_permit: OwnedSemaphorePermit,
    ) -> Result<(), ArtifactStreamAppendErrorV4> {
        let mut plaintext = self
            .core
            .shared
            .try_reserve_plaintext(batch.len())
            .map_err(|code| {
                let reason = if code == ArtifactFailureCodeV4::ByteCapacityExhausted {
                    ArtifactPartialReasonV4::CaptureCapacityExhausted
                } else {
                    ArtifactPartialReasonV4::CaptureStorageInterrupted
                };
                self.degrade(reason, code)
            })?;
        let plaintext = plaintext.transfer_to(&self.core.shared).map_err(|_| {
            self.degrade(
                ArtifactPartialReasonV4::CaptureStorageInterrupted,
                ArtifactFailureCodeV4::WriterUnavailable,
            )
        })?;
        let previous_disk =
            gzip_worst_case_reservation(self.accepted_plaintext_bytes).ok_or_else(|| {
                self.degrade(
                    ArtifactPartialReasonV4::CaptureStorageInterrupted,
                    ArtifactFailureCodeV4::DiskReserveExhausted,
                )
            })?;
        let accepted_plaintext_bytes = self
            .accepted_plaintext_bytes
            .checked_add(batch.len())
            .ok_or_else(|| {
                self.degrade(
                    ArtifactPartialReasonV4::CaptureCapacityExhausted,
                    ArtifactFailureCodeV4::ByteCapacityExhausted,
                )
            })?;
        let target_disk =
            gzip_worst_case_reservation(accepted_plaintext_bytes).ok_or_else(|| {
                self.degrade(
                    ArtifactPartialReasonV4::CaptureStorageInterrupted,
                    ArtifactFailureCodeV4::DiskReserveExhausted,
                )
            })?;
        self.core.grow_disk_to(target_disk).map_err(|code| {
            self.degrade(ArtifactPartialReasonV4::CaptureStorageInterrupted, code)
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
                        (ArtifactFailureCodeV4::WriterUnavailable, command)
                    }
                    mpsc::error::TrySendError::Full(ArtifactWriterCommand::Stream(command)) => {
                        (ArtifactFailureCodeV4::ItemCapacityExhausted, command)
                    }
                    mpsc::error::TrySendError::Closed(ArtifactWriterCommand::Finite(_))
                    | mpsc::error::TrySendError::Full(ArtifactWriterCommand::Finite(_)) => {
                        unreachable!("stream append must remain stream on send failure")
                    }
                };
                self.predecessor = command.predecessor;
                self.core.shrink_disk_to(previous_disk);
                let reason = if code == ArtifactFailureCodeV4::ItemCapacityExhausted {
                    ArtifactPartialReasonV4::CaptureCapacityExhausted
                } else {
                    ArtifactPartialReasonV4::CaptureStorageInterrupted
                };
                Err(self.degrade(reason, code))
            }
        }
    }
}

pub(super) struct StreamQueueReservation {
    pub(super) shared: Arc<ArtifactWriterShared>,
    pub(super) _permit: OwnedSemaphorePermit,
    pub(super) batch_bytes: Option<usize>,
}

impl StreamQueueReservation {
    pub(super) fn operation(
        shared: Arc<ArtifactWriterShared>,
        permit: OwnedSemaphorePermit,
    ) -> Self {
        shared.mark_queued();
        Self {
            shared,
            _permit: permit,
            batch_bytes: None,
        }
    }

    pub(super) fn batch(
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

impl ArtifactSubmission {
    pub(super) fn complete_failed(self, code: ArtifactFailureCodeV4) {
        let manifest = self.metadata.failed_manifest(code);
        let _ = self.completion.complete(manifest);
    }
}
