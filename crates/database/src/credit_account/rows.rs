use cyder_domain::credit::{
    AccountCurrency, CreditAdjustmentOperation, CreditTransactionKind, wallet::*,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use std::str::FromStr;
use uuid::Uuid;

#[derive(Clone, Debug, QueryableByName)]
pub struct WalletRow {
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Text)]
    pub currency_code: String,
    #[diesel(sql_type=BigInt)]
    pub available_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub consumed_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub revision: i64,
    #[diesel(sql_type=BigInt)]
    pub updated_at: i64,
}
impl WalletRow {
    pub fn decode(self) -> Result<CreditWallet, CreditError> {
        CreditWallet::try_new(
            self.user_id,
            AccountCurrency::from_str(&self.currency_code)
                .map_err(|_| CreditError::Integrity("wallet currency"))?,
            WalletAmounts::try_new(self.available_amount_picos, self.consumed_amount_picos)?,
            self.revision,
            self.updated_at,
        )
        .map_err(|_| CreditError::Integrity("stored wallet"))
    }
}
#[derive(Clone, Debug, QueryableByName)]
pub struct ReceiptRow {
    #[diesel(sql_type=Text)]
    pub operation_id: String,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Text)]
    pub operation: String,
    #[diesel(sql_type=BigInt)]
    pub requested_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub resulting_available_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub balance_revision: i64,
    #[diesel(sql_type=Text)]
    pub reason: String,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
}
pub(super) fn operation_name(op: CreditAdjustmentOperation) -> &'static str {
    match op {
        CreditAdjustmentOperation::Add => "ADD",
        CreditAdjustmentOperation::Deduct => "DEDUCT",
        CreditAdjustmentOperation::SetTo => "SET_TO",
    }
}
impl ReceiptRow {
    pub fn decode(self) -> Result<CreditAdjustmentReceipt, CreditError> {
        let operation = match self.operation.as_str() {
            "ADD" => CreditAdjustmentOperation::Add,
            "DEDUCT" => CreditAdjustmentOperation::Deduct,
            "SET_TO" => CreditAdjustmentOperation::SetTo,
            _ => return Err(CreditError::Integrity("receipt operation")),
        };
        let id = Uuid::parse_str(&self.operation_id)
            .map_err(|_| CreditError::Integrity("receipt UUID"))?;
        if id.hyphenated().to_string() != self.operation_id {
            return Err(CreditError::Integrity("noncanonical receipt UUID"));
        }
        let input = CreditAdjustmentInput::from_picos(
            id,
            self.user_id,
            operation,
            self.requested_amount_picos,
            &self.reason,
        )
        .map_err(|_| CreditError::Integrity("stored receipt input"))?;
        if input.reason() != self.reason {
            return Err(CreditError::Integrity("noncanonical receipt reason"));
        }
        CreditAdjustmentReceipt::try_new(
            input,
            self.resulting_available_amount_picos,
            self.balance_revision,
            self.created_at,
        )
    }
}
#[derive(Clone, Debug, QueryableByName)]
pub struct TransactionRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Text)]
    pub kind: String,
    #[diesel(sql_type=BigInt)]
    pub amount_picos: i64,
    #[diesel(sql_type=Nullable<Text>)]
    pub adjustment_operation_id: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub request_record_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub replenishment_cycle_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
}
pub(super) fn kind_name(kind: CreditTransactionKind) -> &'static str {
    match kind {
        CreditTransactionKind::OpeningGrant => "OPENING_GRANT",
        CreditTransactionKind::PeriodicGrant => "PERIODIC_GRANT",
        CreditTransactionKind::ManualAdd => "MANUAL_ADD",
        CreditTransactionKind::ManualDeduct => "MANUAL_DEDUCT",
        CreditTransactionKind::ManualSet => "MANUAL_SET",
        CreditTransactionKind::CostDebit => "COST_DEBIT",
    }
}
impl TransactionRow {
    pub fn decode(self) -> Result<CreditTransaction, CreditError> {
        let kind = match self.kind.as_str() {
            "OPENING_GRANT" => CreditTransactionKind::OpeningGrant,
            "PERIODIC_GRANT" => CreditTransactionKind::PeriodicGrant,
            "MANUAL_ADD" => CreditTransactionKind::ManualAdd,
            "MANUAL_DEDUCT" => CreditTransactionKind::ManualDeduct,
            "MANUAL_SET" => CreditTransactionKind::ManualSet,
            "COST_DEBIT" => CreditTransactionKind::CostDebit,
            _ => return Err(CreditError::Integrity("ledger kind")),
        };
        let source = match (
            self.adjustment_operation_id,
            self.request_record_id,
            self.replenishment_cycle_id,
        ) {
            (None, None, None) => CreditSource::Opening,
            (Some(id), None, None) => {
                let parsed =
                    Uuid::parse_str(&id).map_err(|_| CreditError::Integrity("ledger UUID"))?;
                if parsed.hyphenated().to_string() != id {
                    return Err(CreditError::Integrity("ledger UUID"));
                }
                CreditSource::Adjustment(parsed)
            }
            (None, Some(id), None) => CreditSource::Request(id),
            (None, None, Some(id)) => CreditSource::Cycle(id),
            _ => return Err(CreditError::Integrity("ledger source shape")),
        };
        CreditTransactionDraft::try_new(
            self.user_id,
            kind,
            self.amount_picos,
            source,
            self.created_at,
        )?
        .materialize(self.id)
        .map_err(|_| CreditError::Integrity("stored ledger"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt() -> ReceiptRow {
        ReceiptRow {
            operation_id: "00000000-0000-0000-0000-000000000000".into(),
            user_id: 1,
            operation: "ADD".into(),
            requested_amount_picos: 1_000_000,
            resulting_available_amount_picos: -2_000_000,
            balance_revision: 1,
            reason: "adjustment".into(),
            created_at: 1,
        }
    }

    #[test]
    fn receipt_uuid_has_no_version_restriction_and_requires_canonical_text() {
        assert_eq!(
            receipt().decode().unwrap().input().operation_id(),
            Uuid::nil()
        );
        for id in [
            "00000000000000000000000000000000",
            "ABCDEF00-0000-0000-0000-000000000000",
        ] {
            let mut row = receipt();
            row.operation_id = id.into();
            assert!(row.decode().is_err());
        }
    }

    #[test]
    fn receipt_rejects_noncanonical_reason_and_invalid_amounts() {
        let mut row = receipt();
        row.reason = " adjustment ".into();
        assert!(row.decode().is_err());
        let mut row = receipt();
        row.requested_amount_picos = 0;
        assert!(row.decode().is_err());
        let mut row = receipt();
        row.operation = "SET_TO".into();
        assert!(row.decode().is_err());
    }

    #[test]
    fn six_column_wallet_allows_debt_and_rejects_negative_consumption() {
        let row = WalletRow {
            user_id: 1,
            currency_code: "USD".into(),
            available_amount_picos: -2,
            consumed_amount_picos: 3,
            revision: 0,
            updated_at: 0,
        };
        assert_eq!(row.clone().decode().unwrap().amounts().available(), -2);
        assert!(
            WalletRow {
                consumed_amount_picos: -1,
                ..row
            }
            .decode()
            .is_err()
        );
    }

    #[test]
    fn ledger_decoder_rejects_zero_and_multiple_sources() {
        let row = TransactionRow {
            id: 1,
            user_id: 1,
            kind: "COST_DEBIT".into(),
            amount_picos: -3,
            adjustment_operation_id: None,
            request_record_id: Some(2),
            replenishment_cycle_id: None,
            created_at: 0,
        };
        assert_eq!(
            row.clone().decode().unwrap().entry().source(),
            CreditSource::Request(2)
        );
        assert!(
            TransactionRow {
                amount_picos: 0,
                ..row.clone()
            }
            .decode()
            .is_err()
        );
        assert!(
            TransactionRow {
                replenishment_cycle_id: Some(3),
                ..row
            }
            .decode()
            .is_err()
        );
    }
}
