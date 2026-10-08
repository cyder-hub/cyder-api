//! Persistent quality projections from retained evidence. These histograms are
//! independent of the current-process Prometheus bucket contract.

mod failure;
mod histogram;
mod samples;

pub use failure::*;
pub use histogram::*;
pub use samples::*;

use super::StatisticsArithmeticError;
use thiserror::Error;

/// Entry-to-first-body and dispatch-to-first-token semantics, including the
/// eligible PRIMARY streaming output-rate definition.
pub const QUALITY_METRIC_DEFINITION_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum QualityError {
    #[error("invalid quality histogram or version")]
    InvalidHistogram,
    #[error("invalid quality timing evidence")]
    InvalidTiming,
    #[error(transparent)]
    Arithmetic(#[from] StatisticsArithmeticError),
}

#[cfg(test)]
mod tests;
