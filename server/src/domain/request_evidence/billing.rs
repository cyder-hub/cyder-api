use serde::Serialize;

use crate::{
    domain::{
        cost::{rate_card::CurrencyCode, rating::RatingContextSnapshot},
        credit::AccountCurrency,
        fx::FxRatio,
    },
    schema::enum_def::{BillingMode, CreditAccountStatus, FxRateDerivation, FxRateProvider},
};

pub(crate) const BILLING_CONTEXT_SCHEMA_VERSION: u16 = 1;

/// Immutable pricing and credit facts frozen at upstream dispatch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BillingContextSnapshot {
    pub(crate) schema_version: u16,
    pub(crate) pricing_at: i64,
    pub(crate) billing_mode: BillingMode,
    pub(crate) rating_context: Option<RatingContextSnapshot>,
    pub(crate) fx: Option<BillingFxSnapshot>,
    pub(crate) credit: Option<BillingCreditSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BillingFxSnapshot {
    pub(crate) source_currency: CurrencyCode,
    pub(crate) account_currency: CurrencyCode,
    pub(crate) ratio: FxRatio,
    pub(crate) fact_id: i64,
    pub(crate) observation_id: i64,
    pub(crate) derivation: Option<FxRateDerivation>,
    pub(crate) readiness_anchor_only: bool,
    pub(crate) provider: FxRateProvider,
    pub(crate) provider_date: String,
    pub(crate) published_at: i64,
    pub(crate) fetched_at: i64,
    pub(crate) effective_at: i64,
    pub(crate) created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BillingCreditSnapshot {
    #[serde(flatten)]
    pub(crate) facts: BillingCreditFacts,
    pub(crate) verified_at: i64,
    pub(crate) in_flight_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BillingCreditFacts {
    pub(crate) account_id: i64,
    pub(crate) api_key_id: i64,
    pub(crate) currency: AccountCurrency,
    pub(crate) status: CreditAccountStatus,
    pub(crate) revision: BillingCreditRevision,
    pub(crate) available_amount_picos: i64,
    pub(crate) consumed_amount_picos: i64,
    pub(crate) unknown_exposure_count: u64,
    pub(crate) updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct BillingCreditRevision {
    pub(crate) projection: i64,
    pub(crate) account: i64,
}
