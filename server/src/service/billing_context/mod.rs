pub(crate) mod accounting;

use crate::service::runtime::credit::{CreditAdmissionError, CreditRuntimeSnapshot};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum BillingPreflightFailureKind {
    MissingRateCardBinding,
    MissingRateCardVersion,
    InvalidRateCardBinding,
    RateCardUnavailable,
    InvalidRateCardSnapshot,
    BillingSceneMismatch,
    PricingAdjustmentUnavailable,
    InvalidRatingContext,
    GlobalFxMissing,
    FxPairMissing,
    FxUnavailable,
    FxIntegrity,
    CreditAccountMissing,
    CreditAccountClosed,
    CreditBalanceExhausted,
    CreditUnavailable,
    CreditIntegrity,
    CreditCurrencyMismatch,
    LookupTimeout,
    PricingBoundaryCrossed,
    ScheduleUnavailable,
}

impl BillingPreflightFailureKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::MissingRateCardBinding => "missing_rate_card_binding",
            Self::MissingRateCardVersion => "missing_rate_card_version",
            Self::InvalidRateCardBinding => "invalid_rate_card_binding",
            Self::RateCardUnavailable => "rate_card_unavailable",
            Self::InvalidRateCardSnapshot => "invalid_rate_card_snapshot",
            Self::BillingSceneMismatch => "billing_scene_mismatch",
            Self::PricingAdjustmentUnavailable => "pricing_adjustment_unavailable",
            Self::InvalidRatingContext => "invalid_rating_context",
            Self::GlobalFxMissing => "global_fx_missing",
            Self::FxPairMissing => "fx_pair_missing",
            Self::FxUnavailable => "fx_unavailable",
            Self::FxIntegrity => "fx_integrity",
            Self::CreditAccountMissing => "credit_account_missing",
            Self::CreditAccountClosed => "credit_account_closed",
            Self::CreditBalanceExhausted => "credit_balance_exhausted",
            Self::CreditUnavailable => "credit_unavailable",
            Self::CreditIntegrity => "credit_integrity",
            Self::CreditCurrencyMismatch => "credit_currency_mismatch",
            Self::LookupTimeout => "lookup_timeout",
            Self::PricingBoundaryCrossed => "pricing_boundary_crossed",
            Self::ScheduleUnavailable => "schedule_unavailable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BillingPreflightFailure {
    pub(crate) kind: BillingPreflightFailureKind,
    pub(crate) credit_snapshot: Option<CreditRuntimeSnapshot>,
    pub(crate) next_replenishment_at: Option<i64>,
}

impl BillingPreflightFailure {
    pub(crate) const fn new(kind: BillingPreflightFailureKind) -> Self {
        Self {
            kind,
            credit_snapshot: None,
            next_replenishment_at: None,
        }
    }

    fn with_credit(
        kind: BillingPreflightFailureKind,
        credit_snapshot: CreditRuntimeSnapshot,
    ) -> Self {
        Self {
            kind,
            credit_snapshot: Some(credit_snapshot),
            next_replenishment_at: None,
        }
    }

    fn with_next_replenishment_at(mut self, next_replenishment_at: Option<i64>) -> Self {
        self.next_replenishment_at = next_replenishment_at;
        self
    }
}

fn map_credit_failure(error: CreditAdmissionError) -> BillingPreflightFailure {
    match error {
        CreditAdmissionError::AccountNotFound => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
        }
        CreditAdmissionError::Closed(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditAccountClosed,
            snapshot,
        ),
        CreditAdmissionError::Exhausted(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditBalanceExhausted,
            snapshot,
        ),
        CreditAdmissionError::StateUnavailable(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable)
        }
        CreditAdmissionError::Integrity(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditIntegrity)
        }
    }
}
