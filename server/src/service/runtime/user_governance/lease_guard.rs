use std::sync::Arc;

use cyder_domain::user::UserRequestLease;
use tokio::sync::watch;

use crate::service::app_state::AppStoreError;

use super::UserGovernanceService;

/// Owns one admitted execution, including the streamed response lifetime.
/// Explicit finish and task cancellation both release the same lease once.
pub struct UserRequestLeaseGuard {
    governance: Arc<UserGovernanceService>,
    lease: Option<UserRequestLease>,
    stop_renewal: watch::Sender<bool>,
}

impl UserRequestLeaseGuard {
    pub(super) fn new(governance: Arc<UserGovernanceService>, lease: UserRequestLease) -> Self {
        let (stop_renewal, mut stop_receiver) = watch::channel(false);
        let renewal_governance = Arc::clone(&governance);
        let renewal_lease = lease.clone();
        let interval = governance.lease_renewal_interval();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        match renewal_governance.renew_lease(&renewal_lease).await {
                            Ok(true) => {},
                            Ok(false) => {
                                crate::warn_event!("user_governance.lease_expired_during_execution",
                                    user_id = renewal_lease.user_id(), lease_id = renewal_lease.lease_id());
                                break;
                            },
                            Err(_error) => {
                                crate::warn_event!("user_governance.lease_renewal_failed",
                                    user_id = renewal_lease.user_id(), lease_id = renewal_lease.lease_id());
                            },
                        }
                    }
                    changed = stop_receiver.changed() => {
                        if changed.is_err() || *stop_receiver.borrow() { break; }
                    }
                }
            }
        });
        Self {
            governance,
            lease: Some(lease),
            stop_renewal,
        }
    }

    pub fn lease(&self) -> &UserRequestLease {
        self.lease.as_ref().expect("active User lease guard")
    }

    pub async fn finish(mut self) -> Result<(), AppStoreError> {
        let _ = self.stop_renewal.send(true);
        if let Some(lease) = self.lease.as_ref() {
            self.governance.release(lease).await?;
            self.lease.take();
        }
        Ok(())
    }
}

impl Drop for UserRequestLeaseGuard {
    fn drop(&mut self) {
        let _ = self.stop_renewal.send(true);
        let Some(lease) = self.lease.take() else {
            return;
        };
        let governance = Arc::clone(&self.governance);
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            crate::warn_event!(
                "user_governance.lease_drop_without_runtime",
                user_id = lease.user_id(),
                lease_id = lease.lease_id()
            );
            return;
        };
        handle.spawn(async move {
            if let Err(_error) = governance.release(&lease).await {
                crate::warn_event!(
                    "user_governance.lease_drop_release_failed",
                    user_id = lease.user_id(),
                    lease_id = lease.lease_id()
                );
            }
        });
    }
}
