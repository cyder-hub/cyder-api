//! Settlement V3 selects only wallet components from valuation CostFact V6.

use serde::Serialize;
use thiserror::Error;

use crate::{
    cost::{
        rate_card::CurrencyCode,
        rating::{
            v4::FrozenFxConversionV2,
            v6::{CostFactV6, RatingContextV5},
        },
    },
    enums::{AccountCurrency, CreditSettlementStatus, CreditTransactionKind},
};

use super::{CreditProjectionMutationDraft, CreditTransactionDraft};

pub const CREDIT_SETTLEMENT_V3_SCHEMA_VERSION: u16 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditSettlementIssueCodeV3 {
    UnratedComponent,
    MissingFx,
    FxOverflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SettlementFxEvidenceV3 {
    Identity,
    Rate { fx_rate_fact_id: i64 },
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementComponentV3 {
    pub component_id: u16,
    pub source_currency: Option<CurrencyCode>,
    pub source_amount_picos: Option<i64>,
    pub fx: SettlementFxEvidenceV3,
    pub converted_amount_picos: Option<i64>,
    pub issue: Option<CreditSettlementIssueCodeV3>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementDraftV3 {
    pub schema_version: u16,
    pub request_id: String,
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub status: CreditSettlementStatus,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
    pub components: Vec<CreditSettlementComponentV3>,
}

impl CreditSettlementDraftV3 {
    pub const fn adds_unknown_exposure(&self) -> bool {
        matches!(
            self.status,
            CreditSettlementStatus::PartiallySettled | CreditSettlementStatus::Unsettled
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementAccountV3 {
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub account_currency: AccountCurrency,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TerminalCreditSettlementDraftV3 {
    pub settlement: CreditSettlementDraftV3,
    pub transaction: Option<CreditTransactionDraft>,
    pub projection: CreditProjectionMutationDraft,
}

impl TerminalCreditSettlementDraftV3 {
    pub fn from_cost_fact(
        cost: &CostFactV6,
        context: &RatingContextV5,
        account: Option<CreditSettlementAccountV3>,
    ) -> Result<Option<Self>, CreditSettlementV3Error> {
        if cost.request_id() != context.request_id()
            || cost.pricing_at() != context.pricing_at()
            || cost.rating_context_digest()
                != context
                    .fingerprint()
                    .map_err(|_| CreditSettlementV3Error::ContextMismatch)?
        {
            return Err(CreditSettlementV3Error::ContextMismatch);
        }
        if !context.requires_wallet() {
            if account.is_some() {
                return Err(CreditSettlementV3Error::ContextMismatch);
            }
            return Ok(None);
        }
        let CreditSettlementAccountV3 {
            api_key_id,
            credit_account_id,
            account_currency,
        } = account.ok_or(CreditSettlementV3Error::MissingAccount)?;
        if api_key_id <= 0 || credit_account_id <= 0 {
            return Err(CreditSettlementV3Error::InvalidIdentity);
        }
        if context.account_currency().map(|value| value.as_str()) != Some(account_currency.as_str())
            || cost.components().len() != context.components().len()
        {
            return Err(CreditSettlementV3Error::ContextMismatch);
        }
        let wallet_components = cost
            .components()
            .iter()
            .filter(|component| component.accounting_mode().requires_wallet())
            .collect::<Vec<_>>();
        if wallet_components.is_empty() {
            return Err(CreditSettlementV3Error::ContextMismatch);
        }
        let mut components = Vec::with_capacity(wallet_components.len());
        let mut converted_total = 0_i64;
        let mut known_count = 0_usize;
        let mut unknown = false;
        for cost_component in wallet_components {
            let component_context = context
                .component(cost_component.component_id)
                .ok_or(CreditSettlementV3Error::ContextMismatch)?;
            let source_currency = cost_component.currency.clone();
            let source_amount = cost_component.adjusted_amount_picos;
            let fx = component_context.wallet_fx.as_ref();
            let component_has_unknown =
                cost_component.status != crate::cost::rating::v6::CostComponentStatusV6::Rated;
            let (fx_evidence, converted_amount, issue) = match (source_amount, fx) {
                (None, _) => (
                    fx_evidence(fx),
                    None,
                    Some(CreditSettlementIssueCodeV3::UnratedComponent),
                ),
                (Some(amount), Some(fx)) => match fx.convert_picos(amount) {
                    Ok(Some(converted)) => (
                        fx_evidence(Some(fx)),
                        Some(converted),
                        component_has_unknown
                            .then_some(CreditSettlementIssueCodeV3::UnratedComponent),
                    ),
                    Ok(None) => (
                        SettlementFxEvidenceV3::Missing,
                        None,
                        Some(CreditSettlementIssueCodeV3::MissingFx),
                    ),
                    Err(_) => (
                        fx_evidence(Some(fx)),
                        None,
                        Some(CreditSettlementIssueCodeV3::FxOverflow),
                    ),
                },
                (Some(_), None) => (
                    SettlementFxEvidenceV3::Missing,
                    None,
                    Some(CreditSettlementIssueCodeV3::MissingFx),
                ),
            };
            if let Some(converted) = converted_amount {
                converted_total = converted_total
                    .checked_add(converted)
                    .ok_or(CreditSettlementV3Error::ArithmeticOverflow)?;
                known_count += 1;
            } else {
                unknown = true;
            }
            unknown |= component_has_unknown;
            components.push(CreditSettlementComponentV3 {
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
                    .ok_or(CreditSettlementV3Error::ArithmeticOverflow)
            })
            .transpose()?;
        let unknown_exposure_delta = u64::from(unknown);
        let settlement = CreditSettlementDraftV3 {
            schema_version: CREDIT_SETTLEMENT_V3_SCHEMA_VERSION,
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
                    .ok_or(CreditSettlementV3Error::ArithmeticOverflow)?,
                consumed_amount_delta_picos: converted_total,
                unknown_exposure_delta,
            },
        }))
    }
}

pub(super) fn fx_evidence(fx: Option<&FrozenFxConversionV2>) -> SettlementFxEvidenceV3 {
    match fx {
        Some(FrozenFxConversionV2::Identity { .. }) => SettlementFxEvidenceV3::Identity,
        Some(FrozenFxConversionV2::Rate {
            fx_rate_fact_id, ..
        }) => SettlementFxEvidenceV3::Rate {
            fx_rate_fact_id: *fx_rate_fact_id,
        },
        Some(FrozenFxConversionV2::Missing { .. }) | None => SettlementFxEvidenceV3::Missing,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditSettlementV3Error {
    #[error("settlement identity is invalid")]
    InvalidIdentity,
    #[error("wallet components require an account context")]
    MissingAccount,
    #[error("CostFact V6 and RatingContext V5 disagree")]
    ContextMismatch,
    #[error("settlement arithmetic overflow")]
    ArithmeticOverflow,
}

#[cfg(test)]
mod tests;
