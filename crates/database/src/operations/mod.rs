//! Durable operations state and notification outbox. All mutations use the
//! existing FULL/durable runtime transaction; network I/O is owned elsewhere.
mod budget;
mod quality;
mod repository;
mod scanning;
mod secrets;
mod source;

pub use budget::OperationsReadBudget;
pub use quality::*;
pub use repository::*;
pub use scanning::*;
pub use secrets::{NotificationSecretField, NotificationSecrets};
pub use source::*;

use cyder_domain::operations::*;
use thiserror::Error;

use crate::{error::PersistenceError, operation_audit::OperationAuditRepositoryError};

#[derive(Debug, Error)]
pub enum OperationsRepositoryError {
    #[error("operations row revision changed")]
    Conflict,
    #[error("operations record was not found")]
    NotFound,
    #[error("notification attempt no longer owns its lease")]
    StaleLease,
    #[error("stored operations data violates its contract")]
    InvalidStored,
    #[error(transparent)]
    Domain(#[from] OperationsError),
    #[error(transparent)]
    Audit(#[from] OperationAuditRepositoryError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}
impl From<diesel::result::Error> for OperationsRepositoryError {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}
pub(super) type Result<T> = std::result::Result<T, OperationsRepositoryError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredNotificationSettings {
    pub settings: NotificationSettings,
    pub secrets: NotificationSecrets,
    pub updated_at_ms: i64,
}
impl StoredNotificationSettings {
    pub fn validate(&self) -> Result<()> {
        self.settings.validate()?;
        self.secrets.validate()?;
        if self.updated_at_ms < 0
            || self.settings.webhook.endpoint_configured != self.secrets.webhook_url.is_some()
            || self.settings.webhook.signing_key_configured
                != self.secrets.webhook_signing_key.is_some()
            || self.settings.smtp.as_ref().is_some_and(|s| {
                s.username_configured != self.secrets.smtp_username.is_some()
                    || s.password_configured != self.secrets.smtp_password.is_some()
            })
            || (self.settings.smtp.is_none()
                && (self.secrets.smtp_username.is_some() || self.secrets.smtp_password.is_some()))
        {
            return Err(OperationsRepositoryError::InvalidStored);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredOperationsEvent {
    pub event: OperationsEvent,
    pub row_revision: i64,
}
#[derive(Clone, Debug)]
pub struct OperationsEventHead {
    pub stored: StoredOperationsEvent,
    pub next_notification_sequence: NotificationSequence,
    pub last_notification_at_ms: Option<i64>,
}
#[derive(Clone, Debug)]
pub struct OperationsEventWriteReceipt {
    pub stored: StoredOperationsEvent,
    pub sequence: Option<NotificationSequence>,
    pub admissions: Vec<(NotificationId, AdmissionDecision)>,
}
#[derive(Clone, Debug)]
pub struct NotificationRequest {
    pub id: NotificationId,
    pub key: NotificationDedupKey,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum AdmissionDecision {
    Queued,
    Suppressed(SuppressionReason),
    AlreadyRecorded,
}
#[derive(Clone, Debug)]
pub struct NotificationClaim {
    /// Frozen in the same transaction that admits the network attempt.
    pub event: Option<OperationsEvent>,
    pub job: DeliveryJob,
    pub attempt_id: AttemptId,
    pub settings: StoredNotificationSettings,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NotificationQueueState {
    pub pending: i64,
    pub dispatching: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationQueueObservation {
    pub queue: NotificationQueueState,
    pub oldest_pending_created_at_ms: Option<i64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanupResult {
    pub attempt_details: usize,
    pub terminal_jobs: usize,
    pub terminal_events: usize,
    /// Includes stage/admission rows and rows removed by a known cascade.
    pub deleted_rows: usize,
    /// Last processed key in this committed batch; diagnostics, not an offset.
    pub last_cursor: Option<CleanupCursor>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupLayer {
    Attempt,
    Delivery,
    Admission,
    Event,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanupCursor {
    pub layer: CleanupLayer,
    /// Terminal time, or decision time for an admission without a job.
    pub terminal_at_ms: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredNotificationAttempt {
    pub id: AttemptId,
    pub notification_id: NotificationId,
    pub attempt_number: u8,
    pub started_at_ms: i64,
    pub finished_at_ms: Option<i64>,
    pub result: Option<DeliveryResult>,
}
