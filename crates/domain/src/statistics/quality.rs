//! Quality summaries computed from retained evidence. These histograms are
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum QualityError {
    #[error("invalid quality histogram")]
    InvalidHistogram,
    #[error("invalid quality timing evidence")]
    InvalidTiming,
    #[error(transparent)]
    Arithmetic(#[from] StatisticsArithmeticError),
}

#[cfg(test)]
mod tests;
