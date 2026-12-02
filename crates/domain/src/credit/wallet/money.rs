use super::*;
use crate::credit::AccountCurrency;
use crate::request_evidence::facts::WalletSettlementStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalletAmounts {
    available: i64,
    consumed: i64,
}
impl WalletAmounts {
    pub fn try_new(available: i64, consumed: i64) -> Result<Self, CreditError> {
        if consumed < 0 {
            return Err(CreditError::Invalid("negative wallet summary"));
        }
        Ok(Self {
            available,
            consumed,
        })
    }
    pub const fn available(self) -> i64 {
        self.available
    }
    pub const fn consumed(self) -> i64 {
        self.consumed
    }
}

/// Six persisted wallet columns; balance and consumed cost are ordinary DB facts.
/// User and currency have no mutation path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditWallet {
    user_id: i64,
    currency: AccountCurrency,
    amounts: WalletAmounts,
    revision: i64,
    updated_at: i64,
}
impl CreditWallet {
    pub fn try_new(
        user_id: i64,
        currency: AccountCurrency,
        amounts: WalletAmounts,
        revision: i64,
        updated_at: i64,
    ) -> Result<Self, CreditError> {
        positive_id(user_id)?;
        timestamp(updated_at)?;
        if revision < 0 {
            return Err(CreditError::Invalid("wallet revision"));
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
    pub const fn amounts(&self) -> WalletAmounts {
        self.amounts
    }
    pub const fn revision(&self) -> i64 {
        self.revision
    }
    pub const fn updated_at(&self) -> i64 {
        self.updated_at
    }

    pub(super) fn with_amounts(
        &self,
        authoritative: WalletAmounts,
        now: i64,
    ) -> Result<Self, CreditError> {
        timestamp(now)?;
        if now < self.updated_at {
            return Err(CreditError::Invalid("wallet time regressed"));
        }
        if authoritative == self.amounts {
            return Ok(self.clone());
        }
        Ok(Self {
            amounts: authoritative,
            revision: self.revision.checked_add(1).ok_or(CreditError::Overflow)?,
            updated_at: now,
            ..self.clone()
        })
    }
    pub(super) fn grant(&self, amount: i64, now: i64) -> Result<Self, CreditError> {
        if amount < 0 {
            return Err(CreditError::Invalid("negative grant"));
        }
        self.with_amounts(
            WalletAmounts {
                available: self
                    .amounts
                    .available
                    .checked_add(amount)
                    .ok_or(CreditError::Overflow)?,
                ..self.amounts
            },
            now,
        )
    }

    /// Called once for a new whole request inside its terminal transaction.
    /// Retry deduplication belongs to the immutable request/ledger repository.
    pub fn settle_request(
        &self,
        request: RequestWalletPosting,
        now: i64,
    ) -> Result<WalletPostingPlan, CreditError> {
        if request.user_id != self.user_id {
            return Err(CreditError::Integrity("request owner"));
        }
        let a = self.amounts;
        let amounts = WalletAmounts {
            available: a
                .available
                .checked_sub(request.amount_picos)
                .ok_or(CreditError::Overflow)?,
            consumed: a
                .consumed
                .checked_add(request.amount_picos)
                .ok_or(CreditError::Overflow)?,
        };
        let wallet = self.with_amounts(amounts, now)?;
        let transaction = if request.amount_picos > 0 {
            Some(CreditTransactionDraft::try_new(
                self.user_id,
                crate::credit::CreditTransactionKind::CostDebit,
                -request.amount_picos,
                CreditSource::Request(request.record_id),
                now,
            )?)
        } else {
            None
        };
        Ok(WalletPostingPlan {
            wallet,
            transaction,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestWalletPosting {
    pub(super) user_id: i64,
    pub(super) record_id: i64,
    pub(super) amount_picos: i64,
}
impl RequestWalletPosting {
    pub fn try_new(
        user_id: i64,
        record_id: i64,
        status: WalletSettlementStatus,
        amount_picos: i64,
    ) -> Result<Self, CreditError> {
        positive_id(user_id)?;
        positive_id(record_id)?;
        if amount_picos < 0
            || matches!(
                status,
                WalletSettlementStatus::NotRequired | WalletSettlementStatus::Unsettled
            ) && amount_picos != 0
        {
            return Err(CreditError::Invalid("request wallet posting"));
        }
        Ok(Self {
            user_id,
            record_id,
            amount_picos,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletPostingPlan {
    pub wallet: CreditWallet,
    pub transaction: Option<CreditTransactionDraft>,
}
