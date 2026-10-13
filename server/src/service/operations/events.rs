//! Durable incidents consume bounded evaluation batches. This service starts
//! no worker and performs no network delivery.
use super::evaluation::{EvaluationBatch, EvaluationError};
use crate::service::{
    app_state::AppState,
    operation_audit::{OperationAuditService, VerifiedOperationActor},
};
use cyder_database::{
    error::PersistenceError, operation_audit::DatabaseMutationAudit, operations::*,
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    operation_audit::{
        AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult,
        OperationTarget,
    },
    operations::*,
    user::UserOperation,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub(crate) enum OperationsEventsError {
    #[error("operations event permission required")]
    Forbidden,
    #[error("operations event revision changed")]
    Conflict,
    #[error("operations event not found")]
    NotFound,
    #[error("operations event command invalid")]
    InvalidInput,
    #[error("operations event storage unavailable")]
    StorageUnavailable,
    #[error("operations event write result unknown")]
    UnknownWriteResult,
    #[error("operations event command interrupted")]
    Internal,
}
impl From<OperationsRepositoryError> for OperationsEventsError {
    fn from(error: OperationsRepositoryError) -> Self {
        match error {
            OperationsRepositoryError::Conflict => Self::Conflict,
            OperationsRepositoryError::NotFound => Self::NotFound,
            OperationsRepositoryError::Domain(_) => Self::InvalidInput,
            OperationsRepositoryError::Persistence(
                PersistenceError::OperationDeadlineExceeded { .. }
                | PersistenceError::ResultChannelClosed
                | PersistenceError::Execution { .. },
            ) => Self::UnknownWriteResult,
            _ => Self::StorageUnavailable,
        }
    }
}
impl From<OperationsError> for OperationsEventsError {
    fn from(_: OperationsError) -> Self {
        Self::InvalidInput
    }
}

/// No caller-controlled destination, body or declaration of recovery.
#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub(crate) enum EventCommand {
    Silence {
        event_id: EventId,
        expected_revision: i64,
        until_ms: i64,
        reason: OperationsReason,
    },
    Unsilence {
        event_id: EventId,
        expected_revision: i64,
    },
    Resend {
        event_id: EventId,
        expected_revision: i64,
        reason: OperationsReason,
    },
}
impl EventCommand {
    fn identity(&self) -> (EventId, i64, OperationKind) {
        match *self {
            Self::Silence {
                event_id,
                expected_revision,
                ..
            } => (
                event_id,
                expected_revision,
                OperationKind::OperationsEventSilence,
            ),
            Self::Unsilence {
                event_id,
                expected_revision,
            } => (
                event_id,
                expected_revision,
                OperationKind::OperationsEventUnsilence,
            ),
            Self::Resend {
                event_id,
                expected_revision,
                ..
            } => (
                event_id,
                expected_revision,
                OperationKind::OperationsEventResend,
            ),
        }
    }
}
#[derive(Debug, Serialize)]
pub(crate) struct EventCommandReceipt {
    pub event: OperationsEvent,
    pub row_revision: i64,
    pub sequence: Option<NotificationSequence>,
    pub admissions: Vec<(NotificationId, AdmissionDecision)>,
}
#[derive(Debug, Default, Serialize)]
pub(crate) struct EventsTickReceipt {
    pub evaluated: usize,
    pub activated: usize,
    pub recovered: usize,
    pub closed_by_configuration: usize,
    pub delayed: bool,
}
fn effective_enabled(
    settings: &NotificationSettings,
    key: EventKey,
) -> Result<bool, OperationsError> {
    if key.is_retired() {
        return Ok(false);
    }
    match settings.rules.iter().find(|r| r.key() == key) {
        Some(rule) => Ok(rule.enabled),
        None => Ok(RuleConfig::default_for(key.rule, key.scope)?.enabled),
    }
}
struct HoldEntry {
    tracker: RuleTracker,
    active_id: Option<EventId>,
    touched_at_ms: i64,
}
#[derive(Default)]
struct EventsState {
    holds: HashMap<EventKey, HoldEntry>,
    active_cursor: i64,
    last_budget: Option<OperationsReadBudget>,
}
impl EventsState {
    fn entry(&mut self, key: EventKey, now: i64) -> &mut HoldEntry {
        if !self.holds.contains_key(&key) && self.holds.len() >= SOURCE_PAGE_LIMIT {
            if let Some(oldest) = self
                .holds
                .iter()
                .min_by_key(|(_, v)| v.touched_at_ms)
                .map(|(k, _)| *k)
            {
                self.holds.remove(&oldest);
            }
        }
        let entry = self.holds.entry(key).or_insert(HoldEntry {
            tracker: RuleTracker::default(),
            active_id: None,
            touched_at_ms: now,
        });
        entry.touched_at_ms = now;
        entry
    }
}
#[derive(Clone)]
pub(crate) struct OperationsEventsService {
    database: Arc<DatabaseRuntime>,
    audit: Arc<OperationAuditService>,
    state: Arc<Mutex<EventsState>>,
    control: Arc<super::control::OperationsControl>,
    retention: Arc<super::retention::OperationsRetention>,
}
impl OperationsEventsService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, audit: Arc<OperationAuditService>) -> Self {
        Self {
            database,
            audit,
            state: Arc::new(Mutex::new(EventsState::default())),
            control: Arc::new(Default::default()),
            retention: Default::default(),
        }
    }
    pub(crate) fn with_control(mut self, control: Arc<super::control::OperationsControl>) -> Self {
        self.control = control;
        self
    }
    pub(crate) async fn drain_until(&self, deadline: tokio::time::Instant) -> bool {
        let Ok(state) = tokio::time::timeout_at(deadline, self.state.lock()).await else {
            return false;
        };
        while state
            .last_budget
            .as_ref()
            .is_some_and(OperationsReadBudget::has_active_reads)
        {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep_until(
                (tokio::time::Instant::now() + std::time::Duration::from_millis(5)).min(deadline),
            )
            .await;
        }
        self.retention.drain_until(deadline).await
    }
    pub(crate) async fn retention_tick(
        &self,
        budget: OperationsReadBudget,
    ) -> Result<super::retention::RetentionTickReceipt, OperationsRepositoryError> {
        let Ok(state) = self.state.try_lock() else {
            return Ok(super::retention::RetentionTickReceipt {
                delayed: true,
                ..Default::default()
            });
        };
        if state
            .last_budget
            .as_ref()
            .is_some_and(OperationsReadBudget::has_active_reads)
        {
            return Ok(super::retention::RetentionTickReceipt {
                delayed: true,
                ..Default::default()
            });
        }
        self.retention
            .tick(
                &self.database,
                budget,
                chrono::Utc::now().timestamp_millis(),
            )
            .await
    }
    /// The existing evaluation owner publishes a bounded queue observation.
    /// Scrapes never call this method or open database work.
    pub(crate) async fn publish_queue_metrics(&self) {
        let Some(metrics) = self.control.metrics() else {
            return;
        };
        if !metrics.enabled_for_operations() {
            return;
        }
        if self.control.is_stopped() || self.retention.has_pending_backend().await {
            metrics.observe_operations_queue(None, chrono::Utc::now().timestamp_millis());
            return;
        }
        let Ok(state) = self.state.try_lock() else {
            return;
        };
        if state
            .last_budget
            .as_ref()
            .is_some_and(OperationsReadBudget::has_active_reads)
        {
            metrics.observe_operations_queue(None, chrono::Utc::now().timestamp_millis());
            return;
        }
        // Consume the remaining evaluation deadline; metrics never allocate an
        // additional background read budget or overlap an unfinished backend.
        let Some(budget) = state.last_budget.clone() else {
            return;
        };
        if budget.expired() {
            metrics.observe_operations_queue(None, chrono::Utc::now().timestamp_millis());
            return;
        }
        let result =
            OperationsRepository::queue_observation_with_budget(&self.database, budget).await;
        metrics.observe_operations_queue(result.ok(), chrono::Utc::now().timestamp_millis());
    }
    pub(crate) async fn tick(
        &self,
        app: &AppState,
    ) -> Result<EventsTickReceipt, OperationsEventsError> {
        self.tick_with_budget(
            app,
            OperationsReadBudget::default().with_stop_flag(self.control.stop_flag()),
        )
        .await
    }
    pub(crate) async fn tick_with_budget(
        &self,
        app: &AppState,
        budget: OperationsReadBudget,
    ) -> Result<EventsTickReceipt, OperationsEventsError> {
        if budget.expired()
            || self.control.is_stopped()
            || self.retention.has_pending_backend().await
        {
            return Ok(EventsTickReceipt {
                delayed: true,
                ..Default::default()
            });
        }
        let Ok(mut state) = self.state.try_lock() else {
            return Ok(EventsTickReceipt {
                delayed: true,
                ..Default::default()
            });
        };
        if state
            .last_budget
            .as_ref()
            .is_some_and(OperationsReadBudget::has_active_reads)
        {
            return Ok(EventsTickReceipt {
                delayed: true,
                ..Default::default()
            });
        }
        state.last_budget = Some(budget.clone());
        let page = OperationsRepository::active_page_with_budget(
            &self.database,
            state.active_cursor,
            budget.clone(),
        )
        .await
        .map_err(|_| OperationsEventsError::StorageUnavailable)?;
        let next_cursor = if page.len() == SOURCE_PAGE_LIMIT {
            page.last().map(|h| h.stored.event.id().get()).unwrap_or(0)
        } else {
            0
        };
        let retained: Vec<_> = page.iter().map(|h| h.stored.event.key()).collect();
        let batch = app
            .operations_evaluation()
            .tick_with_budget(app, &retained, budget)
            .await
            .map_err(|e| match e {
                EvaluationError::Domain(_) => OperationsEventsError::InvalidInput,
                _ => OperationsEventsError::StorageUnavailable,
            })?;
        if batch.retained_consumed {
            state.active_cursor = next_cursor;
        }
        self.consume_owned(&mut state, batch, page).await
    }
    async fn consume_owned(
        &self,
        state: &mut EventsState,
        batch: EvaluationBatch,
        retained: Vec<OperationsEventHead>,
    ) -> Result<EventsTickReceipt, OperationsEventsError> {
        let mut receipt = EventsTickReceipt {
            delayed: batch.delayed,
            ..Default::default()
        };
        if !batch.due {
            return Ok(receipt);
        }
        let Some(revision) = batch.revision else {
            receipt.delayed = true;
            return Ok(receipt);
        };
        if batch.reset_holds {
            state.holds.clear();
        }
        // Recheck current configuration; a failed close remains discoverable in
        // the next bounded ACTIVE page instead of becoming a lost action.
        let settings = OperationsEvidenceRepository::settings_with_budget(
            &self.database,
            batch.budget.clone(),
        )
        .await
        .map_err(|_| OperationsEventsError::StorageUnavailable)?;
        if settings.revision != revision {
            state.holds.clear();
            receipt.delayed = true;
            return Ok(receipt);
        }
        let mut close = batch.closed_by_configuration;
        for head in retained {
            let key = head.stored.event.key();
            if !effective_enabled(&settings, key)? && !close.contains(&key) {
                close.push(key);
            }
        }
        for key in close.into_iter().take(SOURCE_PAGE_LIMIT) {
            if batch.budget.expired() {
                receipt.delayed = true;
                return Ok(receipt);
            }
            if let Some(head) = OperationsRepository::active_event_with_budget(
                &self.database,
                key,
                batch.budget.clone(),
            )
            .await?
            {
                let mut event = head.stored.event;
                event.close_by_configuration(batch.evaluated_at_ms)?;
                OperationsRepository::apply_event_with_notification_budget(
                    &self.database,
                    event,
                    Some(head.stored.row_revision),
                    revision,
                    None,
                    batch.evaluated_at_ms,
                    batch.budget.clone(),
                )
                .await?;
                receipt.closed_by_configuration += 1;
            }
            state.holds.remove(&key);
        }
        for rule in batch.rules.into_iter().take(SOURCE_PAGE_LIMIT) {
            if batch.budget.expired() {
                receipt.delayed = true;
                break;
            }
            let key = rule.config.key();
            if let Some(metrics) = self.control.metrics() {
                metrics.observe_operations_rule(key.rule, rule.evaluation);
            }
            if !effective_enabled(&settings, key)? {
                continue;
            }
            let head = OperationsRepository::active_event_with_budget(
                &self.database,
                key,
                batch.budget.clone(),
            )
            .await?;
            let entry = state.entry(key, batch.evaluated_at_ms);
            let (event, expected, phase) = if let Some(head) = head {
                let mut event = head.stored.event;
                if entry.active_id != Some(event.id()) {
                    event.after_restart();
                }
                let transition =
                    event.observe(rule.evaluation, Some(rule.evidence), batch.evaluated_at_ms)?;
                let phase = if transition == RuleTransition::Recover {
                    Some(NotificationPhase::Recovery)
                } else if rule.evaluation.observation == ObservationState::Fresh
                    && rule.evaluation.verdict == RuleVerdict::Fault
                    && batch.evaluated_at_ms.saturating_sub(
                        head.last_notification_at_ms
                            .unwrap_or(event.occurred_at_ms()),
                    ) >= rule.config.repeat_interval_ms
                {
                    Some(NotificationPhase::Repeat)
                } else {
                    None
                };
                (event, Some(head.stored.row_revision), phase)
            } else {
                entry.active_id = None;
                if entry
                    .tracker
                    .advance(rule.evaluation, false, batch.evaluated_at_ms)?
                    != RuleTransition::Activate
                {
                    receipt.evaluated += 1;
                    continue;
                }
                let event = OperationsEvent::active(
                    EventId::new(self.database.id_generator().generate_id())?,
                    key,
                    rule.evidence,
                    rule.evaluation.permanent_gap,
                    batch.evaluated_at_ms,
                )?;
                (event, None, Some(NotificationPhase::First))
            };
            let id = event.id();
            let lifecycle = event.lifecycle();
            match OperationsRepository::apply_event_with_notification_budget(
                &self.database,
                event,
                expected,
                revision,
                phase,
                batch.evaluated_at_ms,
                batch.budget.clone(),
            )
            .await
            {
                Ok(saved) => {
                    if let Some(metrics) = self.control.metrics() {
                        for (_, admission) in &saved.admissions {
                            metrics.observe_operations_admission(admission);
                        }
                    }
                    entry.active_id = (lifecycle == EventLifecycle::Active).then_some(id);
                    if lifecycle != EventLifecycle::Active {
                        entry.tracker = RuleTracker::default();
                    }
                    receipt.activated += usize::from(expected.is_none());
                    receipt.recovered += usize::from(lifecycle == EventLifecycle::Recovered);
                    receipt.evaluated += 1;
                }
                Err(OperationsRepositoryError::Conflict) => {
                    state.holds.remove(&key);
                    receipt.delayed = true;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(receipt)
    }
    pub(crate) async fn command(
        &self,
        actor: &VerifiedOperationActor,
        command: EventCommand,
    ) -> Result<EventCommandReceipt, OperationsEventsError> {
        if actor.permission() != UserOperation::OperationsEventManage
            || !actor
                .actor()
                .role()
                .allows(UserOperation::OperationsEventManage)
        {
            return Err(OperationsEventsError::Forbidden);
        }
        let permit = self
            .control
            .admit_command()
            .ok_or(OperationsEventsError::StorageUnavailable)?;
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        crate::service::admin::await_cancellation_safe(async move {
            let _permit = permit;
            let (id, _, kind) = command.identity();
            let result = service
                .command_owned(&actor, command, chrono::Utc::now().timestamp_millis())
                .await;
            let category = match &result {
                Err(OperationsEventsError::Conflict) => Some(OperationResult::Conflict),
                Err(OperationsEventsError::NotFound) => Some(OperationResult::NotFound),
                Err(OperationsEventsError::InvalidInput) => Some(OperationResult::InvalidInput),
                Err(OperationsEventsError::StorageUnavailable) => {
                    Some(OperationResult::StorageUnavailable)
                }
                _ => None,
            };
            if let Some(category) = category {
                service
                    .audit
                    .record_command_failure(
                        &actor,
                        kind,
                        Some(id.get()),
                        OperationPhase::Failed,
                        category,
                    )
                    .await;
            }
            result
        })
        .await
        .map_err(|_| OperationsEventsError::Internal)?
    }
    async fn command_owned(
        &self,
        actor: &VerifiedOperationActor,
        command: EventCommand,
        now: i64,
    ) -> Result<EventCommandReceipt, OperationsEventsError> {
        let (id, expected, kind) = command.identity();
        if expected <= 0 {
            return Err(OperationsEventsError::InvalidInput);
        }
        // These are reads, so their timeout does not imply an unknown write.
        let head = OperationsRepository::event_head(&self.database, id)
            .await
            .map_err(|e| match e {
                OperationsRepositoryError::NotFound => OperationsEventsError::NotFound,
                _ => OperationsEventsError::StorageUnavailable,
            })?;
        if head.stored.row_revision != expected {
            return Err(OperationsEventsError::Conflict);
        }
        let mut event = head.stored.event;
        let summary = match command {
            EventCommand::Silence {
                until_ms, reason, ..
            } => {
                event.silence(now, until_ms, reason)?;
                AuditSummary::Event {
                    silence_until: Some(until_ms),
                    reason: Some(reason),
                }
            }
            EventCommand::Unsilence { .. } => {
                if event.lifecycle() != EventLifecycle::Active || now < event.last_seen_ms() {
                    return Err(OperationsEventsError::InvalidInput);
                }
                event.unsilence();
                AuditSummary::Event {
                    silence_until: None,
                    reason: None,
                }
            }
            EventCommand::Resend { reason, .. } => AuditSummary::Event {
                silence_until: None,
                reason: Some(reason),
            },
        };
        let next = expected
            .checked_add(1)
            .ok_or(OperationsEventsError::InvalidInput)?;
        let audit = DatabaseMutationAudit::new(
            self.audit
                .prepare(
                    actor,
                    kind,
                    OperationTarget::OperationsEvent { id: id.get() },
                    summary,
                    Some(next),
                    OperationLinks::default(),
                )
                .map_err(|_| OperationsEventsError::StorageUnavailable)?,
        )
        .map_err(|_| OperationsEventsError::StorageUnavailable)?;
        if kind == OperationKind::OperationsEventResend {
            let settings = OperationsRepository::settings(&self.database)
                .await
                .map_err(|_| OperationsEventsError::StorageUnavailable)?;
            let saved = OperationsRepository::resend_event(
                &self.database,
                id,
                expected,
                settings.settings.revision,
                audit,
                now,
            )
            .await?;
            if let Some(metrics) = self.control.metrics() {
                for (_, admission) in &saved.admissions {
                    metrics.observe_operations_admission(admission);
                }
            }
            Ok(EventCommandReceipt {
                event: saved.stored.event,
                row_revision: saved.stored.row_revision,
                sequence: saved.sequence,
                admissions: saved.admissions,
            })
        } else {
            let saved = OperationsRepository::apply_event(
                &self.database,
                event,
                Some(expected),
                vec![],
                Some(audit),
                now,
            )
            .await?;
            Ok(EventCommandReceipt {
                event: saved.event,
                row_revision: saved.row_revision,
                sequence: None,
                admissions: vec![],
            })
        }
    }
}

#[cfg(test)]
mod tests;
