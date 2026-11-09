//! Calculation outcomes independent of a stored format.
use serde::Serialize;
use thiserror::Error;
pub const MAX_COST_LINES: usize = 256;
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RatingError {
    #[error("pricing context is invalid")]
    InvalidContext,
    #[error("component billing context is invalid")]
    InvalidBillingContext,
    #[error("frozen Rate Card is invalid")]
    InvalidRateCard,
    #[error("frozen Pricing Adjustment is invalid")]
    InvalidAdjustment,
    #[error("frozen FX conversion is invalid")]
    InvalidFx,
    #[error("Usage and RatingContext component graphs disagree")]
    ComponentMismatch,
    #[error("rating arithmetic overflow")]
    ArithmeticOverflow,
    #[error("price line limit exceeded")]
    LineLimitExceeded,
    #[error("price issue limit exceeded")]
    IssueLimitExceeded,
    #[error("rating input fingerprint failed")]
    Fingerprint,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostIssueCode {
    ComponentMismatch,
    MissingBinding,
    MissingUsage,
    MissingPrice,
    UnknownSpec,
    UnmatchedSpec,
    TierBasisUnknown,
    ImageQuantityConflict,
    MissingFx,
    Overflow,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    content = "quantity",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub enum InputTotal {
    Known(u64),
    Missing,
    Unknown,
    NotApplicable,
    Overflow,
}
impl InputTotal {
    pub const fn quantity(self) -> Option<u64> {
        match self {
            Self::Known(q) => Some(q),
            _ => None,
        }
    }
}

use crate::{
    cost::rate_card::{PriceSelectionError, PriceSelector},
    usage::observation::ImageSpec,
};
/// A calculation image carries its specification and disposition without persisted identity.
#[derive(Clone, Copy, Debug)]
pub struct PriceCalculationImage<'a> {
    pub final_output: bool,
    pub upstream_produced: bool,
    pub spec: Option<&'a ImageSpec>,
    pub native_id: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceCalculationCoverage {
    Complete,
    Partial,
    Unknown,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PriceCalculationIssue {
    pub code: CostIssueCode,
    pub selector: Option<PriceSelector>,
}

pub(super) fn issue(code: CostIssueCode, selector: Option<PriceSelector>) -> PriceCalculationIssue {
    PriceCalculationIssue { code, selector }
}

pub(super) fn push_selection_issue(
    issues: &mut Vec<PriceCalculationIssue>,
    selector: Option<PriceSelector>,
    error: PriceSelectionError,
) {
    let code = match error {
        PriceSelectionError::UnknownTierBasis => CostIssueCode::TierBasisUnknown,
        PriceSelectionError::MissingPrice => CostIssueCode::MissingPrice,
        PriceSelectionError::UnknownSpec => CostIssueCode::UnknownSpec,
        PriceSelectionError::UnmatchedSpec => CostIssueCode::UnmatchedSpec,
        PriceSelectionError::InvalidTimestamp => CostIssueCode::MissingPrice,
    };
    issues.push(issue(code, selector));
}
