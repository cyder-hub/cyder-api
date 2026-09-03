use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, mpsc as std_mpsc},
    thread,
};

use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

use super::super::{
    ArtifactFailureCodeV4, ArtifactObjectBackend, ArtifactObjectCapacity,
    ArtifactObjectWriteSuccess,
};
#[cfg(test)]
use super::state::ArtifactWorkerHook;
use super::{
    admission::InFlightReservation,
    finite::execute_blocking_write,
    state::{ArtifactWriterShared, CapacityProbeFailure},
    stream::{ArtifactSubmission, ArtifactWriterCommand, run_stream_command},
};

type ArtifactBlockingJob = Box<dyn FnOnce() + Send + 'static>;

/// Fixed-size blocking executor dedicated to Artifact compression and filesystem I/O.
///
/// Its threads are deliberately independent from Tokio's blocking pool. Closing the
/// writer disconnects idle workers and detaches any operation that exceeded the
/// configured deadline, so Tokio runtime shutdown is never held hostage by an
/// uninterruptible filesystem call.
pub(super) struct ArtifactBlockingExecutor {
    sender: Mutex<Option<std_mpsc::SyncSender<ArtifactBlockingJob>>>,
}

impl ArtifactBlockingExecutor {
    pub(super) fn new(worker_count: usize) -> Self {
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

    pub(super) fn submit<T>(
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

    pub(super) fn close(&self) {
        self.sender
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
    }
}

pub(super) async fn run_capacity_probe(
    backend: Arc<ArtifactObjectBackend>,
    worker_capacity: Arc<Semaphore>,
) -> Result<Option<ArtifactObjectCapacity>, CapacityProbeFailure> {
    let permit = worker_capacity
        .acquire_owned()
        .await
        .map_err(|_| CapacityProbeFailure::Unavailable)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        backend
            .capacity()
            .map_err(|_| CapacityProbeFailure::Storage)
    })
    .await
    .map_err(|_| CapacityProbeFailure::Panicked)?
}

pub(super) async fn run_dispatcher(
    mut receiver: mpsc::Receiver<ArtifactWriterCommand>,
    worker_capacity: Arc<Semaphore>,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    force_shutdown: CancellationToken,
    shared: Arc<ArtifactWriterShared>,
    backend: Arc<ArtifactObjectBackend>,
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
                        ArtifactFailureCodeV4::ShutdownInterrupted,
                        &shared,
                    );
                }
                tasks.abort_all();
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
                            Arc::clone(&backend),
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
                        shared.record_failure(ArtifactFailureCodeV4::ShutdownInterrupted);
                        submission.complete_failed(ArtifactFailureCodeV4::ShutdownInterrupted);
                        continue;
                    }
                    () = tokio::time::sleep_until(deadline) => {
                        shared.record_failure(ArtifactFailureCodeV4::CompletionTimeout);
                        submission.complete_failed(ArtifactFailureCodeV4::CompletionTimeout);
                        continue;
                    }
                    permit = Arc::clone(&worker_capacity).acquire_owned() => permit,
                };
                let Ok(permit) = permit else {
                    shared.record_failure(ArtifactFailureCodeV4::WriterUnavailable);
                    submission.complete_failed(ArtifactFailureCodeV4::WriterUnavailable);
                    continue;
                };
                tasks.spawn(run_submission(
                    submission,
                    permit,
                    Arc::clone(&blocking_executor),
                    Arc::clone(&shared),
                    Arc::clone(&backend),
                    force_shutdown.clone(),
                    #[cfg(test)]
                    Arc::clone(&worker_hook),
                ));
            }
        }
    }
}

pub(super) async fn run_submission(
    submission: ArtifactSubmission,
    worker_permit: OwnedSemaphorePermit,
    blocking_executor: Arc<ArtifactBlockingExecutor>,
    shared: Arc<ArtifactWriterShared>,
    backend: Arc<ArtifactObjectBackend>,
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
    let worker_cancellation = force_shutdown.child_token();
    let completion_cancellation = worker_cancellation.clone();
    let worker = blocking_executor.submit(move || {
        let _worker_permit = worker_permit;
        let _plaintext_reservation = plaintext_reservation;
        let _disk_reservation = disk_reservation;
        let _in_flight = in_flight;
        let _ownership = ownership;
        #[cfg(test)]
        worker_hook.before_execute();
        execute_blocking_write(
            backend,
            worker_shared,
            worker_metadata,
            body,
            deadline,
            worker_cancellation,
        )
    });

    let Ok(mut worker) = worker else {
        shared.record_failure(ArtifactFailureCodeV4::WriterUnavailable);
        shared.mark_degraded();
        let _ =
            completion.complete(metadata.failed_manifest(ArtifactFailureCodeV4::WriterUnavailable));
        return;
    };

    enum CompletionResult {
        Worker(Result<ArtifactObjectWriteSuccess, ArtifactFailureCodeV4>),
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
            shared.record_failure(ArtifactFailureCodeV4::WriterUnavailable);
            shared.mark_degraded();
            metadata.failed_manifest(ArtifactFailureCodeV4::WriterUnavailable)
        }
        CompletionResult::Timeout => {
            completion_cancellation.cancel();
            shared.record_failure(ArtifactFailureCodeV4::CompletionTimeout);
            shared.mark_degraded();
            metadata.failed_manifest(ArtifactFailureCodeV4::CompletionTimeout)
        }
        CompletionResult::Shutdown => {
            completion_cancellation.cancel();
            shared.record_failure(ArtifactFailureCodeV4::ShutdownInterrupted);
            metadata.failed_manifest(ArtifactFailureCodeV4::ShutdownInterrupted)
        }
    };
    let _ = completion.complete(manifest);
}
