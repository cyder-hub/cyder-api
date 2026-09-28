use std::sync::Arc;

use crate::{
    logging::RequestObservationContext, service::runtime::user_governance::UserRequestLeaseGuard,
};

use super::transport::lifecycle::ProxyTerminationCoordinator;

/// Owns the User admission lease through non-stream and streaming completion.
/// `UserRequestLeaseGuard` renews long streams and releases on cancellation.
pub(crate) struct ApiKeyRequestLeaseFinalizer {
    guard: Option<UserRequestLeaseGuard>,
    observation: Arc<RequestObservationContext>,
    coordinator: Option<ProxyTerminationCoordinator>,
}

impl ApiKeyRequestLeaseFinalizer {
    pub(crate) fn new(
        guard: UserRequestLeaseGuard,
        observation: Arc<RequestObservationContext>,
    ) -> Self {
        Self {
            guard: Some(guard),
            observation,
            coordinator: None,
        }
    }

    pub(crate) fn with_coordinator(mut self, coordinator: ProxyTerminationCoordinator) -> Self {
        self.coordinator = Some(coordinator);
        self
    }

    pub(crate) async fn release(&mut self) {
        let Some(guard) = self.guard.take() else {
            return;
        };
        if let Some(coordinator) = &self.coordinator {
            coordinator.claim_lease_release();
        }
        let user_id = guard.lease().user_id();
        let lease_id = guard.lease().lease_id().to_owned();
        if let Err(_error) = guard.finish().await {
            crate::warn_event!(
                "auth.request_lease_release_failed",
                request_id = self.observation.request_id(),
                user_id = user_id,
                lease_id = lease_id,
            );
        }
    }
}

impl Drop for ApiKeyRequestLeaseFinalizer {
    fn drop(&mut self) {
        if self.guard.is_some() {
            if let Some(coordinator) = &self.coordinator {
                coordinator.claim_lease_release();
            }
            // The User guard owns one lease and its Drop path releases it.
            self.guard.take();
        }
    }
}
