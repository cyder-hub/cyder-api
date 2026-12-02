//! Request-owned streaming restoration. The wire adapters use the same bounded
//! fragment cores; no background task or policy lookup belongs here.
mod anthropic;
mod budget;
mod events;
mod gemini;
mod json;
mod openai;
mod responses;
mod text;
pub(super) mod wire;

pub use events::{SensitiveStreamRestorer, StreamLimits, StreamRestoration};
pub use json::JsonFragments;
pub use text::{FragmentOutput, TextFragments};

use cyder_domain::sensitive_content::ProcessingError;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum StreamRestoreError {
    #[error(transparent)]
    Core(#[from] ProcessingError),
    #[error("invalid incremental JSON")]
    InvalidJson,
    #[error("incremental JSON depth exceeded")]
    JsonDepth,
    #[error("invalid incremental UTF-8")]
    InvalidUtf8,
    #[error("sensitive stream state is inconsistent")]
    Inconsistent,
    #[error("sensitive stream temporary byte limit exceeded")]
    TemporaryBytes,
    #[error("sensitive stream tool argument limit exceeded")]
    ToolBytes,
    #[error("sensitive stream unit limit exceeded")]
    Units,
    #[error("sensitive stream transport limit exceeded")]
    TransportBytes,
    #[error("sensitive stream frame limit exceeded")]
    Frames,
}

#[cfg(test)]
mod event_tests;
#[cfg(test)]
mod tests;
