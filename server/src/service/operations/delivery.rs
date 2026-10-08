//! Bounded single-instance delivery owner. A slot includes database cleanup,
//! transport I/O and result persistence; caller cancellation cannot detach it.
use super::{SmtpTransport, WebhookTransport};
use crate::service::secret_encryption::SecretEncryptionService;
use cyder_database::{
    operations::{OperationsReadBudget, OperationsRepository, OperationsRepositoryError},
    runtime::DatabaseRuntime,
};
use cyder_domain::operations::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::{sync::Mutex, task::JoinSet, time::Instant};

trait DeliveryClock: Send + Sync {
    fn now_ms(&self) -> i64;
}
struct WallClock;
impl DeliveryClock for WallClock {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}
#[derive(Clone)]
struct Dependencies {
    database: Arc<DatabaseRuntime>,
    crypto: Arc<SecretEncryptionService>,
    webhook: Arc<WebhookTransport>,
    smtp: Arc<SmtpTransport>,
    clock: Arc<dyn DeliveryClock>,
}
#[derive(Default)]
struct Admission {
    closed: AtomicBool,
    fence: Mutex<()>,
    stop_flag: Arc<AtomicBool>,
    control: Arc<super::control::OperationsControl>,
}
#[derive(Default)]
struct State {
    jobs: JoinSet<AttemptReceipt>,
    slots: Vec<Slot>,
    completed: u64,
    storage_failures: u64,
    accepted: u64,
    delivery_failures: u64,
    probe_budget: Option<OperationsReadBudget>,
}
#[derive(Clone)]
struct Slot {
    claim: OperationsReadBudget,
    finish: Arc<std::sync::Mutex<Option<OperationsReadBudget>>>,
    finished: Arc<AtomicBool>,
}
impl Slot {
    fn new() -> Self {
        Self {
            claim: OperationsReadBudget::default(),
            finish: Arc::new(std::sync::Mutex::new(None)),
            finished: Arc::new(AtomicBool::new(false)),
        }
    }
    fn active(&self) -> bool {
        !self.finished.load(Ordering::Acquire)
            || self.claim.has_active_reads()
            || self
                .finish
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_ref()
                .is_some_and(OperationsReadBudget::has_active_reads)
    }
}
struct SlotOwner(Arc<AtomicBool>);
impl Drop for SlotOwner {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttemptReceipt {
    Idle,
    Persisted {
        notification: NotificationId,
        attempt: AttemptId,
        state: DeliveryState,
        result: DeliveryResult,
        channel: crate::service::metrics::process::NotificationChannel,
    },
    StorageUnavailable,
    StaleLease,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeliveryTickReceipt {
    pub active: usize,
    pub started: usize,
    pub completed: u64,
    pub storage_failures: u64,
    pub accepted: u64,
    pub delivery_failures: u64,
    pub stopped: bool,
    pub busy: bool,
    pub healthy_idle: bool,
}
pub(crate) struct OperationsDeliveryService {
    dependencies: Dependencies,
    admission: Arc<Admission>,
    state: Mutex<State>,
}
impl OperationsDeliveryService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        crypto: Arc<SecretEncryptionService>,
        webhook: Arc<WebhookTransport>,
        smtp: Arc<SmtpTransport>,
    ) -> Self {
        Self {
            dependencies: Dependencies {
                database,
                crypto,
                webhook,
                smtp,
                clock: Arc::new(WallClock),
            },
            admission: Arc::new(Admission::default()),
            state: Mutex::new(State::default()),
        }
    }
    pub(crate) fn with_control(mut self, control: Arc<super::control::OperationsControl>) -> Self {
        Arc::get_mut(&mut self.admission)
            .expect("bind before delivery startup")
            .stop_flag = control.stop_flag();
        Arc::get_mut(&mut self.admission)
            .expect("bind before delivery startup")
            .control = control;
        self
    }
    /// This method creates no recurring worker. Task31 supplies the supervised
    /// interval. JoinSet owns every admitted attempt even if this caller drops.
    pub(crate) async fn tick(&self) -> DeliveryTickReceipt {
        let Ok(mut state) = self.state.try_lock() else {
            return DeliveryTickReceipt {
                busy: true,
                ..Default::default()
            };
        };
        while let Some(receipt) = state.jobs.try_join_next() {
            match receipt {
                Ok(AttemptReceipt::Persisted {
                    result, channel, ..
                }) => {
                    if let Some(metrics) = self.admission.control.metrics() {
                        metrics.observe_operations_attempt(channel, result.outcome);
                    }
                    state.completed = state.completed.saturating_add(1);
                    if result.outcome == DeliveryOutcome::Accepted {
                        state.accepted = state.accepted.saturating_add(1);
                    } else {
                        state.delivery_failures = state.delivery_failures.saturating_add(1);
                    }
                }
                Ok(AttemptReceipt::StorageUnavailable | AttemptReceipt::StaleLease) | Err(_) => {
                    state.storage_failures = state.storage_failures.saturating_add(1)
                }
                _ => {}
            }
        }
        state.slots.retain(Slot::active);
        let stopped = self.admission.closed.load(Ordering::Acquire)
            || self.admission.stop_flag.load(Ordering::Acquire);
        let mut started = 0;
        let mut healthy_idle = false;
        let mut due = false;
        if !stopped && state.slots.len() < SENDER_LIMIT {
            if state
                .probe_budget
                .as_ref()
                .is_some_and(OperationsReadBudget::has_active_reads)
            {
                return DeliveryTickReceipt {
                    busy: true,
                    active: state.slots.len(),
                    completed: state.completed,
                    storage_failures: state.storage_failures,
                    accepted: state.accepted,
                    delivery_failures: state.delivery_failures,
                    ..Default::default()
                };
            }
            let budget = OperationsReadBudget::default()
                .with_stop_flag(Arc::clone(&self.admission.stop_flag));
            state.probe_budget = Some(budget.clone());
            match OperationsRepository::delivery_due_with_budget(
                &self.dependencies.database,
                self.dependencies.clock.now_ms(),
                budget,
            )
            .await
            {
                Ok(value) => {
                    due = value;
                    healthy_idle = !value && state.slots.is_empty();
                }
                Err(_) => state.storage_failures = state.storage_failures.saturating_add(1),
            }
        }
        if !stopped && due {
            for _ in state.slots.len()..SENDER_LIMIT {
                let dependencies = self.dependencies.clone();
                let admission = Arc::clone(&self.admission);
                let mut slot = Slot::new();
                slot.claim = slot
                    .claim
                    .with_stop_flag(Arc::clone(&self.admission.stop_flag));
                state.slots.push(slot.clone());
                // Construct before spawn so abort-before-first-poll releases
                // the slot as well as an attempt already being polled.
                let owner = SlotOwner(Arc::clone(&slot.finished));
                state.jobs.spawn(async move {
                    let _owner = owner;
                    attempt(dependencies, admission, slot).await
                });
                started += 1;
            }
        }
        if let Some(metrics) = self.admission.control.metrics() {
            metrics.observe_operations_senders(state.slots.len());
        }
        DeliveryTickReceipt {
            active: state.slots.len(),
            started,
            completed: state.completed,
            storage_failures: state.storage_failures,
            accepted: state.accepted,
            delivery_failures: state.delivery_failures,
            stopped,
            busy: false,
            healthy_idle,
        }
    }
    /// Commits already in progress may finish; no new claim can pass this fence
    /// after this method returns. Network attempts already admitted remain owned.
    pub(crate) async fn stop_claims(&self) {
        self.admission.closed.store(true, Ordering::Release);
        let _fence = self.admission.fence.lock().await;
    }
    /// Forced cancellation preserves unfinished durable leases. Restart marks
    /// them UNKNOWN and uses the same finite retry policy, never a free attempt.
    pub(crate) async fn cancel_and_join_until(&self, deadline: Instant) -> bool {
        self.admission.closed.store(true, Ordering::Release);
        let Ok(mut state) = tokio::time::timeout_at(deadline, self.state.lock()).await else {
            return false;
        };
        state.jobs.abort_all();
        while !state.jobs.is_empty() {
            if tokio::time::timeout_at(deadline, state.jobs.join_next())
                .await
                .is_err()
            {
                return false;
            }
        }
        loop {
            state.slots.retain(Slot::active);
            if state.slots.is_empty()
                && !state
                    .probe_budget
                    .as_ref()
                    .is_some_and(OperationsReadBudget::has_active_reads)
            {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep_until((Instant::now() + Duration::from_millis(5)).min(deadline))
                .await;
        }
    }
}
async fn attempt(
    dependencies: Dependencies,
    admission: Arc<Admission>,
    slot: Slot,
) -> AttemptReceipt {
    let claim = {
        let _fence = admission.fence.lock().await;
        if admission.closed.load(Ordering::Acquire) || admission.stop_flag.load(Ordering::Acquire) {
            return AttemptReceipt::Idle;
        }
        let Ok(id) = AttemptId::new(dependencies.database.id_generator().generate_id()) else {
            return AttemptReceipt::StorageUnavailable;
        };
        let claim = OperationsRepository::claim_with_budget(
            &dependencies.database,
            id,
            dependencies.clock.now_ms(),
            slot.claim.clone(),
        )
        .await;
        match claim {
            Ok(Some(claim)) => claim,
            Ok(None) => return AttemptReceipt::Idle,
            Err(_) => return AttemptReceipt::StorageUnavailable,
        }
    };
    let deadline = Instant::now() + Duration::from_millis(ATTEMPT_DEADLINE_MS as u64);
    let result = match &claim.job.key().destination {
        NotificationDestination::Webhook {} => {
            dependencies
                .webhook
                .send_claim(&claim, claim.event.as_ref(), &dependencies.crypto, deadline)
                .await
        }
        NotificationDestination::Smtp { .. } => {
            dependencies
                .smtp
                .send_claim(&claim, claim.event.as_ref(), &dependencies.crypto, deadline)
                .await
        }
    };
    let finish_budget = OperationsReadBudget::default();
    *slot
        .finish
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(finish_budget.clone());
    match OperationsRepository::finish_result_with_budget(
        &dependencies.database,
        claim.job.id(),
        claim.attempt_id,
        result,
        dependencies.clock.now_ms().max(claim.job.created_at_ms()),
        retry_jitter(claim.attempt_id, claim.job.attempt_count()),
        finish_budget,
    )
    .await
    {
        Ok(job) => AttemptReceipt::Persisted {
            notification: job.id(),
            attempt: claim.attempt_id,
            state: job.state(),
            result,
            channel: crate::service::metrics::process::NotificationChannel::from_destination(
                &claim.job.key().destination,
            ),
        },
        Err(OperationsRepositoryError::StaleLease) => AttemptReceipt::StaleLease,
        Err(_) => AttemptReceipt::StorageUnavailable,
    }
}
/// Deterministic bounded dispersion; no mutable global RNG or timer task.
fn retry_jitter(attempt: AttemptId, count: u8) -> i64 {
    let Some(delay) = [60_000_i64, 300_000, 900_000, 3_600_000]
        .get(usize::from(count.saturating_sub(1)))
        .copied()
    else {
        return 0;
    };
    let mut value = attempt.get() as u64;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^= value >> 31;
    (value % (2 * (delay / 5) as u64 + 1)) as i64 - delay / 5
}
#[cfg(test)]
mod tests;
