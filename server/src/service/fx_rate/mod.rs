mod coordination;
pub use coordination::FxSnapshotError;
mod current;
mod provider;
mod providers;
pub mod worker;

#[cfg(test)]
pub(crate) use current::FxRateFetcher;
pub(crate) use current::FxRateState;
pub use current::{FxRateService, FxRateServiceError, FxRefreshOutcome};
#[cfg(test)]
pub(crate) use provider::FxProviderError;

#[cfg(test)]
mod audit_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod native_tests;
