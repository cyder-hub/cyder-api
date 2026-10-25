//! Read-only decoder retained for frozen Source28/29 migration fixture checks.
//! No evaluation, configuration, admission, dispatch, retry or persistence API.
use serde::{Deserialize, Serialize};
use thiserror::Error;
const MAX_ATTEMPTS: u8 = 5;
const NOTIFICATION_LIFETIME_MS: i64 = 86_400_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum OperationsError {
    #[error("historical notification identity is invalid")]
    InvalidIdentity,
    #[error("historical notification parameters are invalid")]
    InvalidParameters,
    #[error("historical notification destination is invalid")]
    InvalidDestination,
}
macro_rules! identity {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(i64);
        impl $name {
            pub fn new(value: i64) -> Result<Self, OperationsError> {
                (value > 0)
                    .then_some(Self(value))
                    .ok_or(OperationsError::InvalidIdentity)
            }
            pub const fn get(self) -> i64 {
                self.0
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                use serde::de::Error;
                Self::new(i64::deserialize(d)?).map_err(D::Error::custom)
            }
        }
    };
}
identity!(EventId);
identity!(NotificationId);
identity!(AttemptId);
identity!(SettingsRevision);
identity!(EventVersion);
identity!(NotificationSequence);
/// No display names, groups, lists or header syntax. SMTP transport performs
/// its own parser check too; this type accepts a bounded ASCII addr-spec subset.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct OperationsMailbox(String);

impl OperationsMailbox {
    pub fn parse(value: &str) -> Result<Self, OperationsError> {
        let (local, domain) = value
            .split_once('@')
            .ok_or(OperationsError::InvalidDestination)?;
        let local_valid = !local.is_empty()
            && local.len() <= 64
            && !local.starts_with('.')
            && !local.ends_with('.')
            && !local.contains("..")
            && local
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b));
        let domain_valid = !domain.is_empty()
            && domain.len() <= 253
            && domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if value.len() > 254 || !local_valid || !domain_valid {
            return Err(OperationsError::InvalidDestination);
        }
        // Domain names are case insensitive; local parts retain their identity.
        Ok(Self(format!("{local}@{}", domain.to_ascii_lowercase())))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for OperationsMailbox {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        Self::parse(&String::deserialize(d)?).map_err(D::Error::custom)
    }
}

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
    pub const fn id(&self) -> NotificationId {
        self.id
    }
    pub fn key(&self) -> &NotificationDedupKey {
        &self.key
    }
}
