use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use super::*;
use crate::credit::{
    CreditAdjustmentOperation, CreditTransactionKind, ManagerAmountMicros,
    adjustment_transaction_kind,
};
use crate::request_evidence::v22::WalletSettlementStatusV22;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CreditSourceV2 {
    Opening,
    Adjustment(Uuid),
    Request(i64),
    Cycle(i64),
}

/// A draft has no allocated ledger identity and cannot represent zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditTransactionDraftV2 {
    user_id: i64,
    kind: CreditTransactionKind,
    amount_picos: i64,
    source: CreditSourceV2,
    created_at: i64,
}
impl CreditTransactionDraftV2 {
    pub fn try_new(
        user_id: i64,
        kind: CreditTransactionKind,
        amount_picos: i64,
        source: CreditSourceV2,
        created_at: i64,
    ) -> Result<Self, CreditErrorV2> {
        positive_id(user_id)?;
        timestamp(created_at)?;
        let valid = match (kind, source) {
            (CreditTransactionKind::OpeningGrant, CreditSourceV2::Opening) => amount_picos > 0,
            (CreditTransactionKind::PeriodicGrant, CreditSourceV2::Cycle(id)) => {
                id > 0 && amount_picos > 0
            }
            (CreditTransactionKind::ManualAdd, CreditSourceV2::Adjustment(_)) => amount_picos > 0,
            (CreditTransactionKind::ManualDeduct, CreditSourceV2::Adjustment(_)) => {
                amount_picos < 0
            }
            (CreditTransactionKind::ManualSet, CreditSourceV2::Adjustment(_)) => amount_picos != 0,
            (CreditTransactionKind::CostDebit, CreditSourceV2::Request(id)) => {
                id > 0 && amount_picos < 0 && amount_picos != i64::MIN
            }
            _ => false,
        };
        if !valid {
            return Err(CreditErrorV2::Invalid("ledger source or signed amount"));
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
    pub const fn source(&self) -> CreditSourceV2 {
        self.source
    }
    pub const fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn materialize(&self, id: i64) -> Result<CreditTransactionV2, CreditErrorV2> {
        positive_id(id)?;
        Ok(CreditTransactionV2 {
            id,
            draft: self.clone(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditTransactionV2 {
    id: i64,
    draft: CreditTransactionDraftV2,
}
impl CreditTransactionV2 {
    pub const fn id(&self) -> i64 {
        self.id
    }
    pub fn entry(&self) -> &CreditTransactionDraftV2 {
        &self.draft
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditAdjustmentInputV2 {
    operation_id: Uuid,
    user_id: i64,
    operation: CreditAdjustmentOperation,
    amount_picos: i64,
    reason: String,
}
impl CreditAdjustmentInputV2 {
    pub fn from_micros(
        operation_id: Uuid,
        user_id: i64,
        operation: CreditAdjustmentOperation,
        amount_micros: i64,
        reason: &str,
    ) -> Result<Self, CreditErrorV2> {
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
    ) -> Result<Self, CreditErrorV2> {
        positive_id(user_id)?;
        ManagerAmountMicros::try_from_picos(amount_picos)?;
        if operation != CreditAdjustmentOperation::SetTo && amount_picos == 0 {
            return Err(CreditErrorV2::Invalid(
                "ADD/DEDUCT require a positive input",
            ));
        }
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().take(501).count() > 500 || reason.contains('\0') {
            return Err(CreditErrorV2::Invalid("adjustment reason"));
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
pub struct CreditAdjustmentReceiptV2 {
    input: CreditAdjustmentInputV2,
    resulting_available_amount_picos: i64,
    balance_revision: i64,
    created_at: i64,
}
impl CreditAdjustmentReceiptV2 {
    pub fn try_new(
        input: CreditAdjustmentInputV2,
        resulting_available_amount_picos: i64,
        balance_revision: i64,
        created_at: i64,
    ) -> Result<Self, CreditErrorV2> {
        timestamp(created_at)?;
        if balance_revision < 0
            || input.operation == CreditAdjustmentOperation::SetTo
                && input.amount_picos != resulting_available_amount_picos
        {
            return Err(CreditErrorV2::Integrity("adjustment receipt result"));
        }
        Ok(Self {
            input,
            resulting_available_amount_picos,
            balance_revision,
            created_at,
        })
    }
    pub fn input(&self) -> &CreditAdjustmentInputV2 {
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
        input: &CreditAdjustmentInputV2,
        transaction: Option<&CreditTransactionV2>,
    ) -> Result<i64, CreditErrorV2> {
        if &self.input != input {
            return Err(CreditErrorV2::Conflict);
        }
        let Some(tx) = transaction.map(CreditTransactionV2::entry) else {
            return if input.operation == CreditAdjustmentOperation::SetTo
                && self.resulting_available_amount_picos == input.amount_picos
            {
                Ok(0)
            } else {
                Err(CreditErrorV2::Integrity("adjustment ledger missing"))
            };
        };
        if tx.user_id != input.user_id
            || tx.source != CreditSourceV2::Adjustment(input.operation_id)
            || tx.kind != adjustment_transaction_kind(input.operation)
            || tx.created_at != self.created_at
        {
            return Err(CreditErrorV2::Integrity("adjustment ledger association"));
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
            return Err(CreditErrorV2::Integrity("adjustment ledger amount"));
        }
        Ok(tx.amount_picos)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletAdjustmentPlanV2 {
    pub wallet: CreditWalletV2,
    pub receipt: CreditAdjustmentReceiptV2,
    pub transaction: Option<CreditTransactionDraftV2>,
}
impl CreditWalletV2 {
    /// Repository callers first look up operation_id, then lock this User wallet.
    pub fn adjust_new(
        &self,
        input: CreditAdjustmentInputV2,
        now: i64,
    ) -> Result<WalletAdjustmentPlanV2, CreditErrorV2> {
        if input.user_id != self.user_id() {
            return Err(CreditErrorV2::Integrity("adjustment owner"));
        }
        let current = self.amounts();
        let delta = match input.operation {
            CreditAdjustmentOperation::Add => input.amount_picos,
            CreditAdjustmentOperation::Deduct => -input.amount_picos,
            CreditAdjustmentOperation::SetTo => {
                i64::try_from(i128::from(input.amount_picos) - i128::from(current.available()))
                    .map_err(|_| CreditErrorV2::Overflow)?
            }
        };
        let available = current
            .available()
            .checked_add(delta)
            .ok_or(CreditErrorV2::Overflow)?;
        let wallet = self.reconcile(
            WalletAmountsV2::try_new(
                available,
                current.consumed(),
                current.unknown_exposure_count(),
            )?,
            now,
        )?;
        let transaction = if delta == 0 {
            None
        } else {
            Some(CreditTransactionDraftV2::try_new(
                self.user_id(),
                adjustment_transaction_kind(input.operation),
                delta,
                CreditSourceV2::Adjustment(input.operation_id),
                now,
            )?)
        };
        let receipt = CreditAdjustmentReceiptV2::try_new(input, available, wallet.revision(), now)?;
        Ok(WalletAdjustmentPlanV2 {
            wallet,
            receipt,
            transaction,
        })
    }
}

/// Exact bounded summaries from authoritative rows; associations to receipts
/// and cycles are validated by their own readers. No revision is inferred here.
pub fn rebuild_wallet_v2(
    current: &CreditWalletV2,
    transactions: &[CreditTransactionV2],
    requests: &[RequestWalletPostingV2],
    now: i64,
) -> Result<CreditWalletV2, CreditErrorV2> {
    let mut ids = HashSet::new();
    let mut sources = HashSet::new();
    let mut request_debits = HashMap::new();
    let mut available = 0_i128;
    let mut consumed = 0_i128;
    for t in transactions {
        let e = t.entry();
        if e.user_id != current.user_id()
            || !ids.insert(t.id())
            || e.source != CreditSourceV2::Opening && !sources.insert(e.source)
        {
            return Err(CreditErrorV2::Integrity("duplicate or foreign ledger"));
        }
        available = available
            .checked_add(i128::from(e.amount_picos))
            .ok_or(CreditErrorV2::Overflow)?;
        if let CreditSourceV2::Request(id) = e.source {
            let debit = e
                .amount_picos
                .checked_neg()
                .ok_or(CreditErrorV2::Overflow)?;
            consumed = consumed
                .checked_add(i128::from(debit))
                .ok_or(CreditErrorV2::Overflow)?;
            request_debits.insert(id, debit);
        }
    }
    let mut request_ids = HashSet::new();
    let mut unknown = 0_i64;
    for r in requests {
        if r.user_id != current.user_id() || !request_ids.insert(r.record_id) {
            return Err(CreditErrorV2::Integrity("duplicate or foreign request"));
        }
        let posted = request_debits.remove(&r.record_id).unwrap_or(0);
        if posted != r.amount_picos {
            return Err(CreditErrorV2::Integrity("request debit mismatch"));
        }
        if matches!(
            r.status,
            WalletSettlementStatusV22::PartiallySettled | WalletSettlementStatusV22::Unsettled
        ) {
            unknown = unknown.checked_add(1).ok_or(CreditErrorV2::Overflow)?;
        }
    }
    if !request_debits.is_empty() {
        return Err(CreditErrorV2::Integrity("request fact missing"));
    }
    current.reconcile(
        WalletAmountsV2::try_new(
            i64::try_from(available).map_err(|_| CreditErrorV2::Overflow)?,
            i64::try_from(consumed).map_err(|_| CreditErrorV2::Overflow)?,
            unknown,
        )?,
        now,
    )
}
