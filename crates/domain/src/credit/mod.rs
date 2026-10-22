//! Pure R7.6 credit-account, billing, settlement, and replenishment contracts.
//!
//! This module intentionally has no SQL, HTTP, cache, or worker dependencies.

mod ledger;
mod money;
mod plan;
mod schedule;
mod settlement_current;
pub mod settlement_v2;
pub mod settlement_v3;
pub mod v2;

use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::cost::rate_card::CurrencyCode;

pub use crate::enums::{
    AccountCurrency, BillingMode, CostNonBillableReason, CreditAccountStatus,
    CreditReplenishmentInterval, CreditReplenishmentMode, CreditSettlementStatus,
    CreditTransactionKind,
};
pub use ledger::{
    CreditAdjustmentPlan, CreditAdjustmentReceiptFact, CreditLedgerEntry, CreditLedgerError,
    CreditSettlementProjectionEntry, MAX_CREDIT_REASON_SCALARS, RebuiltCreditBalanceProjection,
    adjustment_transaction_kind, canonical_credit_reason, parse_credit_operation_id,
    rebuild_credit_balance,
};
pub use money::{
    CreditAdjustmentOperation, CreditAdjustmentOutcome, CreditAmountError, CreditBalanceProjection,
    MAX_MANAGER_AMOUNT_MICROS, ManagerAmountMicros, PICOS_PER_UNIT, format_picos_decimal,
};
pub use plan::{
    CREDIT_REPLENISHMENT_PLAN_SCHEMA_VERSION, CreditReplenishmentPlanPayload,
    CreditReplenishmentPlanValidationError, ValidatedCreditReplenishmentPlan,
};
pub use schedule::{
    CreditCycleBoundary, CreditReplenishmentTerms, CreditScheduleError, UserDueCycleDecision,
    cycle_containing, next_cycle, user_due_cycle_decision,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CreditTransactionDraft {
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CreditProjectionMutationDraft {
    pub available_amount_delta_picos: i64,
    pub consumed_amount_delta_picos: i64,
    pub unknown_exposure_delta: u64,
}

/// Existing Manager account-creation default. Maintenance uses this only when
/// the old Key has no account; an explicitly stored currency is never replaced.
pub const DEFAULT_ACCOUNT_CURRENCY: AccountCurrency = AccountCurrency::Cny;

impl AccountCurrency {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cny => "CNY",
            Self::Usd => "USD",
        }
    }
}

impl fmt::Display for AccountCurrency {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for AccountCurrency {
    type Err = AccountCurrencyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        CurrencyCode::parse(value)
            .map_err(|_| AccountCurrencyError)
            .and_then(Self::try_from)
    }
}

impl TryFrom<CurrencyCode> for AccountCurrency {
    type Error = AccountCurrencyError;

    fn try_from(value: CurrencyCode) -> Result<Self, Self::Error> {
        match value.as_str() {
            "CNY" => Ok(Self::Cny),
            "USD" => Ok(Self::Usd),
            _ => Err(AccountCurrencyError),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("credit account currency must be CNY or USD")]
pub struct AccountCurrencyError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_creation_default_is_cny_and_zero_balance_has_no_funds_or_exposure() {
        assert_eq!(DEFAULT_ACCOUNT_CURRENCY, AccountCurrency::Cny);
        let balance = CreditBalanceProjection::default();
        assert_eq!(balance.available_amount_picos, 0);
        assert_eq!(balance.consumed_amount_picos, 0);
        assert_eq!(balance.unknown_exposure_count, 0);
    }

    #[test]
    fn account_currency_is_a_strict_subset_of_the_rate_card_registry() {
        assert_eq!(" cny ".parse::<AccountCurrency>(), Ok(AccountCurrency::Cny));
        assert_eq!("usd".parse::<AccountCurrency>(), Ok(AccountCurrency::Usd));
        for rejected in ["EUR", "JPY", "XAU", "XXX", ""] {
            assert_eq!(
                rejected.parse::<AccountCurrency>(),
                Err(AccountCurrencyError)
            );
        }
    }

    #[test]
    fn billing_and_credit_enum_registries_round_trip_exhaustively() {
        macro_rules! assert_registry {
            ($type:ty, $expected:expr) => {{
                let encoded = <$type>::ALL
                    .iter()
                    .map(|value| serde_json::to_value(value).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(encoded, $expected);
                for value in <$type>::ALL {
                    let json = serde_json::to_string(&value).unwrap();
                    assert_eq!(serde_json::from_str::<$type>(&json).unwrap(), value);
                }
            }};
        }

        assert_registry!(BillingMode, ["FREE", "METERED"]);
        assert_registry!(AccountCurrency, ["CNY", "USD"]);
        assert_registry!(CostNonBillableReason, ["MODEL_FREE", "COUNT_TOKENS"]);
        assert_registry!(CreditAccountStatus, ["OPEN", "CLOSED"]);
        assert_registry!(
            CreditTransactionKind,
            [
                "OPENING_GRANT",
                "PERIODIC_GRANT",
                "MANUAL_ADD",
                "MANUAL_DEDUCT",
                "MANUAL_SET",
                "COST_DEBIT",
            ]
        );
        assert_registry!(
            CreditSettlementStatus,
            ["SETTLED", "PARTIALLY_SETTLED", "UNSETTLED"]
        );
        assert_registry!(CreditReplenishmentMode, ["FIXED_GRANT", "TOP_UP_TO"]);
        assert_registry!(CreditReplenishmentInterval, ["DAILY", "WEEKLY", "MONTHLY"]);
    }
}
