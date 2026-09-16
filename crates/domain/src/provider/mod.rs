//! Provider aggregate, source recipe, and credential identity contracts.

pub mod balance;
mod credential;
mod entity;
mod source;
mod versioned;

pub use credential::ProviderCredentialSummary;
pub use entity::{Provider, ProviderAggregate, ProviderSummaryItem};
pub use source::UpstreamSource;
pub use versioned::*;
