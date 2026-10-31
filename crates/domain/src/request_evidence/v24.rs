//! Native owner facts. Saved money is authoritative and is never re-rated on read.
mod billing;
mod diagnostic;
mod flags;
mod rows;
mod terminal;
mod validate;

pub use super::v22::{
    CapturedUrlV22, DetailV22, FactIdV22, MoneyCurrencyV22, NonnegativeV22, PricingStatusV22,
    RequestArtifactV22 as RequestArtifactV24, UsageStatusV22, WalletSettlementStatusV22,
};
pub use super::v23::{RequestRecordV23 as RequestRecordV24, RequestSourceV23, TransformStatusV23};
pub use billing::*;
pub use diagnostic::*;
pub use flags::*;
pub use rows::*;
pub use terminal::*;
use thiserror::Error;

pub const RECORD_FORMAT_VERSION_V24: u32 = 24;
pub const MAX_TERMINAL_V24_BYTES: usize = super::v22::MAX_TERMINAL_V22_BYTES;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("invalid V24 {field}: {reason}")]
pub struct EvidenceV24Error {
    pub field: &'static str,
    pub reason: &'static str,
}
pub(crate) fn invalid(field: &'static str, reason: &'static str) -> EvidenceV24Error {
    EvidenceV24Error { field, reason }
}
impl From<super::v22::EvidenceV22Error> for EvidenceV24Error {
    fn from(value: super::v22::EvidenceV22Error) -> Self {
        Self {
            field: value.field,
            reason: value.reason,
        }
    }
}

#[cfg(test)]
mod tests;
