//! Closed Rate Card domain shared by persistence, management, cache, and rating.
//!
//! This module deliberately has no database, HTTP, cache, or proxy dependencies.

mod currency;
mod lifecycle;
mod selection;
mod types;
pub use selection::*;
mod pricing;
pub use pricing::*;

pub use currency::{
    ACTIVE_CURRENCY_CODES, CURRENCY_REGISTRY_PUBLISHED_AT, CURRENCY_REGISTRY_SNAPSHOT_AT,
    CurrencyCode, CurrencyCodeError,
};
pub use lifecycle::{
    PublishedTimelineEntry, PublishedVersionResolutionError, resolve_published_version,
};
pub use types::{ChargeTrigger, RequestOutcome};
