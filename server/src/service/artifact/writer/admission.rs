use std::{fmt, sync::Arc};

use tokio::sync::OwnedSemaphorePermit;

use super::{super::ArtifactFailureCodeV4, state::ArtifactWriterShared};
use crate::domain::request_evidence::RequestRecordId;

#[derive(Clone)]
pub(crate) struct ArtifactOwnershipGuard(Arc<ArtifactOwnershipLease>);

pub(super) struct ArtifactOwnershipLease {
    shared: Arc<ArtifactWriterShared>,
    request_id: RequestRecordId,
    artifact_kind: super::super::ArtifactKindV4,
}

impl ArtifactOwnershipGuard {
    pub(super) fn new(
        shared: Arc<ArtifactWriterShared>,
        request_id: RequestRecordId,
        artifact_kind: super::super::ArtifactKindV4,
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
        artifact_kind: super::super::ArtifactKindV4,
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

pub(super) struct QueueReservation {
    pub(super) shared: Arc<ArtifactWriterShared>,
    pub(super) _permit: OwnedSemaphorePermit,
}

impl QueueReservation {
    pub(super) fn new(shared: Arc<ArtifactWriterShared>, permit: OwnedSemaphorePermit) -> Self {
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
    pub(super) shared: Option<Arc<ArtifactWriterShared>>,
    pub(super) plaintext_bytes: usize,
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

    pub(super) fn transfer_to(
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

pub(super) struct ArtifactPlaintextTransfer {
    pub(super) shared: Arc<ArtifactWriterShared>,
    pub(super) plaintext_bytes: usize,
}

impl Drop for ArtifactPlaintextTransfer {
    fn drop(&mut self) {
        self.shared.release_plaintext(self.plaintext_bytes);
    }
}

pub(super) struct ArtifactDiskReservation {
    pub(super) shared: Arc<ArtifactWriterShared>,
    pub(super) disk_bytes: u64,
    pub(super) stream: bool,
    pub(super) bounded: bool,
}

impl ArtifactDiskReservation {
    pub(super) fn grow_to(&mut self, target_bytes: u64) -> Result<(), ArtifactFailureCodeV4> {
        if !self.bounded {
            return Ok(());
        }
        if target_bytes <= self.disk_bytes {
            return Ok(());
        }
        self.shared
            .try_grow_disk(self.disk_bytes, target_bytes, self.stream)?;
        self.disk_bytes = target_bytes;
        Ok(())
    }

    pub(super) fn shrink_to(&mut self, target_bytes: u64) {
        if !self.bounded {
            return;
        }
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
        if self.bounded {
            self.shared.release_disk(self.disk_bytes, self.stream);
        }
    }
}

pub(super) struct InFlightReservation {
    pub(super) shared: Arc<ArtifactWriterShared>,
}

impl InFlightReservation {
    pub(super) fn new(shared: Arc<ArtifactWriterShared>) -> Self {
        shared.mark_in_flight();
        Self { shared }
    }
}

impl Drop for InFlightReservation {
    fn drop(&mut self) {
        self.shared.release_in_flight();
    }
}
