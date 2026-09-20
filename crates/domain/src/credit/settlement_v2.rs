//! One-settlement credit projection for multi-currency CostFact V4.

use serde::Serialize;
use thiserror::Error;

use crate::{
    cost::{
        rate_card::CurrencyCode,
        rating::v4::{CostFactStatusV4, CostFactV4, FrozenFxConversionV2, RatingContextV3},
    },
    enums::{AccountCurrency, CreditSettlementStatus, CreditTransactionKind},
};

use super::{CreditProjectionMutationDraft, CreditTransactionDraft};

pub const CREDIT_SETTLEMENT_V2_SCHEMA_VERSION: u16 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditSettlementIssueCodeV2 {
    UnratedComponent,
    MissingFx,
    FxOverflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SettlementFxEvidenceV2 {
    Identity,
    Rate { fx_rate_fact_id: i64 },
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementComponentV2 {
    pub component_id: u16,
    pub source_currency: Option<CurrencyCode>,
    pub source_amount_picos: Option<i64>,
    pub fx: SettlementFxEvidenceV2,
    pub converted_amount_picos: Option<i64>,
    pub issue: Option<CreditSettlementIssueCodeV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementDraftV2 {
    pub schema_version: u16,
    pub request_id: String,
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub status: CreditSettlementStatus,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
    pub components: Vec<CreditSettlementComponentV2>,
}

impl CreditSettlementDraftV2 {
    pub const fn adds_unknown_exposure(&self) -> bool {
        matches!(
            self.status,
            CreditSettlementStatus::PartiallySettled | CreditSettlementStatus::Unsettled
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TerminalCreditSettlementDraftV2 {
    pub settlement: CreditSettlementDraftV2,
    pub transaction: Option<CreditTransactionDraft>,
    pub projection: CreditProjectionMutationDraft,
}

impl TerminalCreditSettlementDraftV2 {
    pub fn from_cost_fact(
        api_key_id: i64,
        credit_account_id: i64,
        account_currency: AccountCurrency,
        cost: &CostFactV4,
        context: &RatingContextV3,
    ) -> Result<Option<Self>, CreditSettlementV2Error> {
        if api_key_id <= 0 || credit_account_id <= 0 {
            return Err(CreditSettlementV2Error::InvalidIdentity);
        }
        if cost.request_id() != context.request_id()
            || cost.pricing_at() != context.pricing_at()
            || context.account_currency().as_str() != account_currency.as_str()
        {
            return Err(CreditSettlementV2Error::ContextMismatch);
        }
        let metered = cost
            .components()
            .iter()
            .filter(|component| component.billing_mode == crate::enums::BillingMode::Metered)
            .collect::<Vec<_>>();
        if metered.is_empty() {
            if cost.status() == CostFactStatusV4::NotBillable {
                return Ok(None);
            }
            return Err(CreditSettlementV2Error::ContextMismatch);
        }

        let mut components = Vec::with_capacity(metered.len());
        let mut converted_total = 0_i64;
        let mut known_count = 0_usize;
        let mut unknown = false;
        for cost_component in metered {
            let component_context = context
                .component(cost_component.component_id)
                .ok_or(CreditSettlementV2Error::ContextMismatch)?;
            let source_currency = cost_component.currency.clone();
            let source_amount = cost_component.adjusted_amount_picos;
            let fx = component_context.fx.as_ref();
            let component_has_unknown =
                cost_component.status != crate::cost::rating::v4::CostComponentStatusV4::Rated;
            let (fx_evidence, converted_amount, issue) = match (source_amount, fx) {
                (None, _) => (
                    fx_evidence(fx),
                    None,
                    Some(CreditSettlementIssueCodeV2::UnratedComponent),
                ),
                (Some(amount), Some(fx)) => match fx.convert_picos(amount) {
                    Ok(Some(converted)) => (
                        fx_evidence(Some(fx)),
                        Some(converted),
                        component_has_unknown
                            .then_some(CreditSettlementIssueCodeV2::UnratedComponent),
                    ),
                    Ok(None) => (
                        SettlementFxEvidenceV2::Missing,
                        None,
                        Some(CreditSettlementIssueCodeV2::MissingFx),
                    ),
                    Err(_) => (
                        fx_evidence(Some(fx)),
                        None,
                        Some(CreditSettlementIssueCodeV2::FxOverflow),
                    ),
                },
                (Some(_), None) => (
                    SettlementFxEvidenceV2::Missing,
                    None,
                    Some(CreditSettlementIssueCodeV2::MissingFx),
                ),
            };
            if let Some(converted) = converted_amount {
                converted_total = converted_total
                    .checked_add(converted)
                    .ok_or(CreditSettlementV2Error::ArithmeticOverflow)?;
                known_count += 1;
            } else {
                unknown = true;
            }
            unknown |= component_has_unknown;
            components.push(CreditSettlementComponentV2 {
                component_id: cost_component.component_id,
                source_currency,
                source_amount_picos: source_amount,
                fx: fx_evidence,
                converted_amount_picos: converted_amount,
                issue,
            });
        }
        let status = if unknown && known_count == 0 {
            CreditSettlementStatus::Unsettled
        } else if unknown {
            CreditSettlementStatus::PartiallySettled
        } else {
            CreditSettlementStatus::Settled
        };
        let converted_amount_picos = (known_count > 0 || !unknown).then_some(converted_total);
        let transaction = (converted_total > 0)
            .then(|| {
                converted_total
                    .checked_neg()
                    .map(|amount_picos| CreditTransactionDraft {
                        kind: CreditTransactionKind::CostDebit,
                        amount_picos,
                    })
                    .ok_or(CreditSettlementV2Error::ArithmeticOverflow)
            })
            .transpose()?;
        let unknown_exposure_delta = u64::from(unknown);
        let settlement = CreditSettlementDraftV2 {
            schema_version: CREDIT_SETTLEMENT_V2_SCHEMA_VERSION,
            request_id: cost.request_id().to_owned(),
            api_key_id,
            credit_account_id,
            status,
            account_currency,
            converted_amount_picos,
            components,
        };
        Ok(Some(Self {
            settlement,
            transaction,
            projection: CreditProjectionMutationDraft {
                available_amount_delta_picos: converted_total
                    .checked_neg()
                    .ok_or(CreditSettlementV2Error::ArithmeticOverflow)?,
                consumed_amount_delta_picos: converted_total,
                unknown_exposure_delta,
            },
        }))
    }
}

fn fx_evidence(fx: Option<&FrozenFxConversionV2>) -> SettlementFxEvidenceV2 {
    match fx {
        Some(FrozenFxConversionV2::Identity { .. }) => SettlementFxEvidenceV2::Identity,
        Some(FrozenFxConversionV2::Rate {
            fx_rate_fact_id, ..
        }) => SettlementFxEvidenceV2::Rate {
            fx_rate_fact_id: *fx_rate_fact_id,
        },
        Some(FrozenFxConversionV2::Missing { .. }) | None => SettlementFxEvidenceV2::Missing,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditSettlementV2Error {
    #[error("settlement identity is invalid")]
    InvalidIdentity,
    #[error("CostFact V4 and RatingContext V3 disagree")]
    ContextMismatch,
    #[error("settlement arithmetic overflow")]
    ArithmeticOverflow,
}
