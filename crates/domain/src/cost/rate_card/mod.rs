//! Closed Rate Card domain shared by persistence, management, cache, and R7.4 rating.
//!
//! This module deliberately has no database, HTTP, cache, or proxy dependencies.

mod currency;
mod lifecycle;
mod types;
mod versioned;

pub use currency::{
    ACTIVE_CURRENCY_CODES, CURRENCY_REGISTRY_PUBLISHED_AT, CURRENCY_REGISTRY_SNAPSHOT_AT,
    CurrencyCode, CurrencyCodeError,
};
pub use lifecycle::{
    PublishedTimelineEntry, PublishedVersionResolutionError, resolve_published_version,
};
pub use types::{ChargeTrigger, RequestOutcome};
pub use versioned::*;
