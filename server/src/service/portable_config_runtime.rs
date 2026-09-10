//! Process-local state for Portable Config activation and restart isolation.
//!
//! The latch is deliberately not persisted.  A successful import changes the
//! database-backed configuration graph, while the services and proxy pipeline
//! in this process still hold the pre-import runtime snapshot.  Keeping this
//! state beside `AppState` makes that boundary explicit and gives startup a
//! clean reset by construction.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use cyder_domain::portable_config::ActivationState;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

#[derive(Debug)]
pub(crate) struct PortableConfigRuntimeState {
    process_started_at: i64,
    restart_required: Arc<AtomicBool>,
    manager_mutation_gate: Arc<RwLock<()>>,
}

impl PortableConfigRuntimeState {
    pub(crate) fn new() -> Self {
        Self::new_at(current_unix_millis())
    }

    pub(crate) fn new_at(process_started_at: i64) -> Self {
        Self {
            process_started_at: process_started_at.max(0),
            restart_required: Arc::new(AtomicBool::new(false)),
            manager_mutation_gate: Arc::new(RwLock::new(())),
        }
    }

    #[cfg(test)]
    pub(crate) fn process_started_at(&self) -> i64 {
        self.process_started_at
    }

    pub(crate) fn apply_now(&self, now: i64) -> i64 {
        now.max(0).max(self.process_started_at.saturating_add(1))
    }

    pub(crate) fn restart_required(&self) -> bool {
        self.restart_required.load(Ordering::Acquire)
    }

    /// Set after the database transaction has committed and before the
    /// operation constructs its response.  This is a one-way process-local
    /// latch; only a newly bootstrapped `AppState` clears it.
    pub(crate) fn mark_restart_required(&self) {
        self.restart_required.store(true, Ordering::Release);
    }

    /// Admit one protected Manager mutation and keep the returned permit for
    /// the complete request lifetime, including body extraction and handler
    /// execution. A queued Apply writer prevents later readers from barging.
    pub(crate) async fn admit_manager_mutation(&self) -> Option<OwnedRwLockReadGuard<()>> {
        let permit = Arc::clone(&self.manager_mutation_gate).read_owned().await;
        (!self.restart_required()).then_some(permit)
    }

    /// Close mutation admission and drain every mutation that was admitted
    /// before Apply checks the target and starts its transaction.
    pub(crate) async fn close_manager_mutation_admission(
        &self,
    ) -> Option<OwnedRwLockWriteGuard<()>> {
        let permit = Arc::clone(&self.manager_mutation_gate).write_owned().await;
        (!self.restart_required()).then_some(permit)
    }

    /// Build a commit-owned hook. The latch is published before the exclusive
    /// mutation permit is released, so no Manager writer can cross the commit
    /// boundary without observing restart-required mode.
    pub(crate) fn commit_restart_isolation_hook(
        &self,
        permit: OwnedRwLockWriteGuard<()>,
    ) -> impl FnOnce() + Send + 'static {
        let restart_required = Arc::clone(&self.restart_required);
        move || {
            restart_required.store(true, Ordering::Release);
            drop(permit);
        }
    }

    pub(crate) fn activation_state(&self, applied_at: Option<i64>) -> ActivationState {
        if self.restart_required() {
            return ActivationState::RestartRequired;
        }

        match applied_at {
            None => ActivationState::NoImport,
            Some(applied_at) if applied_at >= self.process_started_at => {
                ActivationState::RestartRequired
            }
            Some(applied_at) if applied_at >= 0 => ActivationState::Active,
            // Invalid persisted timestamps must never make a process appear
            // active.  Status remains fail-closed until a clean restart.
            Some(_) => ActivationState::RestartRequired,
        }
    }

    pub(crate) fn manager_request_is_allowed(&self, path: &str) -> bool {
        !self.restart_required() || restart_safe_manager_path(path)
    }
}

fn current_unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

fn restart_safe_manager_path(path: &str) -> bool {
    let path = path.trim_end_matches('/');

    // Authentication routes are normally merged after the access middleware,
    // but retaining this exception keeps the policy correct if route assembly
    // changes later.
    path == "/manager/api/auth"
        || path.contains("/manager/api/auth/")
        || path.ends_with("/portable-config/status")
        || path.ends_with("/portable-config/inspect")
        || path.ends_with("/portable-config/import/apply")
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use cyder_domain::portable_config::ActivationState;

    use super::PortableConfigRuntimeState;

    #[test]
    fn startup_state_is_clear_and_activation_is_fail_closed() {
        let state = PortableConfigRuntimeState::new_at(1_000);
        assert_eq!(state.process_started_at(), 1_000);
        assert!(!state.restart_required());
        assert_eq!(state.activation_state(None), ActivationState::NoImport);
        assert_eq!(state.activation_state(Some(999)), ActivationState::Active);
        assert_eq!(
            state.activation_state(Some(1_000)),
            ActivationState::RestartRequired
        );
        assert_eq!(
            state.activation_state(Some(-1)),
            ActivationState::RestartRequired
        );
        assert_eq!(state.apply_now(999), 1_001);
        assert_eq!(state.apply_now(1_050), 1_050);
    }

    #[test]
    fn restart_latch_is_one_way_and_manager_allowlist_is_narrow() {
        let state = PortableConfigRuntimeState::new_at(1_000);
        assert!(state.manager_request_is_allowed("/ai/manager/api/provider"));
        state.mark_restart_required();
        assert!(state.restart_required());
        assert!(!state.manager_request_is_allowed("/ai/manager/api/provider"));
        assert!(state.manager_request_is_allowed("/ai/manager/api/auth/status"));
        assert!(state.manager_request_is_allowed("/ai/manager/api/portable-config/status"));
        assert!(state.manager_request_is_allowed("/ai/manager/api/portable-config/inspect"));
        assert!(state.manager_request_is_allowed("/ai/manager/api/portable-config/import/apply"));
        assert!(
            !state.manager_request_is_allowed("/ai/manager/api/portable-config/import/preview")
        );
    }

    #[tokio::test]
    async fn apply_admission_drains_existing_mutations_and_publishes_latch_before_release() {
        let state = Arc::new(PortableConfigRuntimeState::new_at(1_000));
        let admitted = state
            .admit_manager_mutation()
            .await
            .expect("mutation should be admitted before Apply");
        let apply_state = Arc::clone(&state);
        let apply = tokio::spawn(async move {
            apply_state
                .close_manager_mutation_admission()
                .await
                .expect("Apply should close admission")
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(
            !apply.is_finished(),
            "Apply must drain the admitted mutation"
        );
        drop(admitted);

        let exclusive = apply.await.expect("Apply admission task should join");
        let hook = state.commit_restart_isolation_hook(exclusive);
        hook();
        assert!(state.restart_required());
        assert!(state.admit_manager_mutation().await.is_none());
    }
}
