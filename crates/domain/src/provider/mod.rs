//! Provider aggregate, source recipe, and credential identity contracts.

mod credential;
mod entity;
mod source;

pub use credential::ProviderApiKeySummary;
pub use entity::{Provider, ProviderAggregate, ProviderSummaryItem};
pub use source::UpstreamSource;
