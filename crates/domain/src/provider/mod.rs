//! Channel instance aggregate and credential identity contracts.

pub mod balance;
mod credential;
mod entity;
mod versioned;

pub use credential::{ProviderCredentialMetadata, ProviderCredentialSummary};
pub use entity::{Provider, ProviderAggregate, ProviderSummaryItem};
pub use versioned::*;
