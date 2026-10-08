use serde::{Deserialize, Serialize};

use crate::request_evidence::RequestRecordId;

use super::{
    EVALUATION_INTERVAL_MS, EVENT_RETENTION_MS, EventId, EventKey, EventVersion,
    MAX_SAMPLE_REQUESTS, MAX_SILENCE_MS, ObservationState, OperationsError, RuleEvaluation,
    RuleVerdict, checked_time,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EventLifecycle {
    Active,
    Recovered,
    ClosedByConfiguration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationsReason {
    Investigation,
    PlannedMaintenance,
    ReceiverRepair,
}

/// Manager commands identify existing events only. Current settings select
/// every destination; there is no URL, mailbox, body or silence-bypass field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventResendCommand {
    pub event_id: EventId,
    pub reason: OperationsReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventSilence {
    pub until_ms: i64,
    pub reason: OperationsReason,
}
impl EventSilence {
    pub fn new(
        now_ms: i64,
        until_ms: i64,
        reason: OperationsReason,
    ) -> Result<Self, OperationsError> {
        checked_time(now_ms)?;
        if until_ms <= now_ms || until_ms - now_ms > MAX_SILENCE_MS {
            return Err(OperationsError::InvalidTime);
        }
        Ok(Self { until_ms, reason })
    }
    pub const fn active(self, now_ms: i64) -> bool {
        now_ms < self.until_ms
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventEvidence {
    pub affected_count: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub sample_requests: Vec<RequestRecordId>,
}
impl EventEvidence {
    pub fn validate(&self, now_ms: i64) -> Result<(), OperationsError> {
        checked_time(now_ms)?;
        if self.window_start_ms < 0
            || self.window_end_ms < self.window_start_ms
            || self.window_end_ms > now_ms
            || self.sample_requests.len() > MAX_SAMPLE_REQUESTS
            || self.sample_requests.iter().enumerate().any(|(index, id)| {
                RequestRecordId::parse(id.as_str()).is_err()
                    || self.sample_requests[..index].contains(id)
            })
        {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleTransition {
    Activate,
    Recover,
    None,
}

/// Holds are reset on unknown observations, evaluation gaps and process restart.
/// Restoring an ACTIVE event must not restore elapsed wall time as healthy work.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleTracker {
    fault_since_ms: Option<i64>,
    healthy_since_ms: Option<i64>,
    last_evaluation_ms: Option<i64>,
    permanent_gap: bool,
}
impl RuleTracker {
    pub fn after_restart(&mut self) {
        self.fault_since_ms = None;
        self.healthy_since_ms = None;
        // Keep monotonic evidence time while discarding elapsed hold credit.
        // Permanent source gaps survive process restart.
    }
    pub fn advance(
        &mut self,
        evaluation: RuleEvaluation,
        active: bool,
        now_ms: i64,
    ) -> Result<RuleTransition, OperationsError> {
        checked_time(now_ms)?;
        if self.last_evaluation_ms.is_some_and(|last| now_ms < last)
            || !(0..=MAX_SILENCE_MS).contains(&evaluation.trigger_hold_ms)
            || !(0..=MAX_SILENCE_MS).contains(&evaluation.recovery_hold_ms)
        {
            return Err(OperationsError::InvalidTime);
        }
        if self
            .last_evaluation_ms
            .is_some_and(|last| now_ms - last > EVALUATION_INTERVAL_MS * 2)
        {
            self.fault_since_ms = None;
            self.healthy_since_ms = None;
        }
        self.last_evaluation_ms = Some(now_ms);
        self.permanent_gap |= evaluation.permanent_gap;
        if evaluation.observation != ObservationState::Fresh {
            self.fault_since_ms = None;
            self.healthy_since_ms = None;
            return Ok(RuleTransition::None);
        }
        match evaluation.verdict {
            RuleVerdict::Fault => {
                self.healthy_since_ms = None;
                let since = *self.fault_since_ms.get_or_insert(now_ms);
                if !active && now_ms - since >= evaluation.trigger_hold_ms {
                    return Ok(RuleTransition::Activate);
                }
            }
            RuleVerdict::Healthy => {
                self.fault_since_ms = None;
                let since = *self.healthy_since_ms.get_or_insert(now_ms);
                if active && !self.permanent_gap && now_ms - since >= evaluation.recovery_hold_ms {
                    return Ok(RuleTransition::Recover);
                }
            }
            RuleVerdict::Observe => {
                self.fault_since_ms = None;
                self.healthy_since_ms = None;
            }
        }
        Ok(RuleTransition::None)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredEvent")]
pub struct OperationsEvent {
    id: EventId,
    key: EventKey,
    version: EventVersion,
    lifecycle: EventLifecycle,
    observation: ObservationState,
    occurred_at_ms: i64,
    last_seen_ms: i64,
    terminal_at_ms: Option<i64>,
    occurrences: u64,
    evidence: EventEvidence,
    silence: Option<EventSilence>,
    tracker: RuleTracker,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEvent {
    id: EventId,
    key: EventKey,
    version: EventVersion,
    lifecycle: EventLifecycle,
    observation: ObservationState,
    occurred_at_ms: i64,
    last_seen_ms: i64,
    terminal_at_ms: Option<i64>,
    occurrences: u64,
    evidence: EventEvidence,
    silence: Option<EventSilence>,
    tracker: RuleTracker,
}
impl TryFrom<StoredEvent> for OperationsEvent {
    type Error = OperationsError;
    fn try_from(s: StoredEvent) -> Result<Self, Self::Error> {
        s.key.validate()?;
        let latest = s
            .tracker
            .last_evaluation_ms
            .unwrap_or(s.last_seen_ms)
            .max(s.last_seen_ms);
        s.evidence.validate(latest)?;
        if s.occurred_at_ms < 0
            || s.last_seen_ms < s.occurred_at_ms
            || s.occurrences == 0
            || (s.lifecycle == EventLifecycle::Active) != s.terminal_at_ms.is_none()
            || s.terminal_at_ms.is_some_and(|at| at < latest)
            || s.tracker
                .fault_since_ms
                .into_iter()
                .chain(s.tracker.healthy_since_ms)
                .any(|at| at < 0 || at > latest)
            || s.silence
                .is_some_and(|silence| silence.until_ms < s.occurred_at_ms)
            || s.tracker
                .last_evaluation_ms
                .is_some_and(|at| at < s.last_seen_ms)
            || (s.tracker.fault_since_ms.is_some() && s.tracker.healthy_since_ms.is_some())
            || (s.lifecycle == EventLifecycle::Recovered && s.tracker.permanent_gap)
        {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(Self {
            id: s.id,
            key: s.key,
            version: s.version,
            lifecycle: s.lifecycle,
            observation: s.observation,
            occurred_at_ms: s.occurred_at_ms,
            last_seen_ms: s.last_seen_ms,
            terminal_at_ms: s.terminal_at_ms,
            occurrences: s.occurrences,
            evidence: s.evidence,
            silence: s.silence,
            tracker: s.tracker,
        })
    }
}
impl OperationsEvent {
    /// Called only after the rule tracker admits the initial activation.
    pub fn active(
        id: EventId,
        key: EventKey,
        evidence: EventEvidence,
        permanent_gap: bool,
        now_ms: i64,
    ) -> Result<Self, OperationsError> {
        key.validate()?;
        evidence.validate(now_ms)?;
        Ok(Self {
            id,
            key,
            version: EventVersion(1),
            lifecycle: EventLifecycle::Active,
            observation: ObservationState::Fresh,
            occurred_at_ms: now_ms,
            last_seen_ms: now_ms,
            terminal_at_ms: None,
            occurrences: 1,
            evidence,
            silence: None,
            tracker: RuleTracker {
                permanent_gap,
                ..RuleTracker::default()
            },
        })
    }
    pub const fn id(&self) -> EventId {
        self.id
    }
    pub const fn key(&self) -> EventKey {
        self.key
    }
    pub const fn version(&self) -> EventVersion {
        self.version
    }
    pub const fn lifecycle(&self) -> EventLifecycle {
        self.lifecycle
    }
    pub const fn observation(&self) -> ObservationState {
        self.observation
    }
    pub const fn occurrences(&self) -> u64 {
        self.occurrences
    }
    pub const fn last_seen_ms(&self) -> i64 {
        self.last_seen_ms
    }
    pub const fn occurred_at_ms(&self) -> i64 {
        self.occurred_at_ms
    }
    pub const fn terminal_at_ms(&self) -> Option<i64> {
        self.terminal_at_ms
    }
    pub fn evidence(&self) -> &EventEvidence {
        &self.evidence
    }
    pub fn is_silenced(&self, now_ms: i64) -> bool {
        self.silence.is_some_and(|s| s.active(now_ms))
    }
    pub const fn silence_state(&self) -> Option<EventSilence> {
        self.silence
    }
    pub fn after_restart(&mut self) {
        self.tracker.after_restart();
        self.observation = ObservationState::Unavailable;
    }
    pub fn silence(
        &mut self,
        now_ms: i64,
        until_ms: i64,
        reason: OperationsReason,
    ) -> Result<(), OperationsError> {
        if self.lifecycle != EventLifecycle::Active
            || now_ms < self.last_seen_ms
            || self
                .tracker
                .last_evaluation_ms
                .is_some_and(|last| now_ms < last)
        {
            return Err(OperationsError::InvalidTransition);
        }
        let silence = EventSilence::new(now_ms, until_ms, reason)?;
        self.silence = Some(silence);
        Ok(())
    }
    pub fn unsilence(&mut self) {
        self.silence = None;
    }
    pub fn close_by_configuration(&mut self, now_ms: i64) -> Result<(), OperationsError> {
        checked_time(now_ms)?;
        if self.lifecycle != EventLifecycle::Active || now_ms < self.last_seen_ms {
            return Err(OperationsError::InvalidTransition);
        }
        if self
            .tracker
            .last_evaluation_ms
            .is_some_and(|last| now_ms < last)
        {
            return Err(OperationsError::InvalidTime);
        }
        let next = self.version.next()?;
        self.lifecycle = EventLifecycle::ClosedByConfiguration;
        self.terminal_at_ms = Some(now_ms);
        self.version = next;
        self.tracker.after_restart();
        Ok(())
    }
    pub fn observe(
        &mut self,
        evaluation: RuleEvaluation,
        evidence: Option<EventEvidence>,
        now_ms: i64,
    ) -> Result<RuleTransition, OperationsError> {
        if self.lifecycle != EventLifecycle::Active || now_ms < self.last_seen_ms {
            return Err(OperationsError::InvalidTransition);
        }
        if let Some(evidence) = &evidence {
            evidence.validate(now_ms)?;
        }
        if evaluation.observation == ObservationState::Fresh && evidence.is_none() {
            return Err(OperationsError::InvalidParameters);
        }
        let mut next = self.clone();
        let transition = next.tracker.advance(evaluation, true, now_ms)?;
        next.observation = evaluation.observation;
        if evaluation.observation == ObservationState::Fresh {
            next.evidence = evidence.unwrap();
            if evaluation.verdict == RuleVerdict::Fault {
                next.occurrences = next
                    .occurrences
                    .checked_add(1)
                    .ok_or(OperationsError::Overflow)?;
                next.last_seen_ms = now_ms;
            }
        }
        if transition == RuleTransition::Recover {
            next.lifecycle = EventLifecycle::Recovered;
            next.terminal_at_ms = Some(now_ms);
            next.version = next.version.next()?;
        }
        *self = next;
        Ok(transition)
    }
    pub fn retention_due(&self, now_ms: i64, unfinished_children: bool) -> bool {
        !unfinished_children
            && self
                .terminal_at_ms
                .is_some_and(|at| now_ms >= at && now_ms - at >= EVENT_RETENTION_MS)
    }
    pub fn console_path(&self) -> String {
        format!("/app/operations/events/{}", self.id.get())
    }
}
