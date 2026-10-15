//! Current Cost V7 settlement; unchanged Settlement V3 wire and wallet arithmetic.
use super::settlement_v3::fx_evidence;
use super::settlement_v3::*;
use super::{CreditProjectionMutationDraft, CreditTransactionDraft};
use crate::{
    cost::rating::v7::{CostFactV7, RatingContextV6},
    enums::{CreditSettlementStatus, CreditTransactionKind},
};
impl TerminalCreditSettlementDraftV3 {
    pub fn from_cost_fact_v7(
        cost: &CostFactV7,
        context: &RatingContextV6,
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
