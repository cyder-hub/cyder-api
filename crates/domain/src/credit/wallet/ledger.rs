use uuid::Uuid;

use super::*;
use crate::credit::{
    CreditAdjustmentOperation, CreditTransactionKind, ManagerAmountMicros,
    adjustment_transaction_kind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CreditSource {
    Opening,
    Adjustment(Uuid),
    Request(i64),
    Cycle(i64),
}

/// A draft has no allocated ledger identity and cannot represent zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditTransactionDraft {
    user_id: i64,
    kind: CreditTransactionKind,
    amount_picos: i64,
    source: CreditSource,
    created_at: i64,
}
impl CreditTransactionDraft {
    pub fn try_new(
        user_id: i64,
        kind: CreditTransactionKind,
        amount_picos: i64,
        source: CreditSource,
        created_at: i64,
    ) -> Result<Self, CreditError> {
        positive_id(user_id)?;
        timestamp(created_at)?;
        let valid = match (kind, source) {
            (CreditTransactionKind::OpeningGrant, CreditSource::Opening) => amount_picos > 0,
            (CreditTransactionKind::PeriodicGrant, CreditSource::Cycle(id)) => {
                id > 0 && amount_picos > 0
            }
            (CreditTransactionKind::ManualAdd, CreditSource::Adjustment(_)) => amount_picos > 0,
            (CreditTransactionKind::ManualDeduct, CreditSource::Adjustment(_)) => amount_picos < 0,
            (CreditTransactionKind::ManualSet, CreditSource::Adjustment(_)) => amount_picos != 0,
            (CreditTransactionKind::CostDebit, CreditSource::Request(id)) => {
                id > 0 && amount_picos < 0 && amount_picos != i64::MIN
            }
            _ => false,
        };
        if !valid {
            return Err(CreditError::Invalid("ledger source or signed amount"));
        }
        Ok(Self {
            user_id,
            kind,
            amount_picos,
            source,
            created_at,
        })
    }
    pub const fn user_id(&self) -> i64 {
        self.user_id
    }
    pub const fn kind(&self) -> CreditTransactionKind {
        self.kind
    }
    pub const fn amount_picos(&self) -> i64 {
        self.amount_picos
    }
    pub const fn source(&self) -> CreditSource {
        self.source
    }
    pub const fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn materialize(&self, id: i64) -> Result<CreditTransaction, CreditError> {
        positive_id(id)?;
        Ok(CreditTransaction {
            id,
            draft: self.clone(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditTransaction {
    id: i64,
    draft: CreditTransactionDraft,
}
impl CreditTransaction {
    pub const fn id(&self) -> i64 {
        self.id
    }
    pub fn entry(&self) -> &CreditTransactionDraft {
        &self.draft
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditAdjustmentInput {
    operation_id: Uuid,
    user_id: i64,
    operation: CreditAdjustmentOperation,
    amount_picos: i64,
    reason: String,
}
impl CreditAdjustmentInput {
    pub fn from_micros(
        operation_id: Uuid,
        user_id: i64,
        operation: CreditAdjustmentOperation,
        amount_micros: i64,
        reason: &str,
    ) -> Result<Self, CreditError> {
        Self::from_picos(
            operation_id,
            user_id,
            operation,
            ManagerAmountMicros::try_new(amount_micros)?.to_picos()?,
            reason,
        )
    }
    /// Stored input must still be an exact, independently validated safe micro.
    pub fn from_picos(
        operation_id: Uuid,
        user_id: i64,
        operation: CreditAdjustmentOperation,
        amount_picos: i64,
        reason: &str,
    ) -> Result<Self, CreditError> {
        positive_id(user_id)?;
        ManagerAmountMicros::try_from_picos(amount_picos)?;
        if operation != CreditAdjustmentOperation::SetTo && amount_picos == 0 {
            return Err(CreditError::Invalid("ADD/DEDUCT require a positive input"));
        }
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().take(501).count() > 500 || reason.contains('\0') {
            return Err(CreditError::Invalid("adjustment reason"));
        }
        Ok(Self {
            operation_id,
            user_id,
            operation,
            amount_picos,
            reason: reason.into(),
        })
    }
    pub const fn operation_id(&self) -> Uuid {
        self.operation_id
    }
    pub const fn user_id(&self) -> i64 {
        self.user_id
    }
    pub const fn operation(&self) -> CreditAdjustmentOperation {
        self.operation
    }
    pub const fn requested_amount_picos(&self) -> i64 {
        self.amount_picos
    }
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// Eight persisted columns. The actual delta lives only in its linked ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditAdjustmentReceipt {
    input: CreditAdjustmentInput,
    resulting_available_amount_picos: i64,
    balance_revision: i64,
    created_at: i64,
}
impl CreditAdjustmentReceipt {
    pub fn try_new(
        input: CreditAdjustmentInput,
        resulting_available_amount_picos: i64,
        balance_revision: i64,
        created_at: i64,
    ) -> Result<Self, CreditError> {
        timestamp(created_at)?;
        if balance_revision < 0
            || input.operation == CreditAdjustmentOperation::SetTo
                && input.amount_picos != resulting_available_amount_picos
        {
            return Err(CreditError::Integrity("adjustment receipt result"));
        }
        Ok(Self {
            input,
            resulting_available_amount_picos,
            balance_revision,
            created_at,
        })
    }
    pub fn input(&self) -> &CreditAdjustmentInput {
        &self.input
    }
    pub const fn resulting_available_amount_picos(&self) -> i64 {
        self.resulting_available_amount_picos
    }
    pub const fn balance_revision(&self) -> i64 {
        self.balance_revision
    }
    pub const fn created_at(&self) -> i64 {
        self.created_at
    }

    /// Resolve the first historical result; never apply it to today's wallet.
    pub fn retry_delta(
        &self,
        input: &CreditAdjustmentInput,
        transaction: Option<&CreditTransaction>,
    ) -> Result<i64, CreditError> {
        if &self.input != input {
            return Err(CreditError::Conflict);
        }
        let Some(tx) = transaction.map(CreditTransaction::entry) else {
            return if input.operation == CreditAdjustmentOperation::SetTo
                && self.resulting_available_amount_picos == input.amount_picos
            {
                Ok(0)
            } else {
                Err(CreditError::Integrity("adjustment ledger missing"))
            };
        };
        if tx.user_id != input.user_id
            || tx.source != CreditSource::Adjustment(input.operation_id)
            || tx.kind != adjustment_transaction_kind(input.operation)
            || tx.created_at != self.created_at
        {
            return Err(CreditError::Integrity("adjustment ledger association"));
        }
        let expected = match input.operation {
            CreditAdjustmentOperation::Add => input.amount_picos,
            CreditAdjustmentOperation::Deduct => -input.amount_picos,
            CreditAdjustmentOperation::SetTo => tx.amount_picos,
        };
        if tx.amount_picos != expected
            || i64::try_from(
                i128::from(self.resulting_available_amount_picos) - i128::from(expected),
            )
            .is_err()
        {
            return Err(CreditError::Integrity("adjustment ledger amount"));
        }
        Ok(tx.amount_picos)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletAdjustmentPlan {
    pub wallet: CreditWallet,
    pub receipt: CreditAdjustmentReceipt,
    pub transaction: Option<CreditTransactionDraft>,
}
impl CreditWallet {
    /// Repository callers first look up operation_id, then lock this User wallet.
    pub fn adjust_new(
        &self,
        input: CreditAdjustmentInput,
        now: i64,
    ) -> Result<WalletAdjustmentPlan, CreditError> {
        if input.user_id != self.user_id() {
            return Err(CreditError::Integrity("adjustment owner"));
        }
        let current = self.amounts();
        let delta = match input.operation {
            CreditAdjustmentOperation::Add => input.amount_picos,
            CreditAdjustmentOperation::Deduct => -input.amount_picos,
            CreditAdjustmentOperation::SetTo => {
                i64::try_from(i128::from(input.amount_picos) - i128::from(current.available()))
                    .map_err(|_| CreditError::Overflow)?
            }
        };
        let available = current
            .available()
            .checked_add(delta)
            .ok_or(CreditError::Overflow)?;
        let wallet =
            self.with_amounts(WalletAmounts::try_new(available, current.consumed())?, now)?;
        let transaction = if delta == 0 {
            None
        } else {
            Some(CreditTransactionDraft::try_new(
                self.user_id(),
                adjustment_transaction_kind(input.operation),
                delta,
                CreditSource::Adjustment(input.operation_id),
                now,
            )?)
        };
        let receipt = CreditAdjustmentReceipt::try_new(input, available, wallet.revision(), now)?;
        Ok(WalletAdjustmentPlan {
            wallet,
            receipt,
            transaction,
        })
    }
}
