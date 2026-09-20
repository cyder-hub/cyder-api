use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Clone, Debug)]
pub struct ImageGenerationAdmission {
    capacity: usize,
    slots: Arc<Semaphore>,
}

impl ImageGenerationAdmission {
    pub fn new(capacity: usize) -> Self {
        assert!((1..=64).contains(&capacity));
        Self {
            capacity,
            slots: Arc::new(Semaphore::new(capacity)),
        }
    }

    /// Fail-fast by contract: image requests never queue for a process slot.
    pub fn try_acquire(&self) -> Result<ImageGenerationLease, ImageAdmissionFull> {
        Arc::clone(&self.slots)
            .try_acquire_owned()
            .map(|permit| ImageGenerationLease { permit })
            .map_err(|_| ImageAdmissionFull)
    }

    pub fn active(&self) -> usize {
        self.capacity.saturating_sub(self.slots.available_permits())
    }
}

#[derive(Debug)]
pub struct ImageGenerationLease {
    permit: OwnedSemaphorePermit,
}

impl ImageGenerationLease {
    pub fn is_held(&self) -> bool {
        self.permit.num_permits() == 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("image generation capacity is full")]
pub struct ImageAdmissionFull;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn admission_is_fail_fast_and_raii_returns_every_slot() {
        let admission = ImageGenerationAdmission::new(4);
        let leases = (0..4)
            .map(|_| admission.try_acquire().unwrap())
            .collect::<Vec<_>>();
        assert!(leases.iter().all(ImageGenerationLease::is_held));
        assert_eq!(admission.active(), 4);
        assert_eq!(admission.try_acquire().unwrap_err(), ImageAdmissionFull);
        drop(leases);
        assert_eq!(admission.active(), 0);
        assert!(admission.try_acquire().is_ok());
    }
}
