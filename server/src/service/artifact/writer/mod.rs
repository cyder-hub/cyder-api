use std::{
    fmt,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use futures::FutureExt;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

#[cfg(test)]
use super::ArtifactStreamFinalOutcome;
use super::{
    ArtifactCaptureHandle, ArtifactCaptureRequest, ArtifactDrainReport, ArtifactFailureCode,
    ArtifactManifestMetadata, ArtifactObjectBackend, ArtifactRuntimeSnapshot, ArtifactStore,
    ArtifactStreamCapture, ArtifactStreamCaptureRequest, ArtifactStreamSession,
    classify_object_store_error, log_object_store_error,
};
use crate::service::lifecycle::{TaskFailureCategory, TaskReporter, TaskTerminalGuard};
use cyder_object_store::ObjectStoreError;
use {crate::config::RequestArtifactConfig, cyder_domain::request_evidence::RequestRecordId};

mod admission;
mod dispatcher;
mod finite;
mod state;
mod stream;

use admission::QueueReservation;
pub(crate) use admission::{
    ArtifactOwnershipGuard, ArtifactPlaintextReservation, ArtifactPlaintextReservationError,
};
use dispatcher::{ArtifactBlockingExecutor, run_capacity_probe, run_dispatcher};
#[cfg(test)]
use finite::map_s3_stream_write_error;
pub(crate) use state::{ArtifactReconcileTick, gzip_worst_case_reservation};
#[cfg(test)]
use state::{ArtifactWorkerHook, NoopArtifactWorkerHook, free_threshold};
use state::{ArtifactWriterShared, CapacityProbeFailure};
#[cfg(test)]
use stream::ArtifactStreamOperationKind;
use stream::{
    ActiveArtifactStreamSession, ArtifactStreamCommand, ArtifactStreamCore,
    ArtifactStreamOperation, ArtifactSubmission, ArtifactWriterCommand, StreamQueueReservation,
    StreamSequenceCompletion,
};

pub(crate) struct ArtifactWriter {
    sender: Mutex<Option<mpsc::Sender<ArtifactWriterCommand>>>,
    dispatcher: Mutex<Option<JoinHandle<()>>>,
    terminal_guard: Option<TaskTerminalGuard>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    worker_capacity: Arc<Semaphore>,
    admission_waiters: Semaphore,
    force_shutdown: CancellationToken,
    backend: Arc<ArtifactObjectBackend>,
    shared: Arc<ArtifactWriterShared>,
    stream_cores: Mutex<Vec<Weak<ArtifactStreamCore>>>,
    completion_timeout: Duration,
    shutdown_drain_timeout: Duration,
}

pub(crate) trait ArtifactWriterBackendInput {
    fn into_backend(self) -> Arc<ArtifactObjectBackend>;
}

impl ArtifactWriterBackendInput for Arc<ArtifactObjectBackend> {
    fn into_backend(self) -> Arc<ArtifactObjectBackend> {
        self
    }
}

#[cfg(test)]
impl ArtifactWriterBackendInput for Arc<cyder_object_store::ObjectStore> {
    fn into_backend(self) -> Arc<ArtifactObjectBackend> {
        Arc::new(ArtifactObjectBackend::local(self, 0))
    }
}

impl ArtifactWriter {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) async fn start(
        backend: impl ArtifactWriterBackendInput,
        config: RequestArtifactConfig,
    ) -> Self {
        Self::start_inner(
            backend.into_backend(),
            config,
            None,
            #[cfg(test)]
            Arc::new(NoopArtifactWorkerHook),
        )
        .await
    }

    pub(crate) async fn start_with_task_reporter(
        backend: impl ArtifactWriterBackendInput,
        config: RequestArtifactConfig,
        task_reporter: TaskReporter,
    ) -> Self {
        Self::start_inner(
            backend.into_backend(),
            config,
            Some(task_reporter),
            #[cfg(test)]
            Arc::new(NoopArtifactWorkerHook),
        )
        .await
    }

    async fn start_inner(
        backend: impl ArtifactWriterBackendInput,
        config: RequestArtifactConfig,
        task_reporter: Option<TaskReporter>,
        #[cfg(test)] worker_hook: Arc<dyn ArtifactWorkerHook>,
    ) -> Self {
        let backend = backend.into_backend();
        let worker_capacity = Arc::new(Semaphore::new(config.worker_concurrency));
        let shared = Arc::new(ArtifactWriterShared::new(
            &config,
            backend.unknown_root_entries() > 0,
            task_reporter.clone(),
        ));
        let initial_probe =
            run_capacity_probe(Arc::clone(&backend), Arc::clone(&worker_capacity)).await;
        shared.apply_probe(initial_probe, true);

        let (sender, receiver) = mpsc::channel(config.queue_capacity);
        let force_shutdown = CancellationToken::new();
        let completion_timeout = Duration::from_secs(config.completion_timeout_seconds);
        let blocking_executor = Arc::new(ArtifactBlockingExecutor::new(config.worker_concurrency));
        let terminal_guard = task_reporter.as_ref().map(TaskReporter::terminal_guard);
        let dispatcher = tokio::spawn(supervise_dispatcher(
            run_dispatcher(
                receiver,
                Arc::clone(&worker_capacity),
                Arc::clone(&blocking_executor),
                force_shutdown.clone(),
                Arc::clone(&shared),
                Arc::clone(&backend),
                #[cfg(test)]
                Arc::clone(&worker_hook),
            ),
            Arc::clone(&shared),
            task_reporter,
        ));

        Self {
            sender: Mutex::new(Some(sender)),
            dispatcher: Mutex::new(Some(dispatcher)),
            terminal_guard,
            blocking_executor,
            worker_capacity,
            admission_waiters: Semaphore::new(config.queue_capacity),
            force_shutdown,
            backend,
            shared,
            stream_cores: Mutex::new(Vec::new()),
            completion_timeout,
            shutdown_drain_timeout: Duration::from_secs(config.shutdown_drain_timeout_seconds),
        }
    }

    pub(crate) async fn probe_and_recover(&self) {
        if self.backend.storage_backend() == super::ArtifactStorageBackend::S3 {
            match self.backend.probe_and_recover_s3().await {
                Ok(observation_degraded) => {
                    self.shared.apply_probe(Ok(None), false);
                    if observation_degraded {
                        self.shared.mark_observation_degraded();
                    }
                }
                Err(error) => {
                    self.record_backend_error(error);
                    self.shared
                        .apply_probe(Err(CapacityProbeFailure::Storage), false);
                }
            }
            return;
        }
        let result =
            run_capacity_probe(Arc::clone(&self.backend), Arc::clone(&self.worker_capacity)).await;
        self.shared.apply_probe(result, false);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn capture(&self, request: ArtifactCaptureRequest) -> ArtifactCaptureHandle {
        self.capture_inner(request, None)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCode> {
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
        request: ArtifactCaptureRequest,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        self.capture_inner(request, Some(reservation))
    }

    pub(crate) fn runtime_snapshot(&self) -> ArtifactRuntimeSnapshot {
        self.shared.snapshot()
    }

    #[cfg(test)]
    pub(crate) async fn hold_queue_capacity_for_test(&self) -> OwnedSemaphorePermit {
        Arc::clone(&self.shared.item_capacity)
            .acquire_many_owned(self.runtime_snapshot().queue_capacity as u32)
            .await
            .expect("test writer admission should remain open")
    }

    pub(crate) fn storage_backend(&self) -> super::ArtifactStorageBackend {
        self.backend.storage_backend()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn start_stream(
        &self,
        request: ArtifactStreamCaptureRequest,
    ) -> ArtifactStreamCapture {
        self.start_stream_inner(request)
    }

    pub(crate) fn owns_artifact(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::ArtifactKind,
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

    pub(crate) fn record_backend_error(&self, error: ObjectStoreError) {
        let class = classify_object_store_error(&error);
        log_object_store_error(error);
        self.shared.record_backend_error(class);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) async fn close_and_drain(&self) -> ArtifactDrainReport {
        self.close_and_drain_until(tokio::time::Instant::now() + self.shutdown_drain_timeout)
            .await
    }

    pub(crate) async fn close_and_drain_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> ArtifactDrainReport {
        if let Some(guard) = self.terminal_guard.as_ref() {
            guard.request_stop();
        }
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
            return ArtifactDrainReport {
                completed: true,
                completed_count: 1,
                ..ArtifactDrainReport::default()
            };
        };

        let (result, timed_out, aborted) =
            match tokio::time::timeout_at(deadline, &mut dispatcher).await {
                Ok(result) => (Some(result), false, 0),
                Err(_) => {
                    self.force_shutdown.cancel();
                    dispatcher.abort();
                    (None, true, 1)
                }
            };
        let unsupervised_join_failure = result.as_ref().is_some_and(Result::is_err)
            && self
                .terminal_guard
                .as_ref()
                .is_none_or(|guard| !guard.stop_requested());
        if unsupervised_join_failure {
            self.shared.mark_terminal_degraded();
        }
        if let Some(terminal_guard) = self.terminal_guard.as_ref() {
            if unsupervised_join_failure {
                terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
            } else if result.is_some() {
                terminal_guard.report_stopped();
            }
        }
        self.force_stream_sessions(ArtifactFailureCode::ShutdownInterrupted);
        self.blocking_executor.close();
        let snapshot = self.shared.snapshot();
        let unfinished = snapshot
            .queue_depth
            .saturating_add(snapshot.in_flight)
            .saturating_add(snapshot.active_stream_sessions)
            .saturating_add(snapshot.queued_stream_batches)
            .saturating_add(usize::from(timed_out));
        if timed_out {
            self.dispatcher
                .lock()
                .expect("Artifact Writer dispatcher mutex poisoned")
                .replace(dispatcher);
        }
        if !timed_out {
            self.shared.mark_closed();
        }
        ArtifactDrainReport {
            completed: !timed_out && unfinished == 0,
            completed_count: usize::from(!timed_out && unfinished == 0),
            timed_out,
            aborted,
            unfinished,
            gaps: snapshot.failure_total,
        }
    }

    #[cfg(test)]
    async fn abort_dispatcher_for_test(&self) {
        let dispatcher = self
            .dispatcher
            .lock()
            .expect("Artifact Writer dispatcher mutex poisoned")
            .take();
        if let Some(dispatcher) = dispatcher {
            dispatcher.abort();
            let result = dispatcher.await;
            assert!(result.is_err(), "aborted dispatcher should fail its Join");
            self.shared.mark_terminal_degraded();
            if let Some(terminal_guard) = self.terminal_guard.as_ref() {
                terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
            }
        }
    }

    fn capture_inner(
        &self,
        request: ArtifactCaptureRequest,
        plaintext_reservation: Option<ArtifactPlaintextReservation>,
    ) -> ArtifactCaptureHandle {
        let parts = request.into_parts();
        let metadata = ArtifactManifestMetadata::from_parts(&parts);
        let Some(sender) = self
            .sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .as_ref()
            .cloned()
        else {
            return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
        };

        if !self.shared.is_accepting() {
            return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
        }

        let item_permit = match Arc::clone(&self.shared.item_capacity).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCode::ItemCapacityExhausted);
            }
        };
        self.capture_admitted(
            parts,
            metadata,
            plaintext_reservation,
            sender,
            item_permit,
            tokio::time::Instant::now() + self.completion_timeout,
        )
    }

    async fn capture_when_available_inner(
        &self,
        request: ArtifactCaptureRequest,
        plaintext_reservation: Option<ArtifactPlaintextReservation>,
    ) -> ArtifactCaptureHandle {
        let parts = request.into_parts();
        let metadata = ArtifactManifestMetadata::from_parts(&parts);
        let sender = self
            .sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .as_ref()
            .cloned();
        let Some(sender) = sender else {
            return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
        };
        if !self.shared.is_accepting() {
            return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
        }

        // Waiting bodies count against the same plaintext budget as queued work.
        // A separate item bound also covers empty bodies and waiter metadata.
        let _waiter = match self.admission_waiters.try_acquire() {
            Ok(permit) => permit,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCode::ItemCapacityExhausted);
            }
        };
        let plaintext_reservation = match plaintext_reservation {
            Some(reservation) => reservation,
            None => match self.shared.try_reserve_plaintext(parts.body.len()) {
                Ok(reservation) => reservation,
                Err(code) => return self.ready_failure(metadata, code),
            },
        };
        if !plaintext_reservation
            .shared
            .as_ref()
            .is_some_and(|shared| Arc::ptr_eq(shared, &self.shared))
        {
            return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
        }
        if plaintext_reservation.reserved_bytes() < parts.body.len() {
            return self.ready_failure(metadata, ArtifactFailureCode::ByteCapacityExhausted);
        }
        let deadline = tokio::time::Instant::now() + self.completion_timeout;
        let permit = tokio::select! {
            biased;
            () = self.force_shutdown.cancelled() => Err(ArtifactFailureCode::ShutdownInterrupted),
            () = tokio::time::sleep_until(deadline) => Err(ArtifactFailureCode::CompletionTimeout),
            permit = Arc::clone(&self.shared.item_capacity).acquire_owned() => {
                permit.map_err(|_| ArtifactFailureCode::WriterUnavailable)
            }
        };
        let item_permit = match permit {
            Ok(permit) if self.shared.is_accepting() => permit,
            Ok(_) => {
                return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
            }
            Err(code) => {
                return self.ready_failure(metadata, code);
            }
        };
        self.capture_admitted(
            parts,
            metadata,
            Some(plaintext_reservation),
            sender,
            item_permit,
            deadline,
        )
    }

    fn capture_admitted(
        &self,
        parts: super::ArtifactCaptureRequestParts,
        metadata: ArtifactManifestMetadata,
        plaintext_reservation: Option<ArtifactPlaintextReservation>,
        sender: mpsc::Sender<ArtifactWriterCommand>,
        item_permit: OwnedSemaphorePermit,
        deadline: tokio::time::Instant,
    ) -> ArtifactCaptureHandle {
        let disk_reservation = match gzip_worst_case_reservation(parts.body.len()) {
            Some(value) => value,
            None => {
                return self.ready_failure(metadata, ArtifactFailureCode::DiskReserveExhausted);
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
                    ArtifactFailureCode::ByteCapacityExhausted
                }
                ArtifactPlaintextReservationError::AlreadyTransferred
                | ArtifactPlaintextReservationError::DifferentWriter => {
                    ArtifactFailureCode::WriterUnavailable
                }
            };
            return self.ready_failure(metadata, code);
        }
        let plaintext_reservation = match plaintext_reservation.transfer_to(&self.shared) {
            Ok(reservation) => reservation,
            Err(_) => {
                return self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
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
        let fallback = metadata.failed_manifest(ArtifactFailureCode::WriterUnavailable);
        let (completion, handle) = ArtifactCaptureHandle::pending_owned(
            fallback,
            ownership.clone(),
            self.force_shutdown.clone(),
        );
        let submission = ArtifactSubmission {
            metadata,
            body: parts.body,
            completion,
            deadline,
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
                    )) => (ArtifactFailureCode::WriterUnavailable, submission),
                    mpsc::error::TrySendError::Full(ArtifactWriterCommand::Finite(submission)) => {
                        (ArtifactFailureCode::ItemCapacityExhausted, submission)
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

    fn start_stream_inner(&self, request: ArtifactStreamCaptureRequest) -> ArtifactStreamCapture {
        let parts = request.into_parts();
        let metadata = ArtifactManifestMetadata::from_stream_parts(&parts);
        let Some(sender) = self
            .sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .as_ref()
            .cloned()
        else {
            let handle = self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
            return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
        };
        if !self.shared.is_accepting() {
            let handle = self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
            return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
        }
        let item_permit = match Arc::clone(&self.shared.item_capacity).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                let handle =
                    self.ready_failure(metadata, ArtifactFailureCode::ItemCapacityExhausted);
                return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
            }
        };
        self.start_stream_admitted(metadata, sender, item_permit)
    }

    async fn start_stream_when_available_inner(
        &self,
        request: ArtifactStreamCaptureRequest,
    ) -> ArtifactStreamCapture {
        let sender = self
            .sender
            .lock()
            .expect("Artifact Writer sender mutex poisoned")
            .as_ref()
            .cloned();
        let Some(sender) = sender else {
            let parts = request.into_parts();
            let metadata = ArtifactManifestMetadata::from_stream_parts(&parts);
            let handle = self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
            return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
        };
        if !self.shared.is_accepting() {
            let parts = request.into_parts();
            let metadata = ArtifactManifestMetadata::from_stream_parts(&parts);
            let handle = self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
            return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
        }

        let deadline = tokio::time::Instant::now() + self.completion_timeout;
        let permit = tokio::select! {
            biased;
            () = self.force_shutdown.cancelled() => Err(ArtifactFailureCode::ShutdownInterrupted),
            () = tokio::time::sleep_until(deadline) => Err(ArtifactFailureCode::CompletionTimeout),
            permit = Arc::clone(&self.shared.item_capacity).acquire_owned() => {
                permit.map_err(|_| ArtifactFailureCode::WriterUnavailable)
            }
        };
        let item_permit = match permit {
            Ok(permit) if self.shared.is_accepting() => permit,
            Ok(_) => {
                let parts = request.into_parts();
                let metadata = ArtifactManifestMetadata::from_stream_parts(&parts);
                let handle = self.ready_failure(metadata, ArtifactFailureCode::WriterUnavailable);
                return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
            }
            Err(code) => {
                let parts = request.into_parts();
                let metadata = ArtifactManifestMetadata::from_stream_parts(&parts);
                let handle = self.ready_failure(metadata, code);
                return ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle);
            }
        };
        let parts = request.into_parts();
        let metadata = ArtifactManifestMetadata::from_stream_parts(&parts);
        self.start_stream_admitted(metadata, sender, item_permit)
    }

    fn start_stream_admitted(
        &self,
        metadata: ArtifactManifestMetadata,
        sender: mpsc::Sender<ArtifactWriterCommand>,
        item_permit: OwnedSemaphorePermit,
    ) -> ArtifactStreamCapture {
        let disk_bytes = match gzip_worst_case_reservation(0) {
            Some(bytes) => bytes,
            None => {
                let handle =
                    self.ready_failure(metadata, ArtifactFailureCode::DiskReserveExhausted);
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
        let fallback = metadata.failed_manifest(ArtifactFailureCode::WriterUnavailable);
        let (completion, handle) = ArtifactCaptureHandle::pending_owned(
            fallback,
            ownership.clone(),
            self.force_shutdown.clone(),
        );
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
                        ArtifactFailureCode::WriterUnavailable
                    }
                    mpsc::error::TrySendError::Full(ArtifactWriterCommand::Stream(_)) => {
                        ArtifactFailureCode::ItemCapacityExhausted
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
        metadata: ArtifactManifestMetadata,
        code: ArtifactFailureCode,
    ) -> ArtifactCaptureHandle {
        self.shared.record_failure(code);
        ArtifactCaptureHandle::ready(metadata.failed_manifest(code))
    }

    fn force_stream_sessions(&self, code: ArtifactFailureCode) {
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

async fn supervise_dispatcher<F>(
    dispatcher: F,
    shared: Arc<ArtifactWriterShared>,
    task_reporter: Option<TaskReporter>,
) where
    F: std::future::Future<Output = ()> + Send,
{
    if let Some(reporter) = task_reporter.as_ref() {
        reporter.entered_run_body();
    }
    let panicked = AssertUnwindSafe(dispatcher).catch_unwind().await.is_err();
    let stop_requested = task_reporter
        .as_ref()
        .is_some_and(TaskReporter::stop_requested);
    if panicked {
        shared.mark_terminal_degraded();
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic);
        }
        crate::error_event!("artifact.writer_dispatcher_panicked");
    } else if task_reporter.is_some() && !stop_requested {
        shared.mark_terminal_degraded();
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::UnexpectedReturn);
        }
        crate::error_event!("artifact.writer_dispatcher_returned");
    }
}

impl ArtifactStore for ArtifactWriter {
    fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCode> {
        ArtifactWriter::try_reserve_plaintext(self, plaintext_bytes)
    }

    fn capture(&self, request: ArtifactCaptureRequest) -> ArtifactCaptureHandle {
        self.capture_inner(request, None)
    }

    fn capture_when_available(
        &self,
        request: ArtifactCaptureRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ArtifactCaptureHandle> + Send + '_>>
    {
        Box::pin(self.capture_when_available_inner(request, None))
    }

    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequest,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        ArtifactWriter::capture_with_plaintext_reservation(self, request, reservation)
    }

    fn capture_with_plaintext_reservation_when_available(
        &self,
        request: ArtifactCaptureRequest,
        reservation: ArtifactPlaintextReservation,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ArtifactCaptureHandle> + Send + '_>>
    {
        Box::pin(self.capture_when_available_inner(request, Some(reservation)))
    }

    fn start_stream(&self, request: ArtifactStreamCaptureRequest) -> ArtifactStreamCapture {
        self.start_stream_inner(request)
    }

    fn start_stream_when_available(
        &self,
        request: ArtifactStreamCaptureRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ArtifactStreamCapture> + Send + '_>>
    {
        Box::pin(self.start_stream_when_available_inner(request))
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
        self.force_stream_sessions(ArtifactFailureCode::ShutdownInterrupted);
        self.blocking_executor.close();
    }
}

#[cfg(test)]
mod tests;
