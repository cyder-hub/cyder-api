use thiserror::Error;
use uuid::Uuid;

use super::{
    CreditAdjustmentOperation, CreditAmountError, CreditBalanceProjection, CreditSettlementStatus,
    CreditTransactionKind, ManagerAmountMicros,
};

pub const MAX_CREDIT_REASON_SCALARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditAdjustmentReceiptFact {
    pub operation_id: Uuid,
    pub credit_account_id: i64,
    pub operation: CreditAdjustmentOperation,
    pub requested_amount_picos: i64,
    pub applied_delta_picos: i64,
    pub resulting_available_amount_picos: i64,
    pub balance_revision: i64,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditLedgerEntry {
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
    pub manager_operation_id: Option<Uuid>,
    pub request_record_id: Option<i64>,
    pub replenishment_cycle_id: Option<i64>,
    pub created_at: i64,
}

impl CreditLedgerEntry {
    pub fn validate(&self) -> Result<(), CreditLedgerError> {
        if self.created_at < 0 {
            return Err(CreditLedgerError::NegativeTimestamp);
        }
        if self.request_record_id.is_some_and(|value| value <= 0)
            || self.replenishment_cycle_id.is_some_and(|value| value <= 0)
        {
            return Err(CreditLedgerError::InvalidTransactionShape);
        }
        let source_shape = (
            self.manager_operation_id.is_some(),
            self.request_record_id.is_some(),
            self.replenishment_cycle_id.is_some(),
        );
        let valid = match self.kind {
            CreditTransactionKind::OpeningGrant => {
                self.amount_picos > 0 && source_shape == (false, false, false)
            }
            CreditTransactionKind::PeriodicGrant => {
                self.amount_picos > 0 && source_shape == (false, false, true)
            }
            CreditTransactionKind::ManualAdd => {
                self.amount_picos > 0 && source_shape == (true, false, false)
            }
            CreditTransactionKind::ManualDeduct => {
                self.amount_picos < 0 && source_shape == (true, false, false)
            }
            CreditTransactionKind::ManualSet => {
                self.amount_picos != 0 && source_shape == (true, false, false)
            }
            CreditTransactionKind::CostDebit => {
                self.amount_picos < 0 && source_shape == (false, true, false)
            }
        };
        if valid {
            Ok(())
        } else {
            Err(CreditLedgerError::InvalidTransactionShape)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditAdjustmentPlan {
    pub receipt: CreditAdjustmentReceiptFact,
    pub transaction: Option<CreditLedgerEntry>,
}

impl CreditAdjustmentPlan {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        credit_account_id: i64,
        operation_id: Uuid,
        operation: CreditAdjustmentOperation,
        amount: ManagerAmountMicros,
        reason: &str,
        current: CreditBalanceProjection,
        balance_revision: i64,
        created_at: i64,
    ) -> Result<Self, CreditLedgerError> {
        if credit_account_id <= 0 {
            return Err(CreditLedgerError::InvalidAccountId);
        }
        if balance_revision < 0 {
            return Err(CreditLedgerError::InvalidBalanceRevision);
        }
        if created_at < 0 {
            return Err(CreditLedgerError::NegativeTimestamp);
        }
        let reason = canonical_credit_reason(reason)?;
        let requested_amount_picos = amount.to_picos()?;
        let outcome = operation.apply(current.available_amount_picos, amount)?;
        let transaction = (outcome.delta_picos != 0).then(|| CreditLedgerEntry {
            kind: adjustment_transaction_kind(operation),
            amount_picos: outcome.delta_picos,
            manager_operation_id: Some(operation_id),
            request_record_id: None,
            replenishment_cycle_id: None,
            created_at,
        });
        if let Some(transaction) = &transaction {
            transaction.validate()?;
        }
        let next_revision = balance_revision
            .checked_add(i64::from(transaction.is_some()))
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
        Ok(Self {
            receipt: CreditAdjustmentReceiptFact {
                operation_id,
                credit_account_id,
                operation,
                requested_amount_picos,
                applied_delta_picos: outcome.delta_picos,
                resulting_available_amount_picos: outcome.resulting_amount_picos,
                balance_revision: next_revision,
                reason,
                created_at,
            },
            transaction,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditSettlementProjectionEntry {
    pub status: CreditSettlementStatus,
    pub converted_amount_picos: Option<i64>,
}

impl CreditSettlementProjectionEntry {
    pub fn validate(self) -> Result<(), CreditLedgerError> {
        let valid = match self.status {
            CreditSettlementStatus::Settled | CreditSettlementStatus::PartiallySettled => self
                .converted_amount_picos
                .is_some_and(|amount| amount >= 0),
            CreditSettlementStatus::Unsettled => self.converted_amount_picos.is_none(),
        };
        if valid {
            Ok(())
        } else {
            Err(CreditLedgerError::InvalidSettlementShape)
        }
    }

    pub const fn has_transaction(self) -> bool {
        matches!(self.converted_amount_picos, Some(amount) if amount > 0)
    }

    pub const fn adds_unknown_exposure(self) -> bool {
        matches!(
            self.status,
            CreditSettlementStatus::PartiallySettled | CreditSettlementStatus::Unsettled
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RebuiltCreditBalanceProjection {
    pub revision: i64,
    pub available_amount_picos: i64,
    pub consumed_amount_picos: i64,
    pub unknown_exposure_count: u64,
}

pub fn rebuild_credit_balance(
    transactions: &[CreditLedgerEntry],
    settlements: &[CreditSettlementProjectionEntry],
) -> Result<RebuiltCreditBalanceProjection, CreditLedgerError> {
    let mut available = 0_i128;
    let mut consumed = 0_i128;
    for transaction in transactions {
        transaction.validate()?;
        available = available
            .checked_add(i128::from(transaction.amount_picos))
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
        if transaction.kind == CreditTransactionKind::CostDebit {
            consumed = consumed
                .checked_add(
                    i128::from(transaction.amount_picos)
                        .checked_abs()
                        .ok_or(CreditAmountError::ArithmeticOverflow)?,
                )
                .ok_or(CreditAmountError::ArithmeticOverflow)?;
        }
    }

    let mut unknown_exposure_count = 0_u64;
    let mut settlement_without_transaction_count = 0_usize;
    for settlement in settlements.iter().copied() {
        settlement.validate()?;
        unknown_exposure_count = unknown_exposure_count
            .checked_add(u64::from(settlement.adds_unknown_exposure()))
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
        settlement_without_transaction_count = settlement_without_transaction_count
            .checked_add(usize::from(!settlement.has_transaction()))
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
    }

    let revision = transactions
        .len()
        .checked_add(settlement_without_transaction_count)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(CreditAmountError::ArithmeticOverflow)?;
    Ok(RebuiltCreditBalanceProjection {
        revision,
        available_amount_picos: i64::try_from(available)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        consumed_amount_picos: i64::try_from(consumed)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        unknown_exposure_count,
    })
}

pub fn parse_credit_operation_id(value: &str) -> Result<Uuid, CreditLedgerError> {
    let operation_id = Uuid::parse_str(value).map_err(|_| CreditLedgerError::InvalidOperationId)?;
    if operation_id.hyphenated().to_string() == value {
        Ok(operation_id)
    } else {
        Err(CreditLedgerError::InvalidOperationId)
    }
}

pub fn canonical_credit_reason(value: &str) -> Result<String, CreditLedgerError> {
    let value = value.trim();
    if (1..=MAX_CREDIT_REASON_SCALARS).contains(&value.chars().count()) {
        Ok(value.to_string())
    } else {
        Err(CreditLedgerError::InvalidReason)
    }
}

pub const fn adjustment_transaction_kind(
    operation: CreditAdjustmentOperation,
) -> CreditTransactionKind {
    match operation {
        CreditAdjustmentOperation::Add => CreditTransactionKind::ManualAdd,
        CreditAdjustmentOperation::Deduct => CreditTransactionKind::ManualDeduct,
        CreditAdjustmentOperation::SetTo => CreditTransactionKind::ManualSet,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditLedgerError {
    #[error("credit account ID must be positive")]
    InvalidAccountId,
    #[error("credit operation ID must be a canonical lowercase hyphenated UUID")]
    InvalidOperationId,
    #[error("credit adjustment reason must contain 1 to 500 Unicode scalar values after trimming")]
    InvalidReason,
    #[error("balance revision must be non-negative")]
    InvalidBalanceRevision,
    #[error("credit timestamp must be non-negative")]
    NegativeTimestamp,
    #[error("credit transaction kind, signed amount, and source shape disagree")]
    InvalidTransactionShape,
    #[error("credit settlement status and converted amount shape disagree")]
    InvalidSettlementShape,
    #[error(transparent)]
    Amount(#[from] CreditAmountError),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn balance(available_amount_picos: i64) -> CreditBalanceProjection {
        CreditBalanceProjection {
            available_amount_picos,
            consumed_amount_picos: 0,
            unknown_exposure_count: 0,
        }
    }

    #[test]
    fn adjustment_builds_terminal_receipt_and_only_nonzero_transaction() {
        let operation_id = Uuid::parse_str("123e4567-e89b-42d3-a456-426614174000").unwrap();
        let set = CreditAdjustmentPlan::build(
            7,
            operation_id,
            CreditAdjustmentOperation::SetTo,
            ManagerAmountMicros::try_new(0).unwrap(),
            "  stop spend  ",
            balance(2_000_000),
            4,
            10,
        )
        .unwrap();
        assert_eq!(set.receipt.requested_amount_picos, 0);
        assert_eq!(set.receipt.applied_delta_picos, -2_000_000);
        assert_eq!(set.receipt.resulting_available_amount_picos, 0);
        assert_eq!(set.receipt.balance_revision, 5);
        assert_eq!(set.receipt.reason, "stop spend");
        assert_eq!(
            set.transaction.unwrap().kind,
            CreditTransactionKind::ManualSet
        );

        let no_op = CreditAdjustmentPlan::build(
            7,
            operation_id,
            CreditAdjustmentOperation::SetTo,
            ManagerAmountMicros::try_new(0).unwrap(),
            "already stopped",
            balance(0),
            5,
            11,
        )
        .unwrap();
        assert_eq!(no_op.receipt.balance_revision, 5);
        assert!(no_op.transaction.is_none());
    }

    #[test]
    fn canonical_operation_id_reason_and_requested_amount_are_strict() {
        assert!(parse_credit_operation_id("123e4567-e89b-42d3-a456-426614174000").is_ok());
        for invalid in [
            "123E4567-E89B-42D3-A456-426614174000",
            "123e4567e89b42d3a456426614174000",
            "not-a-uuid",
        ] {
            assert_eq!(
                parse_credit_operation_id(invalid),
                Err(CreditLedgerError::InvalidOperationId)
            );
        }
        assert_eq!(canonical_credit_reason("  repair  ").unwrap(), "repair");
        assert_eq!(
            canonical_credit_reason(&"界".repeat(501)),
            Err(CreditLedgerError::InvalidReason)
        );
    }

    #[test]
    fn transaction_sources_are_closed_and_single_directional() {
        let operation_id = Uuid::parse_str("123e4567-e89b-42d3-a456-426614174000").unwrap();
        let valid = CreditLedgerEntry {
            kind: CreditTransactionKind::ManualAdd,
            amount_picos: 1,
            manager_operation_id: Some(operation_id),
            request_record_id: None,
            replenishment_cycle_id: None,
            created_at: 1,
        };
        assert_eq!(valid.validate(), Ok(()));
        assert_eq!(
            CreditLedgerEntry {
                request_record_id: Some(2),
                ..valid.clone()
            }
            .validate(),
            Err(CreditLedgerError::InvalidTransactionShape)
        );
        assert_eq!(
            CreditLedgerEntry {
                amount_picos: 0,
                ..valid
            }
            .validate(),
            Err(CreditLedgerError::InvalidTransactionShape)
        );
        assert_eq!(
            CreditLedgerEntry {
                kind: CreditTransactionKind::CostDebit,
                amount_picos: -1,
                manager_operation_id: None,
                request_record_id: Some(0),
                replenishment_cycle_id: None,
                created_at: 1,
            }
            .validate(),
            Err(CreditLedgerError::InvalidTransactionShape)
        );
    }

    #[test]
    fn rebuild_uses_checked_signed_math_and_terminal_revision_formula() {
        let transactions = [
            CreditLedgerEntry {
                kind: CreditTransactionKind::OpeningGrant,
                amount_picos: 20,
                manager_operation_id: None,
                request_record_id: None,
                replenishment_cycle_id: None,
                created_at: 1,
            },
            CreditLedgerEntry {
                kind: CreditTransactionKind::CostDebit,
                amount_picos: -7,
                manager_operation_id: None,
                request_record_id: Some(9),
                replenishment_cycle_id: None,
                created_at: 2,
            },
        ];
        let settlements = [
            CreditSettlementProjectionEntry {
                status: CreditSettlementStatus::Settled,
                converted_amount_picos: Some(7),
            },
            CreditSettlementProjectionEntry {
                status: CreditSettlementStatus::PartiallySettled,
                converted_amount_picos: Some(0),
            },
            CreditSettlementProjectionEntry {
                status: CreditSettlementStatus::Unsettled,
                converted_amount_picos: None,
            },
        ];
        assert_eq!(
            rebuild_credit_balance(&transactions, &settlements).unwrap(),
            RebuiltCreditBalanceProjection {
                revision: 4,
                available_amount_picos: 13,
                consumed_amount_picos: 7,
                unknown_exposure_count: 2,
            }
        );
        let online = CreditBalanceProjection::default()
            .apply_transaction(CreditTransactionKind::OpeningGrant, 20)
            .unwrap()
            .apply_transaction(CreditTransactionKind::CostDebit, -7)
            .unwrap()
            .add_unknown_exposure()
            .unwrap()
            .add_unknown_exposure()
            .unwrap();
        let rebuilt = rebuild_credit_balance(&transactions, &settlements).unwrap();
        assert_eq!(
            rebuilt.available_amount_picos,
            online.available_amount_picos
        );
        assert_eq!(rebuilt.consumed_amount_picos, online.consumed_amount_picos);
        assert_eq!(
            rebuilt.unknown_exposure_count,
            online.unknown_exposure_count
        );
    }

    #[test]
    fn rebuild_rejects_i64_projection_overflow() {
        let transactions = [
            CreditLedgerEntry {
                kind: CreditTransactionKind::OpeningGrant,
                amount_picos: i64::MAX,
                manager_operation_id: None,
                request_record_id: None,
                replenishment_cycle_id: None,
                created_at: 1,
            },
            CreditLedgerEntry {
                kind: CreditTransactionKind::ManualAdd,
                amount_picos: 1,
                manager_operation_id: Some(
                    Uuid::parse_str("123e4567-e89b-42d3-a456-426614174000").unwrap(),
                ),
                request_record_id: None,
                replenishment_cycle_id: None,
                created_at: 2,
            },
        ];
        assert_eq!(
            rebuild_credit_balance(&transactions, &[]),
            Err(CreditLedgerError::Amount(
                CreditAmountError::ArithmeticOverflow
            ))
        );
    }
}
