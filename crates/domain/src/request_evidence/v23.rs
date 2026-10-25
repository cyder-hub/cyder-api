//! Format23 extensions. Financial and usage facts keep their existing pure contracts.
mod diagnostic;
mod rows;
mod terminal;
pub use terminal::*;
#[cfg(test)]
mod tests;

pub use diagnostic::*;
pub use rows::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const RECORD_FORMAT_VERSION_V23: u32 = 23;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvidenceV23Error {
    #[error(transparent)]
    Core(#[from] super::v22::EvidenceV22Error),
    #[error("unsupported saved request format")]
    UnsupportedFormat,
    #[error("invalid transform event count")]
    EventCountOverflow,
    #[error("transform event is in the wrong request/response group")]
    WrongSide,
    #[error("invalid diagnostic JSON")]
    InvalidDiagnostic,
}

/// Reading explicitly selects one saved format; it never relabels historical facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedRequestFormat {
    V22,
    V23,
}
impl TryFrom<u32> for SavedRequestFormat {
    type Error = EvidenceV23Error;
    fn try_from(version: u32) -> Result<Self, Self::Error> {
        match version {
            22 => Ok(Self::V22),
            23 => Ok(Self::V23),
            _ => Err(EvidenceV23Error::UnsupportedFormat),
        }
    }
}

/// Selected by the authenticated gateway entry, independently of the consumer Key.
/// This saved-row type is not a client request option.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestSourceV23 {
    #[default]
    Standard,
    AdminDiagnostic,
}
impl RequestSourceV23 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::AdminDiagnostic => "ADMIN_DIAGNOSTIC",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformStatusV23 {
    NotExecuted,
    Passthrough,
    Converted,
    Lossy,
    Rejected,
    Error,
    Unknown,
}
impl TransformStatusV23 {
    pub const ALL: [Self; 7] = [
        Self::NotExecuted,
        Self::Passthrough,
        Self::Converted,
        Self::Lossy,
        Self::Rejected,
        Self::Error,
        Self::Unknown,
    ];
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotExecuted => "NOT_EXECUTED",
            Self::Passthrough => "PASSTHROUGH",
            Self::Converted => "CONVERTED",
            Self::Lossy => "LOSSY",
            Self::Rejected => "REJECTED",
            Self::Error => "ERROR",
            Self::Unknown => "UNKNOWN",
        }
    }
}
