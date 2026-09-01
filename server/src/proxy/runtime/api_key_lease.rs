use std::sync::Arc;

use {
    crate::logging::RequestObservationContext,
    crate::service::{app_state::AppState, runtime::ApiKeyGovernanceService},
    cyder_domain::api_key::ApiKeyRequestLease,
};

use super::transport::lifecycle::ProxyTerminationCoordinator;

pub(crate) struct ApiKeyRequestLeaseFinalizer {
    governance: Arc<ApiKeyGovernanceService>,
    lease: Option<ApiKeyRequestLease>,
    observation: Arc<RequestObservationContext>,
    coordinator: Option<ProxyTerminationCoordinator>,
}

impl ApiKeyRequestLeaseFinalizer {
    pub(crate) fn new(
        app_state: &Arc<AppState>,
        lease: Option<ApiKeyRequestLease>,
        observation: Arc<RequestObservationContext>,
    ) -> Self {
        Self {
            governance: Arc::clone(&app_state.api_key_governance()),
            lease,
            observation,
            coordinator: None,
        }
    }

    pub(crate) fn with_coordinator(mut self, coordinator: ProxyTerminationCoordinator) -> Self {
        self.coordinator = Some(coordinator);
        self
    }

    pub(crate) async fn release(&mut self) {
        let lease = self.lease.take();
        if lease.is_none() {
            return;
        }
        if let Some(coordinator) = &self.coordinator
            && !coordinator.claim_lease_release()
        {
            return;
        }
        if let Some(lease) = lease {
            let api_key_id = lease.api_key_id();
            let lease_id = lease.lease_id().to_string();
            if let Err(_error) = self.governance.release_api_key_request_lease(lease).await {
                crate::warn_event!(
                    "auth.request_lease_release_failed",
                    request_id = self.observation.request_id(),
                    api_key_id = api_key_id,
                    lease_id = lease_id,
                );
            }
        }
    }
}

impl Drop for ApiKeyRequestLeaseFinalizer {
    fn drop(&mut self) {
        let lease = self.lease.take();
        if lease.is_none() {
            return;
        }
        if let Some(coordinator) = &self.coordinator
            && !coordinator.claim_lease_release()
        {
            return;
        }
        let governance = Arc::clone(&self.governance);
        let observation = Arc::clone(&self.observation);
        let api_key_id = lease.as_ref().map(ApiKeyRequestLease::api_key_id);
        let lease_id = lease.as_ref().map(|lease| lease.lease_id().to_string());

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            crate::warn_event!(
                "auth.request_lease_drop_without_runtime",
                request_id = observation.request_id(),
                api_key_id = api_key_id.unwrap_or_default(),
                lease_id = lease_id.as_deref().unwrap_or("none"),
            );
            return;
        };

        handle.spawn(crate::logging::with_request_observation_scope(
            observation,
            async move {
                if let Some(lease) = lease
                    && let Err(_error) = governance.release_api_key_request_lease(lease).await
                {
                    crate::warn_event!(
                        "auth.request_lease_drop_release_failed",
                        api_key_id = api_key_id.unwrap_or_default(),
                        lease_id = lease_id.as_deref().unwrap_or("none"),
                    );
                }
            },
        ));
    }
}
