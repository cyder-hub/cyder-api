//! Immutable USD/CNY facts, exact rational conversion and control transitions.
mod ratio;
pub use ratio::{FxRatio, FxRatioError, triangulate_common_base};
mod control;
mod fact;
mod refresh;

pub use control::*;
pub use fact::*;
pub use refresh::*;

use crate::system_setting::SystemSettingError;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxError {
    #[error(transparent)]
    Ratio(#[from] FxRatioError),
    #[error(transparent)]
    Setting(#[from] SystemSettingError),
    #[error("invalid independent FX fact: {0}")]
    InvalidFact(&'static str),
    #[error("FX setting revision or current fact changed")]
    StateConflict,
    #[error("FX automatic refresh is disabled")]
    AutomaticDisabled,
    #[error("invalid FX refresh transition")]
    InvalidRefreshTransition,
}

#[cfg(test)]
mod tests;
