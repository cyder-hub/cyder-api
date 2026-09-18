use crate::request_evidence::{BillingCreditSnapshot, BillingFxSnapshot};
use crate::{cost::rating::history::RatingContextSnapshot, enums::BillingMode};
use serde::Serialize;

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
