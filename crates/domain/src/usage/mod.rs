//! Trusted, price-independent usage facts.
//!
//! The domain keeps applicability, evidence availability, completeness, and
//! finality separate. Provider adapters may observe these types, but wire DTOs,
//! persistence rows, and manager API DTOs are not usage fact source types.

mod fact;
mod meter;
mod observation;
mod profile;

pub use fact::{FrozenUsage, UsageCompleteness, UsageDerivedTotals, UsageFact, UsageFinality};
pub use meter::{
    DETAIL_REGISTRY, RATING_METER_REGISTRY, UsageDetail, UsageDetailMetadata, UsageField,
    UsageFieldSet, UsageMeter, UsageMeterMetadata, UsageProducer, UsageRatingRole, UsageUnit,
};
pub use observation::{
    UsageDetailValues, UsageDomainError, UsageEvidenceSource, UsageIssueReason, UsageMeterValues,
    UsageObservation, UsageObservationIssue, UsageQuantity, UsageValue, checked_difference,
    checked_sum,
};
pub use profile::{UsageBillability, UsageOperation, UsageProducerProfile, UsageProfileError};
