use serde::Serialize;
use thiserror::Error;

use crate::{
    enums::{BillingMode, CreditAccountStatus, FxRateDerivation, FxRateProvider},
    {
        cost::{rate_card::CurrencyCode, rating::RatingContextSnapshot},
        credit::AccountCurrency,
        fx::FxRatio,
    },
};

pub const BILLING_CONTEXT_SCHEMA_VERSION: u16 = 1;

/// Immutable pricing and credit facts frozen at upstream dispatch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BillingContextSnapshot {
    pub schema_version: u16,
    pub pricing_at: i64,
    pub billing_mode: BillingMode,
    pub rating_context: Option<RatingContextSnapshot>,
    pub fx: Option<BillingFxSnapshot>,
    pub credit: Option<BillingCreditSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BillingFxSnapshot {
    pub source_currency: CurrencyCode,
    pub account_currency: CurrencyCode,
    pub ratio: FxRatio,
    pub fact_id: i64,
    pub observation_id: i64,
    pub derivation: Option<FxRateDerivation>,
    pub readiness_anchor_only: bool,
    pub provider: Option<FxRateProvider>,
    pub provider_date: Option<String>,
    pub published_at: Option<i64>,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub created_at: i64,
}

impl BillingFxSnapshot {
    pub fn validate_at(&self, pricing_at: i64) -> Result<(), BillingFxSnapshotError> {
        let observation_shape_is_valid = match self.provider {
            Some(_) => self.provider_date.is_some() && self.published_at.is_some(),
            None => self.provider_date.is_none() && self.published_at.is_none(),
        };
        let currency_shape_is_valid = if self.readiness_anchor_only {
            self.source_currency == self.account_currency
                && self.ratio == FxRatio::same_currency()
                && self.derivation.is_none()
        } else {
            self.source_currency != self.account_currency && self.derivation.is_some()
        };
        if pricing_at < 0
            || self.fact_id <= 0
            || self.observation_id <= 0
            || self.fetched_at < 0
            || self.effective_at < 0
            || self.created_at < 0
            || self.published_at.is_some_and(|value| value < 0)
            || self.published_at.is_some_and(|value| value > pricing_at)
            || self.fetched_at > pricing_at
            || self.effective_at > pricing_at
            || self.created_at > pricing_at
            || !observation_shape_is_valid
            || !currency_shape_is_valid
        {
            Err(BillingFxSnapshotError)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("frozen billing FX snapshot is invalid at pricing time")]
pub struct BillingFxSnapshotError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BillingCreditSnapshot {
    #[serde(flatten)]
    pub facts: BillingCreditFacts,
    pub verified_at: i64,
    pub in_flight_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BillingCreditFacts {
    pub account_id: i64,
    pub api_key_id: i64,
    pub currency: AccountCurrency,
    pub status: CreditAccountStatus,
    pub revision: BillingCreditRevision,
    pub available_amount_picos: i64,
    pub consumed_amount_picos: i64,
    pub unknown_exposure_count: u64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct BillingCreditRevision {
    pub projection: i64,
    pub account: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    #[test]
    fn frozen_fx_snapshot_closes_observation_and_readiness_anchor_shapes() {
        let automatic = BillingFxSnapshot {
            source_currency: currency("USD"),
            account_currency: currency("CNY"),
            ratio: FxRatio::try_new(7, 1).unwrap(),
            fact_id: 10,
            observation_id: 11,
            derivation: Some(FxRateDerivation::Direct),
            readiness_anchor_only: false,
            provider: Some(FxRateProvider::Ecb),
            provider_date: Some("2026-09-07".to_string()),
            published_at: Some(90),
            fetched_at: 91,
            effective_at: 92,
            created_at: 91,
        };
        assert_eq!(automatic.validate_at(100), Ok(()));

        let mut anchor = automatic.clone();
        anchor.source_currency = currency("CNY");
        anchor.ratio = FxRatio::same_currency();
        anchor.derivation = None;
        anchor.readiness_anchor_only = true;
        anchor.provider = None;
        anchor.provider_date = None;
        anchor.published_at = None;
        assert_eq!(anchor.validate_at(100), Ok(()));

        let mut invalid = automatic.clone();
        invalid.effective_at = 101;
        assert_eq!(invalid.validate_at(100), Err(BillingFxSnapshotError));
        invalid = automatic;
        invalid.provider_date = None;
        assert_eq!(invalid.validate_at(100), Err(BillingFxSnapshotError));
    }
}
