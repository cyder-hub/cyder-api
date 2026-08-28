use serde::Serialize;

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
    pub provider: FxRateProvider,
    pub provider_date: String,
    pub published_at: i64,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub created_at: i64,
}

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
