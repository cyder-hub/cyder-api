use super::*;

/// The queue slot and finalizer slot are acquired before any upstream dispatch.
/// Retaining the finalizer permit through commit also bounds unfinished work.
pub(crate) struct EvidenceReservation {
    pub(super) timings: Vec<StageTiming>,
    pub(super) shared: Arc<WriterShared>,
    pub(super) queue: Option<mpsc::OwnedPermit<BufferedSubmission>>,
    pub(super) _finalizer: tokio::sync::OwnedSemaphorePermit,
    pub(super) completion: tokio::sync::watch::Sender<Option<RequestCompletionPersistence>>,
}

impl EvidenceReservation {
    pub(crate) fn record_stage(
        &mut self,
        stage: crate::service::performance_log::Stage,
        started: Instant,
    ) {
        self.timings.push(StageTiming::elapsed(stage, started));
    }

    pub(crate) fn take_stages(&mut self) -> Vec<StageTiming> {
        std::mem::take(&mut self.timings)
    }
    pub(crate) fn subscribe(
        &self,
    ) -> tokio::sync::watch::Receiver<Option<RequestCompletionPersistence>> {
        self.completion.subscribe()
    }
    pub(super) fn complete(&mut self, persistence: RequestCompletionPersistence) {
        self.completion.send_replace(Some(persistence));
    }
}

impl Drop for EvidenceReservation {
    fn drop(&mut self) {
        if self.completion.borrow().is_none() {
            self.complete(RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::AdmissionTaskUnavailable,
                error_category: Some(EvidenceErrorCategory::Invariant),
            });
        }
        let mut state = self
            .shared
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.reservations_active -= 1;
        drop(state);
        self.shared.changed.notify_waiters();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidenceAdmissionResult {
    Accepted(SubmissionSequence),
    Gap {
        sequence: SubmissionSequence,
        reason: EvidenceGapReason,
    },
}

pub(crate) struct EvidenceSubmission {
    pub(super) sequence: SubmissionSequence,
    pub(super) input: TerminalRequestInput,
    pub(super) resources: SubmissionResources,
}

impl EvidenceSubmission {
    pub(crate) fn with_stages(mut self, timings: Vec<StageTiming>) -> Self {
        self.resources.timings = timings;
        self
    }
    pub(crate) fn with_reservation(mut self, reservation: Option<EvidenceReservation>) -> Self {
        self.resources.reservation = reservation;
        self
    }
    #[cfg(test)]
    pub(crate) fn new(sequence: SubmissionSequence, input: TerminalRequestInput) -> Self {
        Self {
            sequence,
            input,
            resources: SubmissionResources::default(),
        }
    }

    pub(crate) fn with_resources(
        sequence: SubmissionSequence,
        input: TerminalRequestInput,
        artifact_ownership: Vec<ArtifactOwnershipGuard>,
        completion: Option<RequestCompletionNotifier>,
    ) -> Self {
        Self {
            sequence,
            input,
            resources: SubmissionResources {
                _artifact_ownership: artifact_ownership,
                completion,
                reservation: None,
                timings: Vec::new(),
            },
        }
    }
}

#[derive(Default)]
pub(super) struct SubmissionResources {
    pub(super) timings: Vec<StageTiming>,
    pub(super) _artifact_ownership: Vec<ArtifactOwnershipGuard>,
    pub(super) completion: Option<RequestCompletionNotifier>,
    pub(super) reservation: Option<EvidenceReservation>,
}

impl SubmissionResources {
    pub(super) fn complete_receipt(&mut self, persistence: RequestCompletionPersistence) {
        if let Some(reservation) = self.reservation.as_mut() {
            reservation.complete(persistence);
        }
        if let Some(completion) = self.completion.take() {
            completion.complete(persistence);
        }
    }
}

impl EvidenceAdmissionResult {
    #[cfg(test)]
    pub(crate) const fn accepted(self) -> bool {
        matches!(self, Self::Accepted(_))
    }
}

pub(super) struct ByteReservation {
    pub(super) shared: Arc<WriterShared>,
    pub(super) bytes: usize,
}

impl Drop for ByteReservation {
    fn drop(&mut self) {
        let mut state = self
            .shared
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.buffered_bytes = state.buffered_bytes.saturating_sub(self.bytes);
        drop(state);
        self.shared.changed.notify_waiters();
    }
}

pub(super) struct AdmissionWaiterGuard {
    shared: Arc<WriterShared>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl AdmissionWaiterGuard {
    pub(super) fn new(
        shared: Arc<WriterShared>,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) -> Self {
        shared.mark_waiter_started();
        Self {
            shared,
            _permit: permit,
        }
    }
}

impl Drop for AdmissionWaiterGuard {
    fn drop(&mut self) {
        self.shared.mark_waiter_finished();
    }
}

pub(super) struct PendingAdmission {
    pub(super) sequence: SubmissionSequence,
    pub(super) request_id: RequestRecordId,
    pub(super) input: Option<TerminalRequestInput>,
    pub(super) resources: Option<SubmissionResources>,
    pub(super) reservation: Option<ByteReservation>,
    pub(super) shared: Arc<WriterShared>,
    pub(super) completed: bool,
}

impl PendingAdmission {
    pub(super) fn new(
        sequence: SubmissionSequence,
        input: TerminalRequestInput,
        resources: SubmissionResources,
        reservation: ByteReservation,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            request_id: input.terminal().input().record.request_id.clone(),
            input: Some(input),
            resources: Some(resources),
            reservation: Some(reservation),
            shared,
            completed: false,
        }
    }

    pub(super) fn into_buffered(mut self) -> BufferedSubmission {
        self.completed = true;
        BufferedSubmission::new(
            self.sequence,
            self.input
                .take()
                .expect("pending terminal Evidence input should be consumed once"),
            self.resources
                .take()
                .expect("pending evidence resources should be consumed once"),
            self.reservation
                .take()
                .expect("pending evidence byte reservation should be consumed once"),
            Arc::clone(&self.shared),
        )
    }

    pub(super) fn fail(mut self, reason: EvidenceGapReason) {
        if let Some(resources) = self.resources.as_mut() {
            resources.complete_receipt(RequestCompletionPersistence::Failed {
                reason,
                error_category: None,
            });
        }
        self.shared
            .record_gap(self.sequence, &self.request_id, reason, 0, None);
        self.completed = true;
    }
}

impl Drop for PendingAdmission {
    fn drop(&mut self) {
        if !self.completed {
            self.shared.record_gap(
                self.sequence,
                &self.request_id,
                EvidenceGapReason::AdmissionTaskUnavailable,
                0,
                Some(EvidenceErrorCategory::Invariant),
            );
        }
    }
}
