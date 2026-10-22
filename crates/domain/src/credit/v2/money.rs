use super::*;
use crate::{credit::AccountCurrency, request_evidence::v22::WalletSettlementStatusV22};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalletAmountsV2 {
    available: i64,
    consumed: i64,
    unknown_exposure_count: i64,
}
impl WalletAmountsV2 {
    pub fn try_new(
        available: i64,
        consumed: i64,
        unknown_exposure_count: i64,
    ) -> Result<Self, CreditErrorV2> {
        if consumed < 0 || unknown_exposure_count < 0 {
            return Err(CreditErrorV2::Invalid("negative wallet summary"));
        }
        Ok(Self {
            available,
            consumed,
            unknown_exposure_count,
        })
    }
    pub const fn available(self) -> i64 {
        self.available
    }
    pub const fn consumed(self) -> i64 {
        self.consumed
    }
    pub const fn unknown_exposure_count(self) -> i64 {
        self.unknown_exposure_count
    }
}

/// Seven persisted wallet columns, with the three summaries grouped in memory.
/// User and currency have no mutation path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditWalletV2 {
    user_id: i64,
    currency: AccountCurrency,
    amounts: WalletAmountsV2,
    revision: i64,
    updated_at: i64,
}
impl CreditWalletV2 {
    pub fn try_new(
        user_id: i64,
        currency: AccountCurrency,
        amounts: WalletAmountsV2,
        revision: i64,
        updated_at: i64,
    ) -> Result<Self, CreditErrorV2> {
        positive_id(user_id)?;
        timestamp(updated_at)?;
        if revision < 0 {
            return Err(CreditErrorV2::Invalid("wallet revision"));
        }
        Ok(Self {
            user_id,
            currency,
            amounts,
            revision,
            updated_at,
        })
    }
    pub const fn user_id(&self) -> i64 {
        self.user_id
    }
    pub const fn currency(&self) -> AccountCurrency {
        self.currency
    }
    pub const fn amounts(&self) -> WalletAmountsV2 {
        self.amounts
    }
    pub const fn revision(&self) -> i64 {
        self.revision
    }
    pub const fn updated_at(&self) -> i64 {
        self.updated_at
    }

    /// Rebuilds use the current wallet revision, never a ledger-row count.
    pub fn reconcile(
        &self,
        authoritative: WalletAmountsV2,
        now: i64,
    ) -> Result<Self, CreditErrorV2> {
        timestamp(now)?;
        if now < self.updated_at {
            return Err(CreditErrorV2::Invalid("wallet time regressed"));
        }
        if authoritative == self.amounts {
            return Ok(self.clone());
        }
        Ok(Self {
            amounts: authoritative,
            revision: self
                .revision
                .checked_add(1)
                .ok_or(CreditErrorV2::Overflow)?,
            updated_at: now,
            ..self.clone()
        })
    }
    pub(super) fn grant(&self, amount: i64, now: i64) -> Result<Self, CreditErrorV2> {
        if amount < 0 {
            return Err(CreditErrorV2::Invalid("negative grant"));
        }
        self.reconcile(
            WalletAmountsV2 {
                available: self
                    .amounts
                    .available
                    .checked_add(amount)
                    .ok_or(CreditErrorV2::Overflow)?,
                ..self.amounts
            },
            now,
        )
    }

    /// Called once for a new whole request inside its terminal transaction.
    /// Retry deduplication belongs to the immutable request/ledger repository.
    pub fn settle_request(
        &self,
        request: RequestWalletPostingV2,
        now: i64,
    ) -> Result<WalletPostingPlanV2, CreditErrorV2> {
        if request.user_id != self.user_id {
            return Err(CreditErrorV2::Integrity("request owner"));
        }
        let a = self.amounts;
        let uncertain = matches!(
            request.status,
            WalletSettlementStatusV22::PartiallySettled | WalletSettlementStatusV22::Unsettled
        );
        let amounts = WalletAmountsV2 {
            available: a
                .available
                .checked_sub(request.amount_picos)
                .ok_or(CreditErrorV2::Overflow)?,
            consumed: a
                .consumed
                .checked_add(request.amount_picos)
                .ok_or(CreditErrorV2::Overflow)?,
            unknown_exposure_count: a
                .unknown_exposure_count
                .checked_add(i64::from(uncertain))
                .ok_or(CreditErrorV2::Overflow)?,
        };
        let wallet = self.reconcile(amounts, now)?;
        let transaction = if request.amount_picos > 0 {
            Some(CreditTransactionDraftV2::try_new(
                self.user_id,
                crate::credit::CreditTransactionKind::CostDebit,
                -request.amount_picos,
                CreditSourceV2::Request(request.record_id),
                now,
            )?)
        } else {
            None
        };
        Ok(WalletPostingPlanV2 {
            wallet,
            transaction,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestWalletPostingV2 {
    pub(super) user_id: i64,
    pub(super) record_id: i64,
    pub(super) status: WalletSettlementStatusV22,
    pub(super) amount_picos: i64,
}
impl RequestWalletPostingV2 {
    pub fn try_new(
        user_id: i64,
        record_id: i64,
        status: WalletSettlementStatusV22,
        amount_picos: i64,
    ) -> Result<Self, CreditErrorV2> {
        positive_id(user_id)?;
        positive_id(record_id)?;
        if amount_picos < 0
            || matches!(
                status,
                WalletSettlementStatusV22::NotRequired | WalletSettlementStatusV22::Unsettled
            ) && amount_picos != 0
        {
            return Err(CreditErrorV2::Invalid("request wallet posting"));
        }
        Ok(Self {
            user_id,
            record_id,
            status,
            amount_picos,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletPostingPlanV2 {
    pub wallet: CreditWalletV2,
    pub transaction: Option<CreditTransactionDraftV2>,
}
