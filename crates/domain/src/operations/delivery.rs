use super::NotificationSequence;
use serde::{Deserialize, Serialize};

use super::{
    AttemptId, EventId, EventLifecycle, EventVersion, MAX_ATTEMPTS, NOTIFICATION_LIFETIME_MS,
    NotificationId, OperationsError, OperationsMailbox, PENDING_NOTIFICATION_LIMIT,
    SettingsRevision, checked_time,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotificationPhase {
    First,
    Repeat,
    Recovery,
    Resend,
    Test,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum NotificationDestination {
    Webhook {},
    Smtp { recipient: OperationsMailbox },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum NotificationSubject {
    Event { id: EventId, version: EventVersion },
    Test {},
}

/// One logical notification per destination; revision prevents retargeting.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationDedupKey {
    pub subject: NotificationSubject,
    pub phase: NotificationPhase,
    pub destination: NotificationDestination,
    pub settings_revision: SettingsRevision,
    /// First/recovery use 1. Later reminders have a durable monotonic sequence
    /// so retry dedup does not suppress all future repeats and resends.
    pub sequence: NotificationSequence,
}
impl NotificationDedupKey {
    pub fn validate(&self) -> Result<(), OperationsError> {
        if matches!(
            self.phase,
            NotificationPhase::First | NotificationPhase::Recovery
        ) && self.sequence.get() != 1
        {
            return Err(OperationsError::InvalidParameters);
        }
        if matches!(self.subject, NotificationSubject::Test {})
            != (self.phase == NotificationPhase::Test)
        {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SuppressionReason {
    Silenced,
    Unconfigured,
    Disabled,
    Backpressure,
    RecursiveDeliveryFailure,
}
pub fn notification_admission(
    configured: bool,
    enabled: bool,
    silenced: bool,
    pending: usize,
    permits_notification: bool,
) -> Result<(), SuppressionReason> {
    if !permits_notification {
        return Err(SuppressionReason::RecursiveDeliveryFailure);
    }
    if !configured {
        return Err(SuppressionReason::Unconfigured);
    }
    if !enabled {
        return Err(SuppressionReason::Disabled);
    }
    if silenced {
        return Err(SuppressionReason::Silenced);
    }
    if pending >= PENDING_NOTIFICATION_LIMIT {
        return Err(SuppressionReason::Backpressure);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryState {
    Pending,
    Dispatching,
    RetryPending,
    Accepted,
    Failed,
    Expired,
    Superseded,
    Cancelled,
}
impl DeliveryState {
    pub const fn terminal(self) -> bool {
        matches!(
            self,
            Self::Accepted | Self::Failed | Self::Expired | Self::Superseded | Self::Cancelled
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryOutcome {
    Accepted,
    Retryable,
    PermanentFailure,
    Unknown,
}
impl DeliveryOutcome {
    pub fn webhook_status(status: u16) -> Result<Self, OperationsError> {
        Ok(match status {
            200..=299 => Self::Accepted,
            408 | 429 | 500..=599 => Self::Retryable,
            300..=499 => Self::PermanentFailure,
            _ => return Err(OperationsError::InvalidParameters),
        })
    }
    pub fn smtp_status(status: u16) -> Result<Self, OperationsError> {
        Ok(match status {
            200..=299 => Self::Accepted,
            400..=499 => Self::Retryable,
            500..=599 => Self::PermanentFailure,
            _ => return Err(OperationsError::InvalidParameters),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DispatchContext {
    pub settings_revision: SettingsRevision,
    pub channel_enabled: bool,
    pub event: Option<(EventVersion, EventLifecycle)>,
    pub silenced: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchDecision {
    Started,
    Paused,
    NotDue,
    Terminal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredJob")]
pub struct DeliveryJob {
    id: NotificationId,
    key: NotificationDedupKey,
    state: DeliveryState,
    created_at_ms: i64,
    expires_at_ms: i64,
    next_attempt_ms: i64,
    attempt_ids: Vec<AttemptId>,
    current_attempt: Option<AttemptId>,
    last_outcome: Option<DeliveryOutcome>,
    last_attempt_ms: Option<i64>,
    terminal_at_ms: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredJob {
    id: NotificationId,
    key: NotificationDedupKey,
    state: DeliveryState,
    created_at_ms: i64,
    expires_at_ms: i64,
    next_attempt_ms: i64,
    attempt_ids: Vec<AttemptId>,
    current_attempt: Option<AttemptId>,
    last_outcome: Option<DeliveryOutcome>,
    last_attempt_ms: Option<i64>,
    terminal_at_ms: Option<i64>,
}
impl TryFrom<StoredJob> for DeliveryJob {
    type Error = OperationsError;
    fn try_from(s: StoredJob) -> Result<Self, Self::Error> {
        s.key.validate()?;
        if s.created_at_ms < 0
            || s.created_at_ms.checked_add(NOTIFICATION_LIFETIME_MS) != Some(s.expires_at_ms)
            || s.next_attempt_ms < s.created_at_ms
            || s.next_attempt_ms > s.expires_at_ms
            || s.attempt_ids.len() > usize::from(MAX_ATTEMPTS)
            || s.attempt_ids
                .iter()
                .enumerate()
                .any(|(i, id)| s.attempt_ids[..i].contains(id))
            || (s.state == DeliveryState::Dispatching) != s.current_attempt.is_some()
            || s.current_attempt
                .is_some_and(|id| Some(&id) != s.attempt_ids.last())
            || (s.state.terminal() != s.terminal_at_ms.is_some())
            || s.last_attempt_ms.is_some_and(|at| at < s.created_at_ms)
            || s.terminal_at_ms.is_some_and(|at| {
                at < s.created_at_ms || s.last_attempt_ms.is_some_and(|started| at < started)
            })
            || s.attempt_ids.is_empty() != s.last_attempt_ms.is_none()
            || (s.state == DeliveryState::Pending && !s.attempt_ids.is_empty())
            || (s.state == DeliveryState::RetryPending
                && (s.attempt_ids.is_empty()
                    || !matches!(
                        s.last_outcome,
                        Some(DeliveryOutcome::Retryable | DeliveryOutcome::Unknown)
                    )))
            || (s.state == DeliveryState::Accepted
                && (s.attempt_ids.is_empty() || s.last_outcome != Some(DeliveryOutcome::Accepted)))
        {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(Self {
            id: s.id,
            key: s.key,
            state: s.state,
            created_at_ms: s.created_at_ms,
            expires_at_ms: s.expires_at_ms,
            next_attempt_ms: s.next_attempt_ms,
            attempt_ids: s.attempt_ids,
            current_attempt: s.current_attempt,
            last_outcome: s.last_outcome,
            last_attempt_ms: s.last_attempt_ms,
            terminal_at_ms: s.terminal_at_ms,
        })
    }
}
impl DeliveryJob {
    pub fn new(
        id: NotificationId,
        key: NotificationDedupKey,
        now_ms: i64,
    ) -> Result<Self, OperationsError> {
        checked_time(now_ms)?;
        key.validate()?;
        Ok(Self {
            id,
            key,
            state: DeliveryState::Pending,
            created_at_ms: now_ms,
            expires_at_ms: now_ms
                .checked_add(NOTIFICATION_LIFETIME_MS)
                .ok_or(OperationsError::Overflow)?,
            next_attempt_ms: now_ms,
            attempt_ids: Vec::new(),
            current_attempt: None,
            last_outcome: None,
            last_attempt_ms: None,
            terminal_at_ms: None,
        })
    }
    pub const fn id(&self) -> NotificationId {
        self.id
    }
    pub fn key(&self) -> &NotificationDedupKey {
        &self.key
    }
    pub const fn state(&self) -> DeliveryState {
        self.state
    }
    pub const fn created_at_ms(&self) -> i64 {
        self.created_at_ms
    }
    pub const fn expires_at_ms(&self) -> i64 {
        self.expires_at_ms
    }
    pub const fn terminal_at_ms(&self) -> Option<i64> {
        self.terminal_at_ms
    }
    /// Only unsent work can be superseded/cancelled. Accepted I/O preserves its
    /// actual outcome even if its configuration or event later changes.
    pub fn cancel_unsent(
        &mut self,
        state: DeliveryState,
        now_ms: i64,
    ) -> Result<(), OperationsError> {
        checked_time(now_ms)?;
        if self.state == DeliveryState::Dispatching
            || self.state.terminal()
            || !matches!(
                state,
                DeliveryState::Superseded | DeliveryState::Cancelled | DeliveryState::Expired
            )
            || now_ms < self.created_at_ms
            || self.last_attempt_ms.is_some_and(|at| now_ms < at)
        {
            return Err(OperationsError::InvalidTransition);
        }
        self.terminal(state, now_ms);
        Ok(())
    }
    pub fn attempt_count(&self) -> u8 {
        self.attempt_ids.len() as u8
    }
    pub const fn next_attempt_ms(&self) -> i64 {
        self.next_attempt_ms
    }
    pub const fn last_outcome(&self) -> Option<DeliveryOutcome> {
        self.last_outcome
    }
    pub const fn current_attempt(&self) -> Option<AttemptId> {
        self.current_attempt
    }
    pub fn attempt_deadline_ms(&self) -> Option<i64> {
        self.current_attempt
            .and(self.last_attempt_ms)
            .map(|started| {
                started
                    .saturating_add(super::ATTEMPT_DEADLINE_MS)
                    .min(self.expires_at_ms)
            })
    }
    pub fn message_id(&self) -> String {
        format!("<cyder-notification-{}@cyder.invalid>", self.id.get())
    }
    fn terminal(&mut self, state: DeliveryState, now_ms: i64) {
        self.state = state;
        self.terminal_at_ms = Some(now_ms);
        self.current_attempt = None;
    }
    /// Run against current facts within the short claim transaction. Committing
    /// DISPATCHING admits the I/O; later configuration cannot retract it.
    pub fn begin_attempt(
        &mut self,
        context: DispatchContext,
        attempt_id: AttemptId,
        now_ms: i64,
    ) -> Result<DispatchDecision, OperationsError> {
        checked_time(now_ms)?;
        if now_ms < self.created_at_ms || self.last_attempt_ms.is_some_and(|at| now_ms < at) {
            return Err(OperationsError::InvalidTime);
        }
        if self.state.terminal() {
            return Ok(DispatchDecision::Terminal);
        }
        if self.state == DeliveryState::Dispatching {
            return Err(OperationsError::InvalidTransition);
        }
        if now_ms >= self.expires_at_ms {
            self.terminal(DeliveryState::Expired, now_ms);
            return Ok(DispatchDecision::Terminal);
        }
        if context.settings_revision != self.key.settings_revision {
            self.terminal(DeliveryState::Superseded, now_ms);
            return Ok(DispatchDecision::Terminal);
        }
        let phase_current = match (self.key.subject, context.event) {
            (NotificationSubject::Test {}, None) => true,
            (NotificationSubject::Event { version, .. }, Some((current_version, lifecycle))) => {
                version == current_version
                    && match self.key.phase {
                        NotificationPhase::Recovery => lifecycle == EventLifecycle::Recovered,
                        NotificationPhase::First | NotificationPhase::Repeat => {
                            lifecycle == EventLifecycle::Active
                        }
                        NotificationPhase::Resend => matches!(
                            lifecycle,
                            EventLifecycle::Active | EventLifecycle::Recovered
                        ),
                        NotificationPhase::Test => false,
                    }
            }
            _ => false,
        };
        if !phase_current || !context.channel_enabled {
            self.terminal(DeliveryState::Cancelled, now_ms);
            return Ok(DispatchDecision::Terminal);
        }
        if context.silenced {
            return Ok(DispatchDecision::Paused);
        }
        if now_ms < self.next_attempt_ms {
            return Ok(DispatchDecision::NotDue);
        }
        if self.attempt_count() >= MAX_ATTEMPTS {
            self.terminal(DeliveryState::Failed, now_ms);
            return Ok(DispatchDecision::Terminal);
        }
        if self.attempt_ids.contains(&attempt_id) {
            return Err(OperationsError::InvalidIdentity);
        }
        self.attempt_ids.push(attempt_id);
        self.current_attempt = Some(attempt_id);
        self.last_attempt_ms = Some(now_ms);
        self.state = DeliveryState::Dispatching;
        Ok(DispatchDecision::Started)
    }
    /// Unknown includes timeout/acceptance followed by lost connection. Retries
    /// preserve NotificationId, while every real network attempt has a new ID.
    pub fn finish_attempt(
        &mut self,
        attempt_id: AttemptId,
        outcome: DeliveryOutcome,
        now_ms: i64,
        jitter_ms: i64,
        retry_after_ms: Option<i64>,
    ) -> Result<(), OperationsError> {
        checked_time(now_ms)?;
        if self.state != DeliveryState::Dispatching || self.current_attempt != Some(attempt_id) {
            return Err(OperationsError::InvalidTransition);
        }
        if self.last_attempt_ms.is_some_and(|at| now_ms < at) {
            return Err(OperationsError::InvalidTime);
        }
        let retry_time = if matches!(
            outcome,
            DeliveryOutcome::Retryable | DeliveryOutcome::Unknown
        ) && self.attempt_count() < MAX_ATTEMPTS
            && now_ms < self.expires_at_ms
        {
            let delay =
                [60_000i64, 300_000, 900_000, 3_600_000][usize::from(self.attempt_count() - 1)];
            if !(-delay / 5..=delay / 5).contains(&jitter_ms)
                || retry_after_ms.is_some_and(|v| v < 0)
            {
                return Err(OperationsError::InvalidParameters);
            }
            let delay = (delay + jitter_ms).max(retry_after_ms.unwrap_or(0));
            Some(
                now_ms
                    .checked_add(delay)
                    .unwrap_or(i64::MAX)
                    .min(self.expires_at_ms),
            )
        } else {
            None
        };
        self.last_outcome = Some(outcome);
        self.current_attempt = None;
        match outcome {
            DeliveryOutcome::Accepted => self.terminal(DeliveryState::Accepted, now_ms),
            DeliveryOutcome::PermanentFailure => self.terminal(DeliveryState::Failed, now_ms),
            DeliveryOutcome::Retryable | DeliveryOutcome::Unknown => {
                if let Some(next) = retry_time {
                    self.next_attempt_ms = next;
                    self.state = DeliveryState::RetryPending;
                } else {
                    self.terminal(
                        if now_ms >= self.expires_at_ms {
                            DeliveryState::Expired
                        } else {
                            DeliveryState::Failed
                        },
                        now_ms,
                    );
                }
            }
        }
        Ok(())
    }
    /// Expired lease is an uncertain completed attempt, not a fresh free retry.
    pub fn reclaim_expired_lease(&mut self, now_ms: i64) -> Result<(), OperationsError> {
        let id = self
            .current_attempt
            .ok_or(OperationsError::InvalidTransition)?;
        self.finish_attempt(id, DeliveryOutcome::Unknown, now_ms, 0, None)
    }
    pub fn attempt_retention_due(&self, now_ms: i64) -> bool {
        self.state.terminal()
            && self
                .terminal_at_ms
                .is_some_and(|at| now_ms >= at && now_ms - at >= super::ATTEMPT_RETENTION_MS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryCode {
    OutcomeOnly,
    LeaseExpired,
    Accepted,
    HttpRetryable,
    HttpRejected,
    InvalidClaim,
    SecretUnavailable,
    InvalidPayload,
    PayloadTooLarge,
    Deadline,
    ConnectionUncertain,
    ResponseTooLarge,
    ResponseReadFailed,
    UnsupportedEncoding,
    TransportUnavailable,
    SmtpRetryable,
    SmtpRejected,
    TlsRequired,
    TlsFailed,
    AuthenticationUnavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryResult {
    pub outcome: DeliveryOutcome,
    pub code: DeliveryCode,
    pub http_status: Option<u16>,
    pub smtp_status: Option<u16>,
    pub retry_after_ms: Option<i64>,
}
impl DeliveryResult {
    pub fn failed(code: DeliveryCode) -> Self {
        Self {
            outcome: DeliveryOutcome::PermanentFailure,
            code,
            http_status: None,
            smtp_status: None,
            retry_after_ms: None,
        }
    }
    pub fn uncertain(code: DeliveryCode) -> Self {
        Self {
            outcome: DeliveryOutcome::Unknown,
            code,
            http_status: None,
            smtp_status: None,
            retry_after_ms: None,
        }
    }
}

impl DeliveryResult {
    pub fn outcome_only(outcome: DeliveryOutcome) -> Self {
        Self {
            outcome,
            code: DeliveryCode::OutcomeOnly,
            http_status: None,
            smtp_status: None,
            retry_after_ms: None,
        }
    }
    pub fn validate(&self, destination: &NotificationDestination) -> Result<(), OperationsError> {
        let status_matches = match destination {
            NotificationDestination::Webhook {} => {
                self.smtp_status.is_none()
                    && self
                        .http_status
                        .map(DeliveryOutcome::webhook_status)
                        .transpose()?
                        .is_none_or(|outcome| outcome == self.outcome)
            }
            NotificationDestination::Smtp { .. } => {
                self.http_status.is_none()
                    && self
                        .smtp_status
                        .map(DeliveryOutcome::smtp_status)
                        .transpose()?
                        .is_none_or(|outcome| outcome == self.outcome)
            }
        };
        if !status_matches
            || self.retry_after_ms.is_some_and(|delay| {
                delay < 0
                    || delay > NOTIFICATION_LIFETIME_MS
                    || (self.http_status != Some(429) && self.code != DeliveryCode::OutcomeOnly)
            })
        {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(())
    }
}
