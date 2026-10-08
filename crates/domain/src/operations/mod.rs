//! Fixed gateway operations rules and durable notification contracts.
//! No polling, networking, database access or wall-clock reads live here.

mod delivery;
mod event;
mod rules;
mod settings;

pub use delivery::*;
pub use event::*;
pub use rules::*;
pub use settings::*;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const EVALUATION_INTERVAL_MS: i64 = 30_000;
pub const EVALUATION_BUDGET_MS: i64 = 5_000;
pub const SOURCE_PAGE_LIMIT: usize = 500;
pub const SENDER_LIMIT: usize = 4;
pub const PENDING_NOTIFICATION_LIMIT: usize = 10_000;
pub const MAX_RECIPIENTS: usize = 20;
pub const MAX_SAMPLE_REQUESTS: usize = 3;
pub const MAX_ATTEMPTS: u8 = 5;
pub const NOTIFICATION_LIFETIME_MS: i64 = 86_400_000;
pub const MAX_SILENCE_MS: i64 = 86_400_000;
pub const ATTEMPT_DEADLINE_MS: i64 = 15_000;
pub const PAYLOAD_LIMIT_BYTES: usize = 32 * 1024;
pub const RESPONSE_LIMIT_BYTES: usize = 8 * 1024;
pub const EVENT_RETENTION_MS: i64 = 90 * 86_400_000;
pub const ATTEMPT_RETENTION_MS: i64 = 30 * 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum OperationsError {
    #[error("operations identity or revision is invalid")]
    InvalidIdentity,
    #[error("notification settings revision changed")]
    RevisionConflict,
    #[error("operations parameters are outside their bounded contract")]
    InvalidParameters,
    #[error("operations rule and scope do not match")]
    InvalidScope,
    #[error("notification destination is invalid or duplicated")]
    InvalidDestination,
    #[error("notification settings are incomplete")]
    IncompleteSettings,
    #[error("operations state transition is invalid")]
    InvalidTransition,
    #[error("operations timestamp is invalid or out of order")]
    InvalidTime,
    #[error("operations counter overflow")]
    Overflow,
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

impl SettingsRevision {
    pub fn next(self) -> Result<Self, OperationsError> {
        Self::new(self.0.checked_add(1).ok_or(OperationsError::Overflow)?)
    }
}
impl EventVersion {
    pub fn next(self) -> Result<Self, OperationsError> {
        Self::new(self.0.checked_add(1).ok_or(OperationsError::Overflow)?)
    }
}

fn checked_time(now_ms: i64) -> Result<(), OperationsError> {
    if now_ms < 0 {
        return Err(OperationsError::InvalidTime);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
