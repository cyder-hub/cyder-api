//! Request-format 22 pricing and atomic debit preparation. No I/O, component
//! entities, terminal hashes, derived persistent subtotals or background repair.
mod context;
pub(crate) mod owner;
mod terminal;
mod totals;
pub use context::*;
pub use terminal::*;
pub use totals::*;

use crate::request_evidence::v22::*;
use crate::usage::v22::{NormalizedRequestUsageV22, UsageSummaryV22};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PricingV22Error {
    #[error("invalid frozen request pricing context: {0}")]
    InvalidContext(&'static str),
    #[error("request summary, USD conversion or allocation exceeds the supported integer range")]
    UnrepresentableSummary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatedRequestV22 {
    pub usage_summary: UsageSummaryV22,
    pub billing: BillingV22,
    pub money: MoneySummaryV22,
    pub tool: Option<ToolMoneySummaryV22>,
    /// Present only for a positive debit. The Writer commits this one negative
    /// ledger delta and the request together, or rolls the entire operation back.
    pub cost_debit_picos: Option<i64>,
}
impl RatedRequestV22 {
    pub fn pricing_issue_flags(&self) -> u8 {
        self.money.primary_pricing_issue_flags
            | self.tool.as_ref().map_or(0, |t| t.tool_pricing_issue_flags)
    }
    pub fn cost_issue_flags(&self) -> u8 {
        let primary = self
            .tool
            .as_ref()
            .map_or(self.money.cost_status, |t| t.primary_cost_status);
        (if primary == PricingStatusV22::NotBillable {
            0
        } else {
            self.money.primary_pricing_issue_flags
        }) | self.tool.as_ref().map_or(0, |t| {
            if t.tool_cost_status == PricingStatusV22::NotBillable {
                0
            } else {
                t.tool_pricing_issue_flags
            }
        })
    }
    pub fn wallet_issue_flags(&self) -> u8 {
        let primary = self
            .tool
            .as_ref()
            .map_or(self.money.wallet_settlement_status, |t| {
                t.primary_wallet_settlement_status
            });
        (if primary == WalletSettlementStatusV22::NotRequired {
            0
        } else {
            self.money.primary_pricing_issue_flags
        }) | self.tool.as_ref().map_or(0, |t| {
            if t.tool_wallet_settlement_status == WalletSettlementStatusV22::NotRequired {
                0
            } else {
                t.tool_pricing_issue_flags
            }
        })
    }
    pub fn uncertain_settlement(&self) -> bool {
        matches!(
            self.money.wallet_settlement_status,
            WalletSettlementStatusV22::PartiallySettled | WalletSettlementStatusV22::Unsettled
        )
    }
}

pub fn rate_request_v22(
    usage: NormalizedRequestUsageV22,
    context: Option<&FrozenRequestPricingV22>,
) -> Result<RatedRequestV22, PricingV22Error> {
    totals::rate(usage, context)
}

#[cfg(test)]
mod tests;
