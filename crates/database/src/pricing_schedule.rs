//! Canonical JSON is the sole Current schedule persistence contract.
use crate::error::PersistenceError;
use thiserror::Error;
pub mod current;
#[cfg(any(test, feature = "test-support"))]
pub mod historical;
pub use current::{
    PricingScheduleRepositoryV2 as PricingScheduleRepository, ReferencingRateCardVersion,
};
#[derive(Debug, Error)]
pub enum PricingSchedulePersistenceError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("stored pricing schedule graph or digest is inconsistent")]
    Inconsistent,
    #[error("pricing schedule revision changed before commit")]
    RevisionConflict,
    #[error(
        "pricing schedule version is referenced or its cancellation would leave no effective version"
    )]
    Referenced,
}

impl From<diesel::result::Error> for PricingSchedulePersistenceError {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateCardReferencePhase {
    Current,
    Future,
    Historical,
}
