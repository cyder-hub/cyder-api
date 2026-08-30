use super::*;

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
    pub(super) envelope: VersionedEvidenceEnvelope,
    pub(super) resources: SubmissionResources,
}

impl EvidenceSubmission {
    #[cfg(test)]
    pub(crate) fn new<E>(sequence: SubmissionSequence, envelope: E) -> Self
    where
        E: Into<VersionedEvidenceEnvelope>,
    {
        Self {
            sequence,
            envelope: envelope.into(),
            resources: SubmissionResources::default(),
        }
    }

    pub(crate) fn with_resources<E>(
        sequence: SubmissionSequence,
        envelope: E,
        artifact_ownership: Vec<ArtifactOwnershipGuard>,
        credit_lease: Option<CreditRuntimeLease>,
    ) -> Self
    where
        E: Into<VersionedEvidenceEnvelope>,
    {
        Self {
            sequence,
            envelope: envelope.into(),
            resources: SubmissionResources {
                _artifact_ownership: artifact_ownership,
                credit_lease,
            },
        }
    }
}

#[derive(Default)]
pub(super) struct SubmissionResources {
    pub(super) _artifact_ownership: Vec<ArtifactOwnershipGuard>,
    pub(super) credit_lease: Option<CreditRuntimeLease>,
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
    pub(super) envelope: Option<VersionedEvidenceEnvelope>,
    pub(super) resources: Option<SubmissionResources>,
    pub(super) reservation: Option<ByteReservation>,
    pub(super) shared: Arc<WriterShared>,
    pub(super) completed: bool,
}

impl PendingAdmission {
    pub(super) fn new(
        sequence: SubmissionSequence,
        envelope: VersionedEvidenceEnvelope,
        resources: SubmissionResources,
        reservation: ByteReservation,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            request_id: envelope.request_id().clone(),
            envelope: Some(envelope),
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
            self.envelope
                .take()
                .expect("pending evidence Envelope should be consumed once"),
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
