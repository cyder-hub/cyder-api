//! Phase-two independent USD/CNY facts and deterministic concurrency decisions.
//! No HTTP, database, observation graph, or persisted refresh status lives here.

mod control;
mod fact;
mod refresh;

pub use control::*;
pub use fact::*;
pub use refresh::*;

use super::FxRatioError;
use crate::system_setting::SystemSettingError;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxErrorV2 {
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
