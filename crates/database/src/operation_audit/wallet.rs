//! Wallet evidence is bound to the receipt built under the account lock. The
//! prepared intent cannot predict a concurrent balance or fabricate a delta.

use super::{
    AuditSummary, AuditedOperation, DatabaseMutationAudit, OperationAuditError, OperationKind,
    OperationTarget,
};
use cyder_domain::credit::{AccountCurrency, CreditAdjustmentReceiptFact};

#[derive(Clone, Debug)]
pub struct DatabaseWalletAdjustmentAudit {
    intent: AuditedOperation,
}

impl DatabaseWalletAdjustmentAudit {
    pub fn new(intent: AuditedOperation) -> Result<Self, OperationAuditError> {
        if intent.kind() != OperationKind::UserWalletAdjust
            || intent.revision().is_some()
            || !matches!(intent.target(), OperationTarget::UserWallet { .. })
            || !matches!(
                intent.summary(),
                AuditSummary::Wallet {
                    amount_picos: 0,
                    ..
                }
            )
        {
            return Err(OperationAuditError::ContractMismatch);
        }
        Ok(Self { intent })
    }

    pub(crate) fn bind_receipt(
        &self,
        user_id: i64,
        currency: AccountCurrency,
        receipt: &CreditAdjustmentReceiptFact,
    ) -> Result<DatabaseMutationAudit, OperationAuditError> {
        let AuditSummary::Wallet {
            operation_id,
            operation,
            requested_amount_picos,
            currency: requested_currency,
            ..
        } = self.intent.summary()
        else {
            return Err(OperationAuditError::ContractMismatch);
        };
        if self.intent.target()
            != &(OperationTarget::UserWallet {
                user_id,
                id: receipt.credit_account_id,
            })
            || *operation_id != receipt.operation_id
            || *operation != receipt.operation
            || *requested_amount_picos != receipt.requested_amount_picos
            || *requested_currency != currency
        {
            return Err(OperationAuditError::ContractMismatch);
        }
        DatabaseMutationAudit::new(AuditedOperation::new(
            self.intent.id(),
            self.intent.actor().clone(),
            self.intent.kind(),
            self.intent.target().clone(),
            AuditSummary::Wallet {
                operation_id: receipt.operation_id,
                operation: receipt.operation,
                requested_amount_picos: receipt.requested_amount_picos,
                amount_picos: receipt.applied_delta_picos,
                currency,
            },
            self.intent.occurred_at(),
            Some(receipt.balance_revision),
            self.intent.links().clone(),
        )?)
    }
}
